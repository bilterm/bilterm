//! Thin-client PR 3: a v2 `@screen` client against a real headless control plane over duplex
//! pipes. Parity harness (one scripted event stream in-process vs over the wire: identical
//! composed frames, identical `Action`s), ro/rw enforcement, size-owner races, paste chunking and
//! limits, `Env` scoping, and the production wiring of the `compose` capability.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers, MouseButton as CtBtn, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;
use tokio::io::{duplex, AsyncReadExt, AsyncWriteExt, DuplexStream};
use tokio::sync::{mpsc, watch};

use super::client::state::ClientState;
use super::compose::*;
use super::conn::{serve_connection, ConnConfig, ConnEnd, HostInfo};
use super::frame::{Frame, FrameReader};
use super::hub::AttachHub;
use super::limits::*;
use super::msg::*;
use super::registry::SharedRegistry;
use super::screen_grid::cells_to_snapshot;
use crate::api::AutomationControlPlane;
use crate::app::App;
use crate::input::keyenv::{HostOs, KeyEnv, Surface};
use crate::vt::snapshot::GridSnapshot;
use crate::wm::WindowManager;

struct Peer {
    s: DuplexStream,
    fr: FrameReader,
    q: VecDeque<Frame>,
    state: ClientState,
    id: u64,
    errors: Vec<(ErrorCode, String)>,
    /// `Bye`, `Bell` and `ClipboardSet` messages seen by `pump`.
    notices: Vec<HostMsg>,
}

impl Peer {
    async fn send(&mut self, m: &ClientMsg) {
        let _ = self.s.write_all(&m.encode().unwrap()).await;
    }

    async fn recv(&mut self, wait: Duration) -> Option<HostMsg> {
        let mut b = [0u8; 16384];
        loop {
            if let Some(f) = self.q.pop_front() {
                return Some(HostMsg::decode(&f).unwrap());
            }
            let n = tokio::time::timeout(wait, self.s.read(&mut b)).await.ok()?.ok()?;
            if n == 0 {
                return None;
            }
            self.q.extend(self.fr.push_all(&b[..n]).unwrap());
        }
    }

    /// Applies (and acks) everything that is currently arriving.
    async fn pump(&mut self) {
        while let Some(m) = self.recv(Duration::from_millis(20)).await {
            if let HostMsg::Error { code, message } = &m {
                self.errors.push((*code, message.clone()));
            }
            if matches!(m, HostMsg::Bye { .. } | HostMsg::Bell { .. } | HostMsg::ClipboardSet { .. }) {
                self.notices.push(m.clone());
            }
            if let Ok(super::client::state::Applied::Ack { pane, seq }) = self.state.apply(m) {
                self.send(&ClientMsg::Ack { pane, seq }).await;
            }
        }
    }

    fn rows(&mut self) -> Option<Vec<crate::vt::snapshot::RowSnapshot>> {
        self.state.snapshot(SCREEN_PANE).map(|s| s.grid_rows.clone())
    }
}

struct Rig {
    plane: AutomationControlPlane,
    hub: Arc<AttachHub>,
    host: Arc<HostInfo>,
    reg: SharedRegistry,
    sd: watch::Sender<bool>,
    compose_tx: mpsc::Sender<ComposeRequest>,
}

fn rig() -> Rig {
    let mut plane = AutomationControlPlane::new_headless(24, 80);
    let hub = Arc::new(AttachHub::new());
    plane.set_attach_hub(hub.clone());
    let reg = SharedRegistry::new(MAX_ATTACH_CLIENTS);
    plane.wm.set_attach_registry(reg.clone());
    let (tx, rx) = mpsc::channel(IN_QUEUE_FRAMES);
    plane.set_attach_requests(rx);
    let (ctx, crx) = mpsc::channel(IN_QUEUE_FRAMES);
    plane.set_compose_requests(crx);
    let host = Arc::new(HostInfo {
        name: "h".into(),
        pid: 1,
        version: "t".into(),
        caps: vec![],
        requests: Some(tx),
        hub: Some(hub.clone()),
        compose: Some(ctx.clone()),
    });
    Rig { plane, hub, host, reg, sd: watch::channel(false).0, compose_tx: ctx }
}

