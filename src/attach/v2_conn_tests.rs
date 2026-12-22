//! Version-negotiation matrix (v1/v2 client x v1/v2 host), `compose` gating, role enforcement,
//! rate limits, and the `@screen` stream over real `serve_connection` tasks on duplex pipes.
//! A "v1 host" is a v2 build with `ConnConfig::max_proto = 1`; a "v1 client" sends v1-only
//! frames. Frame bytes a v1 peer would see are checked for header version 1 explicitly.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{duplex, AsyncReadExt, AsyncWriteExt, DuplexStream};
use tokio::sync::{mpsc, watch};

use super::compose::*;
use super::conn::{serve_connection, ConnConfig, ConnEnd, HostInfo};
use super::diff::PaneFrame;
use super::frame::{Frame, FrameReader};
use super::hub::AttachHub;
use super::limits::*;
use super::msg::*;
use super::registry::SharedRegistry;
use crate::vt::VtParser;

struct Peer {
    s: DuplexStream,
    fr: FrameReader,
    q: VecDeque<Frame>,
}

impl Peer {
    async fn send(&mut self, m: &ClientMsg) {
        let _ = self.s.write_all(&m.encode().unwrap()).await;
    }

    async fn recv_frame(&mut self) -> Option<Frame> {
        let mut b = [0u8; 8192];
        loop {
            if let Some(f) = self.q.pop_front() {
                return Some(f);
            }
            let n = tokio::time::timeout(Duration::from_secs(2), self.s.read(&mut b)).await.ok()?.ok()?;
            if n == 0 {
                return None;
            }
            self.q.extend(self.fr.push_all(&b[..n]).unwrap());
        }
    }

    async fn recv(&mut self) -> Option<HostMsg> {
        let f = self.recv_frame().await?;
        Some(HostMsg::decode(&f).unwrap())
    }

    async fn until(&mut self, pred: impl Fn(&HostMsg) -> bool) -> HostMsg {
        loop {
            let m = self.recv().await.expect("stream ended before expected message");
            if pred(&m) {
                return m;
            }
        }
    }

    async fn expect_error(&mut self, code: ErrorCode) {
        let m = self.until(|m| matches!(m, HostMsg::Error { .. })).await;
        assert!(matches!(m, HostMsg::Error { code: c, .. } if c == code), "{m:?}");
    }
}

struct Rig {
    host: Arc<HostInfo>,
    hub: Arc<AttachHub>,
    reg: SharedRegistry,
    sd: watch::Sender<bool>,
    compose_rx: mpsc::Receiver<ComposeRequest>,
}

fn rig(with_compose: bool) -> Rig {
    let hub = Arc::new(AttachHub::new());
    let (ctx, compose_rx) = mpsc::channel(IN_QUEUE_FRAMES);
    let host = Arc::new(HostInfo {
        name: "h".into(),
        pid: 7,
        version: "t".into(),
        caps: vec!["diff".into()],
        requests: None,
        hub: Some(hub.clone()),
        compose: with_compose.then_some(ctx),
    });
    Rig { host, hub, reg: SharedRegistry::new(8), sd: watch::channel(false).0, compose_rx }
}

fn connect(r: &Rig, cfg: ConnConfig) -> (Peer, tokio::task::JoinHandle<ConnEnd>) {
    let (a, b) = duplex(1 << 18);
    let slot = r.reg.reserve().unwrap();
    let (host, rx) = (r.host.clone(), r.sd.subscribe());
    let t = tokio::spawn(serve_connection(b, slot, host, rx, cfg));
    (Peer { s: a, fr: FrameReader::with_max_payload(MAX_ATTACH_FRAME_BYTES), q: VecDeque::new() }, t)
}

fn v1_host() -> ConnConfig {
    ConnConfig { max_proto: 1, ..ConnConfig::default() }
}

fn hello(min: u16, max: u16, caps: &[&str]) -> ClientMsg {
    ClientMsg::Hello {
        proto_min: min,
        proto_max: max,
        client_kind: ClientKind::Tui,
        client_name: "c".into(),
        caps: caps.iter().map(|c| c.to_string()).collect(),
    }
}

