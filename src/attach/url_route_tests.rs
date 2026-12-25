//! `URL-01` over the composed screen: a thin client's click on a URL makes the host send
//! `OpenUrl` to that client (which opens it on its own machine) and never opens anything on the
//! host. A client without the `open_url` capability gets a status message instead.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{duplex, AsyncReadExt, AsyncWriteExt, DuplexStream};
use tokio::sync::{mpsc, watch};

use super::client::state::ClientState;
use super::compose::*;
use super::conn::{serve_connection, ConnConfig, HostInfo};
use super::frame::FrameReader;
use super::hub::AttachHub;
use super::limits::*;
use super::msg::*;
use super::registry::SharedRegistry;
use super::sideband::{CAP_OPEN_PATH_LOCAL, CAP_OPEN_URL};
use crate::api::AutomationControlPlane;
use crate::wm::url_open::UrlOpenRequest;

const COLS: u16 = 80;
const ROWS: u16 = 24;
const URL: &str = "https://example.com/thin";

struct Peer {
    s: DuplexStream,
    fr: FrameReader,
    q: VecDeque<super::frame::Frame>,
    state: ClientState,
    opens: Vec<HostMsg>,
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

    async fn pump(&mut self) {
        while let Some(m) = self.recv(Duration::from_millis(20)).await {
            if matches!(m, HostMsg::OpenUrl { .. }) {
                self.opens.push(m.clone());
            }
            if let Ok(super::client::state::Applied::Ack { pane, seq }) = self.state.apply(m) {
                self.send(&ClientMsg::Ack { pane, seq }).await;
            }
        }
    }

    /// Screen `(col, row)` of `needle` on the composed frame.
    fn find(&mut self, needle: &str) -> (u16, u16) {
        let snap = self.state.snapshot(SCREEN_PANE).expect("a frame").clone();
        (0..snap.rows)
            .find_map(|r| {
                let line = snap.row_text(r);
                line.find(needle).map(|b| (line[..b].chars().count() as u16, r))
            })
            .unwrap_or_else(|| panic!("{needle:?} not on the composed screen"))
    }

    async fn click(&mut self, (col, row): (u16, u16)) {
        for kind in [MouseKind::Down, MouseKind::Up] {
            let ev = ClientEvent::Mouse { kind, button: Some(MouseButton::Left), col, row, mods: 0 };
            self.send(&ClientMsg::Event { ev }).await;
        }
    }
}

struct Rig {
    plane: AutomationControlPlane,
    host: Arc<HostInfo>,
    reg: SharedRegistry,
    sd: watch::Sender<bool>,
    host_opens: Arc<std::sync::Mutex<Vec<UrlOpenRequest>>>,
}

impl Rig {
    fn new() -> Self {
        let mut plane = AutomationControlPlane::new_headless(ROWS, COLS);
        let hub = Arc::new(AttachHub::new());
        plane.set_attach_hub(hub.clone());
        let reg = SharedRegistry::new(MAX_ATTACH_CLIENTS);
        plane.wm.set_attach_registry(reg.clone());
        let (tx, rx) = mpsc::channel(IN_QUEUE_FRAMES);
        plane.set_attach_requests(rx);
        let (ctx, crx) = mpsc::channel(IN_QUEUE_FRAMES);
        plane.set_compose_requests(crx);
        let host_opens: Arc<std::sync::Mutex<Vec<UrlOpenRequest>>> = Arc::default();
        let sink = host_opens.clone();
        plane.wm.set_url_opener(Some(Box::new(move |r: &UrlOpenRequest| {
            sink.lock().unwrap().push(r.clone());
            Ok("opened on the host".into())
        })));
        plane.wm.config_mut().copy_on_select = false;
        let host = Arc::new(HostInfo {
            name: "h".into(),
            pid: 1,
            version: "t".into(),
            caps: vec![],
            requests: Some(tx),
            hub: Some(hub),
            compose: Some(ctx),
        });
        Self { plane, host, reg, sd: watch::channel(false).0, host_opens }
    }