fn info(os: InfoOs) -> ClientInfo {
    ClientInfo { os, surface: InfoSurface::Tui, kitty_kb: false, inside_tmux: false, cell_px_w: 8, cell_px_h: 16, color_depth: ColorDepth::Truecolor, graphics: vec![], browsers: vec![] }
}

impl Rig {
    async fn tick(&mut self) {
        self.plane.host_tick();
        tokio::time::sleep(Duration::from_millis(30)).await;
    }

    async fn ticks(&mut self, n: usize) {
        for _ in 0..n {
            self.tick().await;
        }
    }

    /// Connects a v2 client attached to `@screen`.
    async fn screen_client(&self, role: Role, cols: u16, rows: u16, ci: Option<ClientInfo>) -> (Peer, tokio::task::JoinHandle<ConnEnd>) {
        let (a, b) = duplex(1 << 20);
        let slot = self.reg.reserve().unwrap();
        let (host, rx) = (self.host.clone(), self.sd.subscribe());
        let t = tokio::spawn(serve_connection(b, slot, host, rx, ConnConfig::default()));
        let mut p = Peer {
            s: a,
            fr: FrameReader::with_max_payload(MAX_ATTACH_FRAME_BYTES),
            q: VecDeque::new(),
            state: ClientState::new(0),
            id: 0,
            errors: vec![],
            notices: vec![],
        };
        p.send(&ClientMsg::Hello { proto_min: 1, proto_max: 2, client_kind: ClientKind::Tui, client_name: "t".into(), caps: vec!["compose".into()] }).await;
        let Some(HostMsg::HelloOk { proto, caps, client_id, .. }) = p.recv(Duration::from_secs(2)).await else { panic!("no HelloOk") };
        assert!(proto == 2 && caps.iter().any(|c| c == CAP_COMPOSE), "{proto} {caps:?}");
        p.id = client_id;
        if let Some(ci) = ci {
            p.send(&ClientMsg::ClientInfo { info: ci }).await;
        }
        p.send(&ClientMsg::Attach { session: SCREEN_SESSION.into(), role, cols, rows, pane_filter: None, scope: None, window: None }).await;
        tokio::time::sleep(Duration::from_millis(30)).await;
        (p, t)
    }
}

fn key(code: &str, mods: u8) -> ClientEvent {
    ClientEvent::Key { code: code.into(), mods, kind: KeyKind::Press, text: None }
}

async fn send_ev(p: &mut Peer, ev: ClientEvent) {
    p.send(&ClientMsg::Event { ev }).await;
}

// ---- parity harness -----------------------------------------------------------------------

const COLS: u16 = 80;
const ROWS: u16 = 24;

fn linux_tui() -> KeyEnv {
    KeyEnv::new(HostOs::Linux, Surface::Tui)
}

/// The in-process side: a workspace driven exactly as `App::handle_crossterm_event` drives it.
fn in_process() -> App {
    let mut wm = WindowManager::new_headless(ROWS, COLS);
    wm.set_key_env(linux_tui());
    wm.set_tui_cell_grid_mode(true);
    wm.resize_all(Rect::new(0, 0, COLS, ROWS)).unwrap();
    wm.trace_actions();
    App { wm, should_quit: false, last_viewport: Rect::new(0, 0, COLS, ROWS), needs_redraw: true }
}

fn expected_rows(app: &App) -> Vec<crate::vt::snapshot::RowSnapshot> {
    let f = app.wm.host_view().compose(COLS, ROWS);
    cells_to_snapshot(f.cols, f.rows, &f.cells, 1).grid_rows
}

fn text_of(rows: &[crate::vt::snapshot::RowSnapshot]) -> String {
    let mut g = GridSnapshot::empty(ROWS, COLS);
    g.grid_rows = rows.to_vec();
    g.contents()
}

fn ctk(code: KeyCode, m: KeyModifiers) -> Event {
    Event::Key(KeyEvent::new(code, m))
}