fn attach(session: &str, role: Role) -> ClientMsg {
    ClientMsg::Attach { session: session.into(), role, cols: 80, rows: 24, pane_filter: None, scope: None, window: None }
}

fn key() -> ClientMsg {
    ClientMsg::Event { ev: ClientEvent::Key { code: "a".into(), mods: 0, kind: KeyKind::Press, text: None } }
}

async fn greet(p: &mut Peer, h: ClientMsg) -> (u16, Vec<String>, Frame) {
    p.send(&h).await;
    let f = p.recv_frame().await.unwrap();
    match HostMsg::decode(&f).unwrap() {
        HostMsg::HelloOk { proto, caps, .. } => (proto, caps, f),
        m => panic!("{m:?}"),
    }
}

/// The full 2x2 matrix, plus the `compose` cap with and without host support.
#[tokio::test]
async fn version_negotiation_matrix() {
    // (client min, client max, client caps, host cfg, host has compose sink) -> (proto, compose)
    type Case = (u16, u16, &'static [&'static str], ConnConfig, bool, u16, bool);
    let cases: Vec<Case> = vec![
        (1, 1, &[], ConnConfig::default(), true, 1, false),                 // v1 client, v2 host
        (1, 1, &["compose"], ConnConfig::default(), true, 1, false),        // v1 client can't use compose
        (1, 1, &[], v1_host(), true, 1, false),                             // v1 client, v1 host
        (1, 2, &["compose"], v1_host(), true, 1, false),                    // v2 client, v1 host: falls back
        (1, 2, &["compose"], ConnConfig::default(), true, 2, true),         // v2 client, v2 host
        (1, 2, &[], ConnConfig::default(), true, 2, false),                 // v2 client that did not ask
        (1, 2, &["compose"], ConnConfig::default(), false, 2, false),       // host without compositor yet
        (2, 2, &["compose"], ConnConfig::default(), true, 2, true),         // v2-only client, v2 host
    ];
    for (i, (lo, hi, caps, cfg, host_compose, proto, compose)) in cases.into_iter().enumerate() {
        let r = rig(host_compose);
        let (mut p, _t) = connect(&r, cfg);
        let (got, hcaps, frame) = greet(&mut p, hello(lo, hi, caps)).await;
        assert_eq!(got, proto, "case {i}");
        assert_eq!(hcaps.iter().any(|c| c == CAP_COMPOSE), compose, "case {i}: {hcaps:?}");
        assert!(hcaps.iter().any(|c| c == "diff"), "unrelated host caps pass through");
        assert_eq!(frame.proto_version, 1, "HelloOk is a v1 frame so a v1 client can read it");
    }
    // v2-only client against a v1 host: clean refusal naming the host range.
    let r = rig(true);
    let (mut p, t) = connect(&r, v1_host());
    p.send(&hello(2, 2, &["compose"])).await;
    match p.recv().await.unwrap() {
        HostMsg::Refuse { host_proto_min, .. } => assert_eq!(host_proto_min, 1),
        m => panic!("{m:?}"),
    }
    assert_eq!(t.await.unwrap(), ConnEnd::Refused);
}

/// Everything a v2 host sends to a client that negotiated v1 must be parseable by v1 code: only
/// v1 message types, all stamped with header version 1, and `@screen` is unavailable.
#[tokio::test]
async fn v1_client_on_v2_host_sees_only_v1_frames_and_cannot_use_compose() {
    let r = rig(true);
    r.hub.publish_screen(Some(PaneFrame::with_title(VtParser::new(4, 10, 0).snapshot(), "t")));
    let (mut p, _t) = connect(&r, ConnConfig::default());
    greet(&mut p, hello(1, 1, &[])).await;
    p.send(&attach(SCREEN_SESSION, Role::Rw)).await;
    p.expect_error(ErrorCode::BadRequest).await;
    p.send(&key()).await; // a v1 client has no business sending this
    p.expect_error(ErrorCode::UnknownMessage).await;
    p.send(&attach("main", Role::Rw)).await;
    p.send(&ClientMsg::Ping { n: 1 }).await;
    let f = p.recv_frame().await.unwrap();
    assert_eq!(f.proto_version, 1);
    assert_eq!(HostMsg::decode(&f).unwrap(), HostMsg::Pong { n: 1 });
    r.hub.publish(Default::default());
    tokio::time::sleep(Duration::from_millis(50)).await;
    // Whatever else arrives (layout etc.) is v1-stamped, and never the composed pane.
    while let Ok(Some(f)) = tokio::time::timeout(Duration::from_millis(100), p.recv_frame()).await {
        assert_eq!(f.proto_version, 1);
        if let HostMsg::Snapshot { pane, .. } = HostMsg::decode(&f).unwrap() {
            assert_ne!(pane, SCREEN_PANE);
        }
    }
}

