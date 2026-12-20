//! Spec 5 end-to-end tests: scoped remote attach (`--session` / `--window` / `--pane`).

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{duplex, AsyncReadExt, AsyncWriteExt, DuplexStream};
use tokio::sync::{mpsc, watch};

use bilterm::action::Action;
use bilterm::api::AutomationControlPlane;
use bilterm::attach::compose::{CAP_COMPOSE, SCREEN_PANE, SCREEN_SESSION};
use bilterm::attach::conn::{serve_connection, ConnConfig, ConnEnd, HostInfo};
use bilterm::attach::frame::{Frame, FrameReader};
use bilterm::attach::hub::AttachHub;
use bilterm::attach::layout::WireLayout;
use bilterm::attach::limits::{COMPOSE_QUEUE_FRAMES, IN_QUEUE_FRAMES, MAX_ATTACH_CLIENTS, MAX_ATTACH_FRAME_BYTES};
use bilterm::attach::msg::{ClientKind, ClientMsg, ErrorCode, HostMsg, Role};
use bilterm::attach::registry::SharedRegistry;
use bilterm::attach::scope::{AttachScope, SCOPE_SESSION_PREFIX};
use bilterm::attach::wire_grid::WireGrid;
use bilterm::wm::{SplitDirection, WindowManager};

struct Peer {
    s: DuplexStream,
    fr: FrameReader,
    q: VecDeque<Frame>,
}

impl Peer {
    async fn send(&mut self, m: &ClientMsg) {
        self.s.write_all(&m.encode().unwrap()).await.unwrap();
    }

    async fn recv(&mut self) -> Option<HostMsg> {
        let mut buf = [0u8; 8192];
        loop {
            if let Some(f) = self.q.pop_front() {
                return Some(HostMsg::decode(&f).unwrap());
            }
            let n = tokio::time::timeout(Duration::from_secs(2), self.s.read(&mut buf)).await.ok()?.ok()?;
            if n == 0 {
                return None;
            }
            self.q.extend(self.fr.push_all(&buf[..n]).unwrap());
        }
    }

    async fn until(&mut self, f: impl Fn(&HostMsg) -> bool) -> HostMsg {
        for _ in 0..200 {
            let m = self.recv().await.expect("stream ended before expected message");
            if f(&m) {
                return m;
            }
        }
        panic!("expected message not seen");
    }

    async fn hello(&mut self, name: &str, proto_max: u16, caps: Vec<String>) -> u16 {
        self.send(&ClientMsg::Hello {
            proto_min: 1,
            proto_max,
            client_kind: ClientKind::Tui,
            client_name: name.into(),
            caps,
        })
        .await;
        match self.recv().await {
            Some(HostMsg::HelloOk { proto, .. }) => proto,
            other => panic!("expected HelloOk, got {other:?}"),
        }
    }
}

struct Rig {
    plane: AutomationControlPlane,
    hub: Arc<AttachHub>,
    host: Arc<HostInfo>,
    reg: SharedRegistry,
    sd: watch::Sender<bool>,
    parked_session: String,
    parked_pane_2: usize,
}

fn rig() -> Rig {
    let mut wm = WindowManager::new_headless(24, 80);
    let parked_session = wm.config().history_session.clone();
    wm.pane_mut(1).unwrap().process_pty_output(b"\r\n\r\n\r\n\r\nPARKED_P1_SECRET");
    let parked_pane_2 = wm.split_focused(SplitDirection::Vertical).unwrap();
    wm.pane_mut(parked_pane_2).unwrap().process_pty_output(b"\r\n\r\n\r\n\r\nPARKED_P2_MARKER");
    wm.switch_or_create_session("front").unwrap();
    wm.pane_mut(1).unwrap().process_pty_output(b"\r\n\r\n\r\n\r\nFRONT_HOST_MARKER");

    let reg = SharedRegistry::new(MAX_ATTACH_CLIENTS);
    wm.set_attach_registry(reg.clone());

    let mut plane = AutomationControlPlane::new(wm, ratatui::layout::Rect::new(0, 0, 120, 40));
    let hub = Arc::new(AttachHub::new());
    let (req_tx, req_rx) = mpsc::channel(IN_QUEUE_FRAMES);
    let (cmp_tx, cmp_rx) = mpsc::channel(COMPOSE_QUEUE_FRAMES);
    plane.set_attach_hub(hub.clone());
    plane.set_attach_requests(req_rx);
    plane.set_compose_requests(cmp_rx);
    let host = Arc::new(HostInfo {
        name: "main".into(),
        pid: 1,
        version: "test".into(),
        caps: vec![],
        requests: Some(req_tx),
        hub: Some(hub.clone()),
        compose: Some(cmp_tx),
    });
    let (sd, _) = watch::channel(false);
    Rig { plane, hub, host, reg, sd, parked_session, parked_pane_2 }
}