fn ctm(kind: MouseEventKind, c: u16, r: u16) -> Event {
    Event::Mouse(MouseEvent { kind, column: c, row: r, modifiers: KeyModifiers::NONE })
}

/// One scripted step: what the thin client sends and the crossterm event the in-process loop sees.
struct Step {
    name: &'static str,
    wire: Vec<ClientEvent>,
    native: Event,
}

fn script() -> Vec<Step> {
    let k = |name, code: &str, mods, ev| Step { name, wire: vec![key(code, mods)], native: ev };
    vec![
        k("leader", "x", MOD_CTRL, ctk(KeyCode::Char('x'), KeyModifiers::CONTROL)),
        k("split", "|", 0, ctk(KeyCode::Char('|'), KeyModifiers::NONE)),
        k("type h", "h", 0, ctk(KeyCode::Char('h'), KeyModifiers::NONE)),
        k("type i", "i", 0, ctk(KeyCode::Char('i'), KeyModifiers::NONE)),
        Step { name: "click", wire: vec![ClientEvent::Mouse { kind: MouseKind::Down, button: Some(MouseButton::Left), col: 5, row: 3, mods: 0 }], native: ctm(MouseEventKind::Down(CtBtn::Left), 5, 3) },
        Step { name: "release", wire: vec![ClientEvent::Mouse { kind: MouseKind::Up, button: Some(MouseButton::Left), col: 5, row: 3, mods: 0 }], native: ctm(MouseEventKind::Up(CtBtn::Left), 5, 3) },
        Step {
            name: "chunked paste",
            wire: vec![ClientEvent::Paste { text: "hello ".into(), more: true }, ClientEvent::Paste { text: "world".into(), more: false }],
            native: Event::Paste("hello world".into()),
        },
        Step { name: "scroll", wire: vec![ClientEvent::Mouse { kind: MouseKind::ScrollUp, button: None, col: 20, row: 10, mods: 0 }], native: ctm(MouseEventKind::ScrollUp, 20, 10) },
        k("palette", "p", MOD_CTRL, ctk(KeyCode::Char('p'), KeyModifiers::CONTROL)),
        Step {
            name: "paste into palette",
            wire: vec![ClientEvent::Paste { text: "zebra ".into(), more: true }, ClientEvent::Paste { text: "quux".into(), more: false }],
            native: Event::Paste("zebra quux".into()),
        },
        k("esc palette", "esc", 0, ctk(KeyCode::Esc, KeyModifiers::NONE)),
        k("inspector F9", "f9", 0, ctk(KeyCode::F(9), KeyModifiers::NONE)),
        k("esc", "esc", 0, ctk(KeyCode::Esc, KeyModifiers::NONE)),
        k("alt-left", "left", MOD_ALT, ctk(KeyCode::Left, KeyModifiers::ALT)),
    ]
}

#[tokio::test(start_paused = true)]
async fn scripted_stream_in_process_equals_over_the_wire() {
    let mut r = rig();
    let (mut p, _t) = r.screen_client(Role::Rw, COLS, ROWS, Some(info(InfoOs::Linux))).await;
    r.ticks(3).await; // owner size applied, first frame published
    r.plane.wm.trace_actions();
    let mut app = in_process();
    let mut changed_steps = 0;
    let mut prev = expected_rows(&app);
    let mut saw_paste = false;

    for step in script() {
        app.handle_crossterm_event(step.native.clone()).unwrap();
        for ev in step.wire {
            send_ev(&mut p, ev).await;
        }
        let want = expected_rows(&app);
        let mut got = None;
        for _ in 0..30 {
            r.tick().await;
            p.pump().await;
            got = p.rows();
            if got.as_deref() == Some(&want[..]) {
                break;
            }
        }
        let got = got.expect("no @screen frame");
        assert!(got == want, "step {:?}: frames differ\n--- in-process\n{}\n--- over the wire\n{}", step.name, text_of(&want), text_of(&got));
        saw_paste |= step.name == "paste into palette" && text_of(&got).contains("zebra quux");
        changed_steps += usize::from(want != prev);
        prev = want;
    }
    assert!(changed_steps >= 3, "the script must visibly change the screen (changed {changed_steps} steps)");
    assert_eq!(r.plane.wm.host_view().layout().panes.len(), 2, "the split chord reached the host");
    assert_eq!(app.wm.host_view().layout().panes.len(), 2);
    let a = app.wm.take_action_trace();
    let b = r.plane.wm.take_action_trace();
    assert!(!a.is_empty());
    assert_eq!(a, b, "identical Actions in identical order");
    assert!(saw_paste, "the chunked paste arrived as ONE paste in the palette query");
    assert!(p.errors.is_empty(), "{:?}", p.errors);
}