#[tokio::test]
async fn v2_client_on_v1_host_cannot_use_compose() {
    let r = rig(true);
    let (mut p, _t) = connect(&r, v1_host());
    let (proto, caps, _) = greet(&mut p, hello(1, 2, &["compose"])).await;
    assert_eq!((proto, caps.contains(&CAP_COMPOSE.to_string())), (1, false));
    p.send(&attach(SCREEN_SESSION, Role::Rw)).await;
    p.expect_error(ErrorCode::BadRequest).await;
    p.send(&attach("main", Role::Rw)).await;
    p.send(&key()).await;
    p.expect_error(ErrorCode::UnknownMessage).await;
    assert!(r.reg_len() == 1, "connection survives soft errors");
}

impl Rig {
    fn reg_len(&self) -> usize {
        self.reg.lock().len()
    }
}

async fn compose_peer(r: &Rig, cfg: ConnConfig, role: Role) -> (Peer, tokio::task::JoinHandle<ConnEnd>) {
    let (mut p, t) = connect(r, cfg);
    let (proto, caps, _) = greet(&mut p, hello(1, 2, &["compose"])).await;
    assert_eq!(proto, 2);
    assert!(caps.contains(&CAP_COMPOSE.to_string()));
    p.send(&attach(SCREEN_SESSION, role)).await;
    tokio::time::sleep(Duration::from_millis(30)).await;
    (p, t)
}

#[tokio::test]
async fn screen_stream_end_to_end_with_ack_and_resync() {
    let r = rig(true);
    let mut vt = VtParser::new(6, 20, 0);
    vt.process(b"composed");
    r.hub.publish_screen(Some(PaneFrame::with_title(vt.snapshot(), "title-1")));
    let (mut p, _t) = compose_peer(&r, ConnConfig::default(), Role::Rw).await;
    r.hub.publish_screen(Some(PaneFrame::with_title(vt.snapshot(), "title-1"))); // wake the stream
    let m = p.until(|m| matches!(m, HostMsg::Snapshot { .. })).await;
    let HostMsg::Snapshot { pane, seq, body, .. } = m else { unreachable!() };
    assert_eq!((pane, seq), (SCREEN_PANE, 1));
    assert_eq!(body["title"], "title-1");
    assert!(serde_json::to_string(&body).unwrap().contains("composed"));
    p.send(&ClientMsg::Ack { pane: SCREEN_PANE, seq: 1 }).await;
    vt.process(b"\r\nmore");
    r.hub.publish_screen(Some(PaneFrame::with_title(vt.snapshot(), "title-1")));
    let m = p.until(|m| matches!(m, HostMsg::Delta { .. })).await;
    assert!(matches!(m, HostMsg::Delta { pane: SCREEN_PANE, seq: 2, .. }));
    // An ack for a frame never sent is a soft error, not a hang-up.
    p.send(&ClientMsg::Ack { pane: SCREEN_PANE, seq: 99 }).await;
    p.expect_error(ErrorCode::BadRequest).await;
}

#[tokio::test]
async fn screen_clients_each_get_their_own_diff_state() {
    let r = rig(true);
    let mut vt = VtParser::new(4, 10, 0);
    r.hub.publish_screen(Some(PaneFrame::with_title(vt.snapshot(), "t")));
    let (mut a, _ta) = compose_peer(&r, ConnConfig::default(), Role::Rw).await;
    let (mut b, _tb) = compose_peer(&r, ConnConfig::default(), Role::Ro).await;
    vt.process(b"x");
    r.hub.publish_screen(Some(PaneFrame::with_title(vt.snapshot(), "t")));
    for p in [&mut a, &mut b] {
        let m = p.until(|m| matches!(m, HostMsg::Snapshot { .. })).await;
        assert!(matches!(m, HostMsg::Snapshot { pane: SCREEN_PANE, .. }));
    }
}

