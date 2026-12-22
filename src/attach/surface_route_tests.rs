//! Thin-client 11c at the connection + control-plane level over duplex pipes: the host composes
//! once per distinct attached `ClientInfo.surface` kind per tick (at most two composes) and routes
//! each variant to the clients of that kind. A TUI client gets `[TUI]` and sanitized Private Use
//! Area glyphs; a GUI client gets `[GUI]` and the raw PUA glyphs its canvas can draw.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{duplex, AsyncReadExt, AsyncWriteExt, DuplexStream};
use tokio::sync::{mpsc, watch};

use super::compose::*;
use super::conn::{serve_connection, ConnConfig, ConnEnd, HostInfo};
use super::frame::{Frame, FrameReader};
use super::hub::AttachHub;
use super::limits::*;
use super::msg::*;
use super::registry::SharedRegistry;
use crate::api::AutomationControlPlane;
use crate::thin::screen::Screen;

/// A Powerline separator: a Private Use Area glyph the TUI variant replaces.
const PUA: char = '\u{e0b0}';

struct Peer {
    s: DuplexStream,
    fr: FrameReader,
    q: VecDeque<Frame>,
    screen: Screen,
}

impl Peer {
    async fn send(&mut self, m: &ClientMsg) {
        let _ = self.s.write_all(&m.encode().unwrap()).await;
    }

    /// Drains what is arriving into the client-side screen, acking every frame.
    async fn pump(&mut self) {
        let mut b = [0u8; 65536];
        loop {
            while let Some(f) = self.q.pop_front() {
                let m = HostMsg::decode(&f).unwrap();
                if let HostMsg::Snapshot { pane, seq, .. } | HostMsg::Delta { pane, seq, .. } = &m {
                    let (pane, seq) = (*pane, *seq);
                    self.screen.apply(m).unwrap();
                    self.send(&ClientMsg::Ack { pane, seq }).await;
                }
            }
            match tokio::time::timeout(Duration::from_millis(20), self.s.read(&mut b)).await {
                Ok(Ok(n)) if n > 0 => self.q.extend(self.fr.push_all(&b[..n]).unwrap()),
                _ => return,
            }
        }
    }

    fn text(&mut self) -> String {
        self.screen.snapshot().map(|g| g.contents()).unwrap_or_default()
    }
}

struct Rig {
    plane: AutomationControlPlane,
    host: Arc<HostInfo>,
    reg: SharedRegistry,
    sd: watch::Sender<bool>,
}

fn rig() -> Rig {
    let mut plane = AutomationControlPlane::new_headless(24, 80);
    let hub = Arc::new(AttachHub::new());
    plane.set_attach_hub(hub.clone());
    let reg = SharedRegistry::new(MAX_ATTACH_CLIENTS);
    plane.wm.set_attach_registry(reg.clone());
    let (ctx, crx) = mpsc::channel(IN_QUEUE_FRAMES);
    plane.set_compose_requests(crx);
    let host = Arc::new(HostInfo { name: "h".into(), pid: 1, version: "t".into(), caps: vec![], requests: None, hub: Some(hub), compose: Some(ctx) });
    // The surface badge rides the non-Legacy OIA row.
    plane.wm.config_mut().modern_mode = true;
    // A PUA glyph on screen (below the pinned command box) so the sanitize difference is visible.
    plane.wm.active_pane_mut().vt_mut().process(format!("\r\n\r\n\r\n\r\n\r\npua{PUA}mark").as_bytes());
    Rig { plane, host, reg, sd: watch::channel(false).0 }
}

fn info(surface: InfoSurface) -> ClientInfo {
    ClientInfo { os: InfoOs::Linux, surface, kitty_kb: false, inside_tmux: false, cell_px_w: 8, cell_px_h: 16, color_depth: ColorDepth::Truecolor, graphics: vec![], browsers: vec![] }
}