#[tokio::test(start_paused = true)]
async fn per_client_key_env_changes_how_keys_resolve() {
    // macOS Option+key composes a character; Linux Alt+key is an Alt chord. Same wire event,
    // different `KeyEnv` from `ClientInfo`, so the host must resolve it per client.
    let mut results = Vec::new();
    for os in [InfoOs::Linux, InfoOs::Macos] {
        let mut r = rig();
        let (mut p, _t) = r.screen_client(Role::Rw, COLS, ROWS, Some(info(os))).await;
        r.ticks(2).await;
        send_ev(&mut p, key("x", MOD_CTRL)).await;
        r.ticks(2).await;
        let env = r.plane.wm.key_env();
        results.push((env.os, env.surface));
    }
    assert_eq!(results, [(HostOs::Linux, Surface::Tui), (HostOs::MacOs, Surface::Tui)]);
}

// ---- rw / ro ------------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn ro_client_cannot_type_and_the_plane_refuses_even_a_forged_request() {
    let mut r = rig();
    let (mut ro, _t) = r.screen_client(Role::Ro, COLS, ROWS, None).await;
    r.plane.wm.trace_actions();
    r.ticks(2).await;
    // Wire level: refused by the connection.
    send_ev(&mut ro, key("x", MOD_CTRL)).await;
    send_ev(&mut ro, key("|", 0)).await;
    r.ticks(2).await;
    ro.pump().await;
    assert!(ro.errors.iter().all(|(c, _)| *c == ErrorCode::ReadOnly) && !ro.errors.is_empty(), "{:?}", ro.errors);
    assert!(r.plane.wm.take_action_trace().is_empty(), "nothing reached the workspace");
    // Plane level (defence in depth): a request naming the ro client is refused and answered.
    r.compose_tx.try_send(ComposeRequest::Event { client: ro.id, ev: key("x", 0) }).unwrap();
    r.ticks(2).await;
    ro.pump().await;
    assert!(r.plane.wm.take_action_trace().is_empty());
    assert!(ro.errors.len() >= 3, "the plane answered the forged request too: {:?}", ro.errors);
    // ro Env/Resize are refused as well.
    ro.send(&ClientMsg::Env { vars: vec![("DISPLAY".into(), ":9".into())] }).await;
    send_ev(&mut ro, ClientEvent::Resize { cols: 100, rows: 30, px_w: None, px_h: None }).await;
    r.ticks(2).await;
    assert_eq!(r.hub.applied_size(), None, "ro never owns or resizes the host");
    // ... but it still receives the composed frames.
    ro.pump().await;
    assert!(ro.rows().is_some());
}