#[tokio::test]
async fn events_route_to_the_compose_sink_and_ro_is_refused() {
    let mut r = rig(true);
    let (mut rw, _t1) = compose_peer(&r, ConnConfig::default(), Role::Rw).await;
    rw.send(&key()).await;
    rw.send(&ClientMsg::Event { ev: ClientEvent::Focus { gained: true } }).await;
    rw.send(&ClientMsg::Event { ev: ClientEvent::Paste { text: "hi".into(), more: false } }).await;
    for _ in 0..3 {
        let req = tokio::time::timeout(Duration::from_secs(2), r.compose_rx.recv()).await.unwrap().unwrap();
        assert!(matches!(req, ComposeRequest::Event { .. }));
    }
    let (mut ro, _t2) = compose_peer(&r, ConnConfig::default(), Role::Ro).await;
    ro.send(&key()).await;
    ro.expect_error(ErrorCode::ReadOnly).await;
    ro.send(&ClientMsg::Env { vars: vec![("DISPLAY".into(), ":0".into())] }).await;
    ro.expect_error(ErrorCode::ReadOnly).await;
    assert!(r.compose_rx.try_recv().is_err(), "nothing from the ro client reached the plane");
}

#[tokio::test]
async fn event_before_attach_is_refused_but_info_and_env_are_accepted() {
    let mut r = rig(true);
    let (mut p, _t) = connect(&r, ConnConfig::default());
    greet(&mut p, hello(1, 2, &["compose"])).await;
    p.send(&key()).await;
    p.expect_error(ErrorCode::BadRequest).await;
    let info = ClientInfo {
        os: InfoOs::Linux, surface: InfoSurface::Tui, kitty_kb: false, inside_tmux: false, cell_px_w: 8, cell_px_h: 16,
        color_depth: ColorDepth::Truecolor, graphics: vec![], browsers: vec![],
    };
    p.send(&ClientMsg::ClientInfo { info: info.clone() }).await;
    p.send(&ClientMsg::Env { vars: vec![("DISPLAY".into(), ":1".into())] }).await;
    let t = Duration::from_secs(2);
    let a = tokio::time::timeout(t, r.compose_rx.recv()).await.unwrap().unwrap();
    let b = tokio::time::timeout(t, r.compose_rx.recv()).await.unwrap().unwrap();
    assert!(matches!(a, ComposeRequest::Info { info: i, .. } if i == info));
    assert!(matches!(b, ComposeRequest::Env { ref vars, .. } if vars[0].0 == "DISPLAY"));
}

#[tokio::test]
async fn invalid_v2_payloads_are_soft_errors_and_the_connection_survives() {
    let r = rig(true);
    let (mut p, _t) = compose_peer(&r, ConnConfig::default(), Role::Rw).await;
    for bad in [
        ClientMsg::Env { vars: vec![("LD_PRELOAD".into(), "/x.so".into())] },
        ClientMsg::Env { vars: vec![("DISPLAY".into(), "a\0b".into())] },
        ClientMsg::Event { ev: ClientEvent::Key { code: "nonsense".into(), mods: 0, kind: KeyKind::Press, text: None } },
        ClientMsg::Event { ev: ClientEvent::Mouse { kind: MouseKind::Down, button: None, col: 9999, row: 0, mods: 0 } },
    ] {
        p.send(&bad).await;
        p.expect_error(ErrorCode::LimitExceeded).await;
    }
    p.send(&ClientMsg::Ping { n: 5 }).await;
    assert_eq!(p.until(|m| matches!(m, HostMsg::Pong { .. })).await, HostMsg::Pong { n: 5 });
}