impl Rig {
    async fn ticks(&mut self, n: usize) {
        for _ in 0..n {
            self.plane.host_tick();
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    }

    async fn client(&self, surface: InfoSurface) -> Peer {
        let (a, b) = duplex(1 << 22);
        let slot = self.reg.reserve().unwrap();
        let (host, rx) = (self.host.clone(), self.sd.subscribe());
        let cfg = ConnConfig { max_proto: 2, ..ConnConfig::default() };
        tokio::spawn(async move { let _: ConnEnd = serve_connection(b, slot, host, rx, cfg).await; });
        let mut p = Peer { s: a, fr: FrameReader::with_max_payload(MAX_ATTACH_FRAME_BYTES), q: VecDeque::new(), screen: Screen::default() };
        let kind = if surface == InfoSurface::Gui { ClientKind::Gui } else { ClientKind::Tui };
        p.send(&ClientMsg::Hello { proto_min: 1, proto_max: 2, client_kind: kind, client_name: "t".into(), caps: vec!["compose".into()] }).await;
        let mut b = [0u8; 4096];
        let n = tokio::time::timeout(Duration::from_secs(2), p.s.read(&mut b)).await.unwrap().unwrap();
        let f = p.fr.push_all(&b[..n]).unwrap().remove(0);
        assert!(matches!(HostMsg::decode(&f).unwrap(), HostMsg::HelloOk { .. }));
        p.send(&ClientMsg::ClientInfo { info: info(surface) }).await;
        p.send(&ClientMsg::Attach { session: SCREEN_SESSION.into(), role: Role::Rw, cols: 80, rows: 24, pane_filter: None, scope: None, window: None }).await;
        tokio::time::sleep(Duration::from_millis(30)).await;
        p
    }

    /// Composes run by one more host tick.
    async fn composes_per_tick(&mut self) -> u64 {
        let before = self.plane.compose_count();
        self.ticks(1).await;
        self.plane.compose_count() - before
    }
}

fn assert_tui(text: &str) {
    assert!(text.contains("[TUI]") && !text.contains("[GUI]"), "TUI variant expected:\n{text}");
    assert!(text.contains("pua") && !text.contains(PUA), "PUA must be sanitized for a TUI:\n{text}");
}

fn assert_gui(text: &str) {
    assert!(text.contains("[GUI]") && !text.contains("[TUI]"), "GUI variant expected:\n{text}");
    assert!(text.contains(&format!("pua{PUA}mark")), "a GUI client keeps PUA glyphs:\n{text}");
}

#[tokio::test(start_paused = true)]
async fn tui_and_gui_attached_at_once_each_get_their_own_variant() {
    let mut r = rig();
    let mut tui = r.client(InfoSurface::Tui).await;
    let mut gui = r.client(InfoSurface::Gui).await;
    r.ticks(4).await;
    tui.pump().await;
    gui.pump().await;
    assert_tui(&tui.text());
    assert_gui(&gui.text());
    // Content changes reach both variants.
    r.plane.wm.active_pane_mut().vt_mut().process(b" next");
    r.ticks(3).await;
    tui.pump().await;
    gui.pump().await;
    let (t, g) = (tui.text(), gui.text());
    assert!(t.contains("next") && g.contains("next"), "{t}\n---\n{g}");
    assert_tui(&t);
    assert_gui(&g);
}

#[tokio::test(start_paused = true)]
async fn compose_count_is_one_per_distinct_surface_kind() {
    let mut r = rig();
    assert_eq!(r.composes_per_tick().await, 0, "no client: no compose");
    let mut tui = r.client(InfoSurface::Tui).await;
    r.ticks(2).await;
    assert_eq!(r.composes_per_tick().await, 1, "TUI only");
    let _tui2 = r.client(InfoSurface::Tui).await;
    r.ticks(2).await;
    assert_eq!(r.composes_per_tick().await, 1, "two TUI clients still share one compose");
    let mut gui = r.client(InfoSurface::Gui).await;
    let _gui2 = r.client(InfoSurface::Gui).await;
    r.ticks(2).await;
    assert_eq!(r.composes_per_tick().await, 2, "TUI + GUI: one compose each, never per client");
    tui.pump().await;
    gui.pump().await;
    assert_tui(&tui.text());
    assert_gui(&gui.text());
}

#[tokio::test(start_paused = true)]
async fn gui_only_host_composes_only_the_gui_variant() {
    let mut r = rig();
    let mut gui = r.client(InfoSurface::Gui).await;
    r.ticks(3).await;
    assert_eq!(r.composes_per_tick().await, 1);
    gui.pump().await;
    assert_gui(&gui.text());
}

#[tokio::test(start_paused = true)]
async fn a_client_that_switches_surface_is_moved_to_the_other_variant() {
    let mut r = rig();
    let mut c = r.client(InfoSurface::Tui).await;
    let _other = r.client(InfoSurface::Tui).await;
    r.ticks(3).await;
    c.pump().await;
    assert_tui(&c.text());
    c.send(&ClientMsg::ClientInfo { info: info(InfoSurface::Gui) }).await;
    tokio::time::sleep(Duration::from_millis(30)).await;
    r.ticks(3).await;
    c.pump().await;
    assert_gui(&c.text());
    assert_eq!(r.composes_per_tick().await, 2, "the remaining TUI client keeps its variant");
}