// ---- size owner ---------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn only_the_size_owner_resizes_the_host() {
    let mut r = rig();
    let (mut a, _ta) = r.screen_client(Role::Rw, 100, 30, None).await;
    r.ticks(2).await;
    assert_eq!(r.hub.applied_size(), Some((100, 30)));
    let (mut b, _tb) = r.screen_client(Role::Rw, 90, 28, None).await; // newest rw: owner
    tokio::time::sleep(Duration::from_millis(400)).await;
    r.ticks(2).await;
    assert_eq!(r.hub.applied_size(), Some((90, 28)));

    // Race: both send a resize in the same tick. Only the owner's applies.
    send_ev(&mut a, ClientEvent::Resize { cols: 120, rows: 40, px_w: None, px_h: None }).await;
    send_ev(&mut b, ClientEvent::Resize { cols: 70, rows: 20, px_w: None, px_h: None }).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    r.ticks(3).await;
    assert_eq!(r.hub.applied_size(), Some((70, 20)), "the non-owner's resize event is only recorded");

    // The bystander starts typing: it becomes owner and its last reported size takes effect.
    send_ev(&mut a, key("x", 0)).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    r.ticks(3).await;
    assert_eq!(r.hub.applied_size(), Some((120, 40)));
    let (pr, pc) = r.plane.wm.host_view().layout().panes.first().map(|p| (p.rows, p.cols)).unwrap();
    assert!(pc > 80 && pr > 24, "panes follow the owner: {pr}x{pc}");
    // And now b is the bystander.
    send_ev(&mut b, ClientEvent::Resize { cols: 60, rows: 18, px_w: None, px_h: None }).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    r.ticks(3).await;
    assert_eq!(r.hub.applied_size(), Some((120, 40)));
    a.pump().await;
}

#[tokio::test(start_paused = true)]
async fn composed_frame_follows_the_owner_size() {
    let mut r = rig();
    let (mut a, _ta) = r.screen_client(Role::Rw, 100, 30, None).await;
    r.ticks(3).await;
    a.pump().await;
    let g = a.state.snapshot(SCREEN_PANE).unwrap();
    assert_eq!((g.cols, g.rows), (100, 30));
    send_ev(&mut a, ClientEvent::Resize { cols: 64, rows: 20, px_w: None, px_h: None }).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    r.ticks(3).await;
    a.pump().await;
    let g = a.state.snapshot(SCREEN_PANE).unwrap();
    assert_eq!((g.cols, g.rows), (64, 20));
}

// ---- paste --------------------------------------------------------------------------------

#[tokio::test] // real time: the connection's rate limiter reads `std::time::Instant`
async fn oversized_paste_is_dropped_whole_and_the_next_one_is_clean() {
    let mut r = rig();
    let (mut p, _t) = r.screen_client(Role::Rw, COLS, ROWS, None).await;
    r.ticks(2).await;
    let screen = |r: &Rig| r.plane.wm.host_view().compose(COLS, ROWS).cells.iter().map(|c| c.symbol().to_string()).collect::<String>();
    send_ev(&mut p, key("p", MOD_CTRL)).await; // palette: pastes land in its query, visible on screen
    r.ticks(2).await;
    let chunk = "y".repeat(MAX_PASTE_CHUNK_BYTES);
    let n = MAX_PASTE_TOTAL_BYTES / MAX_PASTE_CHUNK_BYTES + 3;
    for i in 0..n {
        send_ev(&mut p, ClientEvent::Paste { text: chunk.clone(), more: i + 1 < n }).await;
        tokio::time::sleep(Duration::from_millis(8)).await; // stay under the input byte rate
        if i % 8 == 7 {
            r.tick().await;
        }
    }
    r.ticks(3).await;
    p.pump().await;
    assert!(p.errors.iter().any(|(c, m)| *c == ErrorCode::LimitExceeded && m.contains("paste")), "{:?}", p.errors.iter().map(|e| e.0).collect::<Vec<_>>());
    assert!(!screen(&r).contains("yyyy"), "no part of an over-limit paste is delivered");
    send_ev(&mut p, ClientEvent::Paste { text: "after".into(), more: false }).await;
    r.ticks(3).await;
    assert!(screen(&r).contains("after"), "the next paste works");
}

// ---- Env ----------------------------------------------------------------------------------