impl Rig {
    fn connect(&self) -> (Peer, tokio::task::JoinHandle<ConnEnd>) {
        let (a, b) = duplex(1 << 16);
        let slot = self.reg.reserve().unwrap();
        let (host, rx) = (self.host.clone(), self.sd.subscribe());
        let task = tokio::spawn(async move { serve_connection(b, slot, host, rx, ConnConfig::default()).await });
        (Peer { s: a, fr: FrameReader::with_max_payload(MAX_ATTACH_FRAME_BYTES), q: VecDeque::new() }, task)
    }

    async fn tick(&mut self) {
        // Yield before host_tick so serve_connection drains duplex into host queues first.
        tokio::time::sleep(Duration::from_millis(20)).await;
        self.plane.host_tick();
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(start_paused = true)]
async fn handshake_rejects_unknown_session_invalid_pane_and_conflicts_without_fallback() {
    let r = rig();
    let cases = [
        ("main".to_string(), None, Some(AttachScope::Session("no-such-session".into())), None),
        (
            "main".to_string(),
            None,
            Some(AttachScope::Panes { session: Some(r.parked_session.clone()), panes: vec![999] }),
            None,
        ),
        (
            "main".to_string(),
            None,
            Some(AttachScope::Panes { session: Some(r.parked_session.clone()), panes: vec![r.parked_pane_2] }),
            Some(format!("w2:{}", r.parked_session)),
        ),
        ("main".to_string(), None, None, Some(format!("w99:{}", r.parked_session))),
        ("main".to_string(), Some(vec![]), None, None),
        (format!("{SCOPE_SESSION_PREFIX}../evil"), None, None, None),
    ];
    for (session, pane_filter, scope, window) in cases {
        let (mut p, task) = r.connect();
        assert_eq!(p.hello("t", 1, vec![]).await, 1);
        p.send(&ClientMsg::Attach { session, role: Role::Rw, cols: 80, rows: 24, pane_filter, scope, window }).await;
        assert!(matches!(p.recv().await, Some(HostMsg::Error { code: ErrorCode::BadRequest, .. })));
        assert_eq!(task.await.unwrap(), ConnEnd::Refused);
    }
}

#[tokio::test(start_paused = true)]
async fn handshake_soft_rejects_invalid_scope_and_window_wire_fields() {
    use bilterm::attach::limits::MAX_HELLO_STRING_BYTES;
    let r = rig();
    // Semantic selector errors refuse the connection with BadRequest (no silent fallback).
    let semantic = [
        (Some(AttachScope::Session("../evil".into())), None),
        (Some(AttachScope::Panes { session: Some(r.parked_session.clone()), panes: vec![] }), None),
        (None, Some("not-a-window".into())),
    ];
    for (scope, window) in semantic {
        let (mut p, task) = r.connect();
        assert_eq!(p.hello("t", 1, vec![]).await, 1);
        p.send(&ClientMsg::Attach {
            session: "main".into(),
            role: Role::Rw,
            cols: 80,
            rows: 24,
            pane_filter: None,
            scope,
            window,
        })
        .await;
        assert!(matches!(p.recv().await, Some(HostMsg::Error { code: ErrorCode::BadRequest, .. })));
        assert_eq!(task.await.unwrap(), ConnEnd::Refused);
    }

    // Length/count wire overflows remain soft LimitExceeded errors and keep the connection open.
    let (mut p, task) = r.connect();
    assert_eq!(p.hello("t", 1, vec![]).await, 1);
    p.send(&ClientMsg::Attach {
        session: "main".into(),
        role: Role::Rw,
        cols: 80,
        rows: 24,
        pane_filter: None,
        scope: None,
        window: Some("w".repeat(MAX_HELLO_STRING_BYTES + 1)),
    })
    .await;
    assert!(matches!(p.recv().await, Some(HostMsg::Error { code: ErrorCode::LimitExceeded, .. })));
    p.send(&ClientMsg::Ping { n: 7 }).await;
    assert!(matches!(p.recv().await, Some(HostMsg::Pong { n: 7 })));
    p.send(&ClientMsg::Detach {}).await;
    assert_eq!(task.await.unwrap(), ConnEnd::Detached);
}

#[tokio::test(start_paused = true)]
async fn v1_scoped_attach_renders_only_target_pane_isolates_input_and_preserves_size_owner() {
    let mut r = rig();
    let (mut full, _ft) = r.connect();
    assert_eq!(full.hello("full", 1, vec![]).await, 1);
    full.send(&ClientMsg::Attach {
        session: "main".into(),
        role: Role::Rw,
        cols: 160,
        rows: 50,
        pane_filter: None,
        scope: None,
        window: None,
    })
    .await;
    tokio::time::sleep(Duration::from_millis(20)).await;

    let (mut scoped, _st) = r.connect();
    assert_eq!(scoped.hello("spot", 1, vec![]).await, 1);
    scoped
        .send(&ClientMsg::Attach {
            session: "main".into(),
            role: Role::Rw,
            cols: 80,
            rows: 24,
            pane_filter: None,
            scope: Some(AttachScope::Panes { session: Some(r.parked_session.clone()), panes: vec![r.parked_pane_2] }),
            window: None,
        })
        .await;
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert_eq!(r.hub.applied_size(), Some((160, 50)), "scoped attach must not shrink main SizeOwner");

    r.tick().await;
    let HostMsg::Layout { body } = scoped.until(|m| matches!(m, HostMsg::Layout { .. })).await else { unreachable!() };
    let layout = WireLayout::from_body(&body).unwrap();
    assert_eq!(layout.panes.len(), 1);
    assert_eq!(layout.panes[0].id, r.parked_pane_2);

    let HostMsg::Snapshot { pane, body, generation, .. } =
        scoped.until(|m| matches!(m, HostMsg::Snapshot { .. })).await
    else {
        unreachable!()
    };
    assert_eq!(pane, r.parked_pane_2);
    let txt = WireGrid::from_body(&body).unwrap().to_snapshot(generation).unwrap().contents();
    assert!(txt.contains("PARKED_P2_MARKER") && !txt.contains("PARKED_P1_SECRET") && !txt.contains("FRONT_HOST_MARKER"), "{txt}");

    // Out-of-scope pane input and destructive global action are rejected.
    scoped.send(&ClientMsg::Input { pane: 1, data_b64: "aGk=".into() }).await;
    scoped.send(&ClientMsg::Act { cmd: ":quit".into() }).await;
    r.tick().await;
    assert!(matches!(
        scoped.until(|m| matches!(m, HostMsg::Error { .. })).await,
        HostMsg::Error { code: ErrorCode::BadRequest, .. }
    ));
    assert!(matches!(
        scoped.until(|m| matches!(m, HostMsg::Error { .. })).await,
        HostMsg::Error { code: ErrorCode::BadRequest, .. }
    ));
    assert_eq!(r.plane.wm.config().history_session, "front");
}

#[tokio::test(start_paused = true)]
async fn v1_window_coord_resolves_parked_session_window() {
    let mut r = rig();
    let (mut scoped, _st) = r.connect();
    assert_eq!(scoped.hello("win", 1, vec![]).await, 1);
    scoped
        .send(&ClientMsg::Attach {
            session: "main".into(),
            role: Role::Rw,
            cols: 80,
            rows: 24,
            pane_filter: None,
            scope: None,
            window: Some(format!("w2:{}", r.parked_session)),
        })
        .await;
    tokio::time::sleep(Duration::from_millis(20)).await;
    r.tick().await;

    let HostMsg::Layout { body } = scoped.until(|m| matches!(m, HostMsg::Layout { .. })).await else { unreachable!() };
    let layout = WireLayout::from_body(&body).unwrap();
    assert_eq!(layout.panes.len(), 1);
    assert_eq!(layout.panes[0].id, r.parked_pane_2);

    let HostMsg::Snapshot { pane, body, generation, .. } =
        scoped.until(|m| matches!(m, HostMsg::Snapshot { .. })).await
    else {
        unreachable!()
    };
    assert_eq!(pane, r.parked_pane_2);
    let txt = WireGrid::from_body(&body).unwrap().to_snapshot(generation).unwrap().contents();
    assert!(txt.contains("PARKED_P2_MARKER") && !txt.contains("PARKED_P1_SECRET") && !txt.contains("FRONT_HOST_MARKER"), "{txt}");
    assert_eq!(r.plane.wm.config().history_session, "front");
}

#[tokio::test(start_paused = true)]
async fn v1_active_session_pane_scoped_rejects_act_without_mutating_focus() {
    let mut r = rig();
    let front_p1 = r.plane.wm.active_pane_id();
    let front_p2 = r.plane.wm.split_focused(SplitDirection::Vertical).unwrap();
    let _ = r.plane.wm.apply(Action::FocusPane(front_p1));
    assert_eq!(r.plane.wm.active_pane_id(), front_p1);
    r.tick().await;

    let (mut scoped, _st) = r.connect();
    assert_eq!(scoped.hello("front-pane", 1, vec![]).await, 1);
    scoped
        .send(&ClientMsg::Attach {
            session: "main".into(),
            role: Role::Rw,
            cols: 80,
            rows: 24,
            pane_filter: None,
            scope: Some(AttachScope::Panes { session: Some("front".into()), panes: vec![front_p2] }),
            window: None,
        })
        .await;
    tokio::time::sleep(Duration::from_millis(20)).await;

    scoped.send(&ClientMsg::Act { cmd: format!(":focus {front_p2}") }).await;
    scoped.send(&ClientMsg::Act { cmd: ":clear".into() }).await;
    r.tick().await;
    assert!(matches!(
        scoped.until(|m| matches!(m, HostMsg::Error { .. })).await,
        HostMsg::Error { code: ErrorCode::BadRequest, .. }
    ));
    assert!(matches!(
        scoped.until(|m| matches!(m, HostMsg::Error { .. })).await,
        HostMsg::Error { code: ErrorCode::BadRequest, .. }
    ));
    assert_eq!(r.plane.wm.active_pane_id(), front_p1);
    assert_eq!(r.plane.wm.config().history_session, "front");
}

#[tokio::test(start_paused = true)]
async fn v2_thin_scoped_attach_composes_parked_session_independently() {
    let mut r = rig();
    let (mut thin, _tt) = r.connect();
    assert_eq!(thin.hello("bilterm-thin", 2, vec![CAP_COMPOSE.into()]).await, 2);
    thin.send(&ClientMsg::Attach {
        session: SCREEN_SESSION.into(),
        role: Role::Rw,
        cols: 80,
        rows: 24,
        pane_filter: None,
        scope: Some(AttachScope::Session(r.parked_session.clone())),
        window: None,
    })
    .await;
    tokio::time::sleep(Duration::from_millis(20)).await;
    r.tick().await;
    let HostMsg::Snapshot { pane, body, generation, .. } =
        thin.until(|m| matches!(m, HostMsg::Snapshot { .. })).await
    else {
        unreachable!()
    };
    assert_eq!(pane, SCREEN_PANE);
    let txt = WireGrid::from_body(&body).unwrap().to_snapshot(generation).unwrap().contents();
    assert!(txt.contains("PARKED_P2_MARKER"), "{txt}");
    assert!(!txt.contains("FRONT_HOST_MARKER"), "{txt}");
    assert_eq!(r.plane.wm.config().history_session, "front");
}