    async fn ticks(&mut self, n: usize) {
        for _ in 0..n {
            self.plane.host_tick();
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    }

    async fn client(&self, caps: &[&str], browsers: &[&str]) -> Peer {
        let (a, b) = duplex(1 << 20);
        let slot = self.reg.reserve().unwrap();
        tokio::spawn(serve_connection(b, slot, self.host.clone(), self.sd.subscribe(), ConnConfig::default()));
        let mut p = Peer { s: a, fr: FrameReader::with_max_payload(MAX_ATTACH_FRAME_BYTES), q: VecDeque::new(), state: ClientState::new(0), opens: vec![] };
        let caps = std::iter::once("compose").chain(caps.iter().copied()).map(str::to_string).collect();
        p.send(&ClientMsg::Hello { proto_min: 1, proto_max: 2, client_kind: ClientKind::Tui, client_name: "t".into(), caps }).await;
        assert!(matches!(p.recv(Duration::from_secs(2)).await, Some(HostMsg::HelloOk { .. })));
        let info = ClientInfo {
            os: InfoOs::Linux,
            surface: InfoSurface::Tui,
            kitty_kb: false,
            inside_tmux: false,
            cell_px_w: 8,
            cell_px_h: 16,
            color_depth: ColorDepth::Truecolor,
            graphics: vec![],
            browsers: browsers.iter().map(|b| b.to_string()).collect(),
        };
        p.send(&ClientMsg::ClientInfo { info }).await;
        p.send(&ClientMsg::Attach { session: SCREEN_SESSION.into(), role: Role::Rw, cols: COLS, rows: ROWS, pane_filter: None, scope: None, window: None }).await;
        tokio::time::sleep(Duration::from_millis(30)).await;
        p
    }

    fn show_url(&mut self) {
        let mut out = b"\r\n".repeat(6);
        out.extend_from_slice(format!("visit {URL} now\r\n").as_bytes());
        self.plane.wm.active_pane_mut().process_pty_output(&out);
    }
}

#[tokio::test(start_paused = true)]
async fn thin_client_click_opens_on_the_client_not_the_host() {
    let mut r = Rig::new();
    r.show_url();
    let mut a = r.client(&[CAP_OPEN_URL], &["firefox"]).await;
    r.ticks(3).await;
    a.pump().await;
    let at = a.find("example.com");
    a.click(at).await;
    r.ticks(3).await;
    a.pump().await;
    assert_eq!(a.opens, vec![HostMsg::OpenUrl { url: URL.into(), browser: None }]);
    assert!(r.host_opens.lock().unwrap().is_empty(), "nothing opens on the host");

    // The right-click menu lists the client's browsers and a pick goes to the client too.
    let ev = ClientEvent::Mouse { kind: MouseKind::Down, button: Some(MouseButton::Right), col: at.0, row: at.1, mods: 0 };
    a.send(&ClientMsg::Event { ev }).await;
    r.ticks(2).await;
    let items = r.plane.wm.link_menu().expect("menu").items.clone();
    assert_eq!(items[1], crate::wm::link_menu::LinkMenuItem::OpenUrl(Some("firefox".into())));
    a.send(&ClientMsg::Event { ev: ClientEvent::Key { code: "down".into(), mods: 0, kind: KeyKind::Press, text: None } }).await;
    a.send(&ClientMsg::Event { ev: ClientEvent::Key { code: "enter".into(), mods: 0, kind: KeyKind::Press, text: None } }).await;
    r.ticks(3).await;
    a.pump().await;
    assert_eq!(a.opens.last(), Some(&HostMsg::OpenUrl { url: URL.into(), browser: Some("firefox".into()) }));
    assert!(r.host_opens.lock().unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn client_without_open_url_cap_gets_a_message_and_nothing_opens() {
    let mut r = Rig::new();
    r.show_url();
    let mut a = r.client(&[], &[]).await;
    r.ticks(3).await;
    a.pump().await;
    let at = a.find("example.com");
    a.click(at).await;
    r.ticks(3).await;
    a.pump().await;
    assert!(a.opens.is_empty());
    assert!(r.host_opens.lock().unwrap().is_empty());
    let status = r.plane.wm.active_pane().status_message().unwrap_or("").to_string();
    assert!(status.contains("cannot open URLs"), "{status}");
}

#[cfg(unix)]
#[tokio::test(start_paused = true)]
async fn file_urls_go_only_to_a_local_client() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("n.txt"), "hi").unwrap();
    let file = crate::links::path::canonical(&d.path().join("n.txt")).unwrap();
    let url = crate::links::fileurl::file_url_for(&file);
    for (caps, want) in [(&[CAP_OPEN_URL][..], 0), (&[CAP_OPEN_URL, CAP_OPEN_PATH_LOCAL][..], 1)] {
        let mut r = Rig::new();
        r.plane.wm.active_pane_mut().process_pty_output(format!("\r\n\r\n\r\nsee {url}\r\n").as_bytes());
        let mut a = r.client(caps, &[]).await;
        r.ticks(3).await;
        a.pump().await;
        let at = a.find("file://");
        a.click(at).await;
        r.ticks(3).await;
        a.pump().await;
        assert_eq!(a.opens.len(), want, "{caps:?}: {:?}", r.plane.wm.active_pane().status_message());
        assert!(r.host_opens.lock().unwrap().is_empty());
    }
}

#[test]
fn client_info_browsers_are_validated_and_omitted_when_empty() {
    let mut info = ClientInfo {
        os: InfoOs::Linux,
        surface: InfoSurface::Tui,
        kitty_kb: false,
        inside_tmux: false,
        cell_px_w: 0,
        cell_px_h: 0,
        color_depth: ColorDepth::Truecolor,
        graphics: vec![],
        browsers: vec![],
    };
    assert!(!serde_json::to_string(&info).unwrap().contains("browsers"));
    info.browsers = vec!["firefox".into(), "chrome".into()];
    assert!(info.validate().is_ok());
    info.browsers = vec!["/usr/bin/evil".into()];
    assert!(info.validate().is_err());
    info.browsers = vec!["a".into(); crate::url_open::MAX_BROWSERS + 1];
    assert!(info.validate().is_err());
}

#[test]
fn open_url_round_trips_as_a_v2_host_message() {
    let m = HostMsg::OpenUrl { url: URL.into(), browser: Some("firefox".into()) };
    let bytes = m.encode().unwrap();
    let mut fr = FrameReader::with_max_payload(MAX_ATTACH_FRAME_BYTES);
    let frames = fr.push_all(&bytes).unwrap();
    assert_eq!(frames[0].proto_version, 2);
    assert_eq!(HostMsg::decode(&frames[0]).unwrap(), m);
}