#[cfg(target_os = "linux")]
#[tokio::test(start_paused = true)]
async fn env_reaches_new_panes_only() {
    let mut plane = AutomationControlPlane::new(WindowManager::new_host(24, 80).unwrap(), Rect::new(0, 0, 80, 24));
    let hub = Arc::new(AttachHub::new());
    plane.set_attach_hub(hub.clone());
    let reg = SharedRegistry::new(8);
    plane.wm.set_attach_registry(reg.clone());
    let (ctx, crx) = mpsc::channel(IN_QUEUE_FRAMES);
    plane.set_compose_requests(crx);
    let host = Arc::new(HostInfo { name: "h".into(), pid: 1, version: "t".into(), caps: vec![], requests: None, hub: Some(hub.clone()), compose: Some(ctx) });
    let mut r = Rig { plane, hub, host, reg, sd: watch::channel(false).0, compose_tx: mpsc::channel(1).0 };
    let (mut p, _t) = r.screen_client(Role::Rw, 80, 24, Some(info(InfoOs::Linux))).await;
    p.send(&ClientMsg::Env { vars: vec![("XDG_BILTERM_TEST".into(), "thin-pr3".into()), ("COLORTERM".into(), "x-client".into())] }).await;
    r.ticks(3).await;
    let first = r.plane.wm.host_view().pane_ids()[0];
    send_ev(&mut p, key("x", MOD_CTRL)).await;
    send_ev(&mut p, key("|", 0)).await;
    r.ticks(4).await;
    let ids = r.plane.wm.host_view().pane_ids();
    assert_eq!(ids.len(), 2, "split created a real shell");
    let environ = |id: usize| {
        let pid = r.plane.wm.host_state("t").panes.iter().find(|x| x.id == id).and_then(|x| x.child_pid).expect("child pid");
        std::fs::read(format!("/proc/{pid}/environ")).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()
    };
    let new = ids.into_iter().find(|i| *i != first).unwrap();
    assert!(environ(new).contains("XDG_BILTERM_TEST=thin-pr3"), "new pane gets the client env");
    assert!(environ(new).contains("COLORTERM=x-client"));
    assert!(!environ(first).contains("XDG_BILTERM_TEST"), "existing shells are never touched");
    // Non-allowlisted names are refused at the connection and never reach a shell.
    p.send(&ClientMsg::Env { vars: vec![("LD_PRELOAD".into(), "/evil.so".into())] }).await;
    r.ticks(2).await;
    p.pump().await;
    assert!(p.errors.iter().any(|(c, _)| *c == ErrorCode::BadRequest || *c == ErrorCode::LimitExceeded), "{:?}", p.errors);
}

// ---- wiring -------------------------------------------------------------------------------