#[tokio::test]
async fn event_rate_limit_drops_excess_with_rate_limited() {
    let mut r = rig(true);
    let cfg = ConnConfig { events_per_sec: 5, ..ConnConfig::default() }; // burst = 10
    let (mut p, _t) = compose_peer(&r, cfg, Role::Rw).await;
    for _ in 0..20 {
        p.send(&key()).await; // 10 admitted, 10 refused (16 consecutive errors would drop the peer)
    }
    p.expect_error(ErrorCode::RateLimited).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let mut got = 0;
    while r.compose_rx.try_recv().is_ok() {
        got += 1;
    }
    assert!((10..20).contains(&got), "burst admitted, flood dropped: {got}");
    // Control messages have their own bucket: still allowed.
    p.send(&ClientMsg::Env { vars: vec![("DISPLAY".into(), ":0".into())] }).await;
    let req = tokio::time::timeout(Duration::from_secs(2), r.compose_rx.recv()).await.unwrap().unwrap();
    assert!(matches!(req, ComposeRequest::Env { .. }));
}

#[tokio::test]
async fn control_rate_limit_applies_to_info_and_env_together() {
    let mut r = rig(true);
    let (mut p, _t) = compose_peer(&r, ConnConfig::default(), Role::Rw).await;
    for _ in 0..(CONTROL_BURST * 2) {
        p.send(&ClientMsg::Env { vars: vec![("DISPLAY".into(), ":0".into())] }).await;
    }
    p.expect_error(ErrorCode::RateLimited).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let mut got = 0;
    while r.compose_rx.try_recv().is_ok() {
        got += 1;
    }
    assert!(got >= CONTROL_BURST as usize && got < (CONTROL_BURST * 2) as usize, "{got}");
}

#[tokio::test]
async fn paste_bytes_are_metered_and_chunked_pastes_are_capped() {
    let r = rig(true);
    // Byte bucket: a 256 KiB burst, then paste is rate limited like `Input`.
    let (mut p, _t) = compose_peer(&r, ConnConfig::default(), Role::Rw).await;
    let chunk = ClientEvent::Paste { text: "x".repeat(MAX_PASTE_CHUNK_BYTES), more: false };
    for _ in 0..(INPUT_BURST_BYTES / MAX_PASTE_CHUNK_BYTES + 8) {
        p.send(&ClientMsg::Event { ev: chunk.clone() }).await;
    }
    p.expect_error(ErrorCode::RateLimited).await;
    // Total cap: generous byte bucket, endless `more` chain is cut off at MAX_PASTE_TOTAL_BYTES.
    let mut r = rig(true);
    let mut rx = std::mem::replace(&mut r.compose_rx, mpsc::channel(1).1);
    tokio::spawn(async move { while rx.recv().await.is_some() {} });
    let cfg = ConnConfig { input_burst: 64 << 20, input_rate: 64 << 20, events_per_sec: 100_000, ..ConnConfig::default() };
    let (mut p, _t) = compose_peer(&r, cfg, Role::Rw).await;
    let more = ClientEvent::Paste { text: "x".repeat(MAX_PASTE_CHUNK_BYTES), more: true };
    for _ in 0..(MAX_PASTE_TOTAL_BYTES / MAX_PASTE_CHUNK_BYTES + 2) {
        p.send(&ClientMsg::Event { ev: more.clone() }).await;
    }
    p.expect_error(ErrorCode::LimitExceeded).await;
}

#[tokio::test]
async fn resize_event_goes_through_the_size_owner_and_is_not_forwarded() {
    let mut r = rig(true);
    let (mut p, _t) = compose_peer(&r, ConnConfig::default(), Role::Rw).await;
    p.send(&ClientMsg::Event { ev: ClientEvent::Resize { cols: 100, rows: 30, px_w: Some(800), px_h: Some(600) } }).await;
    p.send(&ClientMsg::Event { ev: ClientEvent::Resize { cols: 0, rows: 30, px_w: None, px_h: None } }).await;
    p.expect_error(ErrorCode::LimitExceeded).await;
    tokio::time::sleep(Duration::from_millis(300)).await; // 150 ms debounce
    assert_eq!(r.hub.take_resize(), Some((100, 30)));
    assert!(r.compose_rx.try_recv().is_err());
}

#[tokio::test]
async fn compose_peer_disconnect_releases_everything() {
    let r = rig(true);
    let (p, t) = compose_peer(&r, ConnConfig::default(), Role::Rw).await;
    drop(p);
    assert_eq!(t.await.unwrap(), ConnEnd::Eof);
    assert_eq!(r.reg_len(), 0);
    assert!(!r.hub.has_clients());
}