#[cfg(unix)]
#[tokio::test]
async fn production_host_advertises_compose_and_serves_screen() {
    let dir = crate::secure_fs::short_test_root().join(format!("bt-pr3-{}", crate::secure_fs::unique_suffix()));
    crate::secure_fs::create_private_dir_all(&dir).unwrap();
    let mut plane = AutomationControlPlane::new(WindowManager::new_host(24, 80).unwrap(), Rect::new(0, 0, 80, 24));
    let rt = super::host::start_attach(&dir, "pr3", &mut plane).unwrap();
    let mut s = tokio::net::UnixStream::connect(&rt.socket_path).await.unwrap();
    let hello = |caps: &[&str]| ClientMsg::Hello { proto_min: 1, proto_max: 2, client_kind: ClientKind::Tui, client_name: "t".into(), caps: caps.iter().map(|c| c.to_string()).collect() };
    s.write_all(&hello(&["compose"]).encode().unwrap()).await.unwrap();
    let mut fr = FrameReader::new(super::frame::Direction::HostToClient);
    let mut buf = [0u8; 4096];
    let n = tokio::time::timeout(Duration::from_secs(5), s.read(&mut buf)).await.unwrap().unwrap();
    let f = fr.push_all(&buf[..n]).unwrap().remove(0);
    let HostMsg::HelloOk { proto, caps, .. } = HostMsg::decode(&f).unwrap() else { panic!() };
    assert_eq!(proto, 2);
    assert!(caps.iter().any(|c| c == CAP_COMPOSE), "{caps:?}");
    s.write_all(&ClientMsg::Attach { session: SCREEN_SESSION.into(), role: Role::Rw, cols: 80, rows: 24, pane_filter: None, scope: None, window: None }.encode().unwrap()).await.unwrap();
    let mut seen = false;
    for _ in 0..40 {
        plane.host_tick();
        tokio::time::sleep(Duration::from_millis(25)).await;
        if let Ok(Ok(n)) = tokio::time::timeout(Duration::from_millis(10), s.read(&mut buf)).await {
            for f in fr.push_all(&buf[..n]).unwrap() {
                seen |= matches!(HostMsg::decode(&f), Ok(HostMsg::Snapshot { pane: SCREEN_PANE, .. }));
            }
        }
        if seen {
            break;
        }
    }
    assert!(seen, "the production host publishes @screen frames");
    drop(s);
    rt.stop().await;
    drop(plane);
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- thin client PR 5: quit = detach, `:quit --end`, host notices ------------------------------

fn ctrl_q() -> ClientEvent {
    key("q", MOD_CTRL)
}

#[tokio::test(start_paused = true)]
async fn quit_detaches_only_the_asking_client_and_never_ends_the_host() {
    let mut r = rig();
    let (mut a, ta) = r.screen_client(Role::Rw, COLS, ROWS, None).await;
    let (mut b, _tb) = r.screen_client(Role::Rw, COLS, ROWS, None).await;
    r.plane.wm.config_mut().exit_protection = crate::pane::ExitProtectionPolicy::Off; // no Exit Guard modal in the way
    r.ticks(2).await;
    let panes = r.plane.wm.panes().len();
    send_ev(&mut a, ctrl_q()).await;
    send_ev(&mut a, ctrl_q()).await;
    r.ticks(3).await;
    a.pump().await;
    assert!(a.notices.is_empty() && r.plane.wm.quit_confirm().is_some(), "a client's quit is asked first: {:?}", a.notices);
    send_ev(&mut a, key("y", 0)).await;
    r.ticks(3).await;
    a.pump().await;
    b.pump().await;
    assert!(a.notices.contains(&HostMsg::Bye { reason: ByeReason::ClientQuit }), "{:?}", a.notices);
    assert_eq!(ta.await.unwrap(), ConnEnd::Detached, "the connection closes after the Bye");
    assert!(b.notices.is_empty(), "other clients are untouched: {:?}", b.notices);
    assert!(!r.plane.end_due(), "plain quit never ends the host");
    assert_eq!(r.plane.wm.panes().len(), panes, "no pane was touched");
}

#[tokio::test(start_paused = true)]
async fn quit_end_asks_the_host_to_end_and_plain_quit_does_not() {
    let mut r = rig();
    let (mut a, _ta) = r.screen_client(Role::Rw, COLS, ROWS, None).await;
    r.plane.wm.config_mut().exit_protection = crate::pane::ExitProtectionPolicy::Off;
    r.ticks(2).await;
    r.plane.wm.apply(crate::action::Action::QuitEnd).unwrap();
    send_ev(&mut a, ctrl_q()).await;
    send_ev(&mut a, key("y", 0)).await;
    r.ticks(3).await;
    assert!(r.plane.end_due(), "`:quit --end` then a quit event ends the host");
    a.pump().await;
    assert!(a.notices.is_empty(), "the host ending says Bye{{host_shutdown}} itself, not client_quit");
}

#[tokio::test(start_paused = true)]
async fn bell_and_osc52_reach_screen_clients_and_hostile_sequences_do_not() {
    let mut r = rig();
    let (mut a, _ta) = r.screen_client(Role::Rw, COLS, ROWS, None).await;
    r.ticks(2).await;
    r.plane.wm.active_pane_mut().process_pty_output(b"\x1b]52;c;aGVsbG8=\x07\x1b]52;c;?\x07");
    r.plane.wm.ring_host_bell();
    r.ticks(3).await;
    a.pump().await;
    let clip: Vec<_> = a.notices.iter().filter(|m| matches!(m, HostMsg::ClipboardSet { .. })).collect();
    assert_eq!(clip.len(), 1, "{:?}", a.notices);
    assert!(matches!(clip[0], HostMsg::ClipboardSet { data_b64, kind, .. } if data_b64 == "aGVsbG8=" && kind == "c"));
    assert!(a.notices.contains(&HostMsg::Bell { pane: SCREEN_PANE }));
}
