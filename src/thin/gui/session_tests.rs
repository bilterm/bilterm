//! GUI session tests with a fake window sink and a fake host on a duplex pipe: no window, no
//! socket, no real clipboard.

use std::time::Duration;

use crossterm::event::{KeyEvent, KeyModifiers};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::*;
use crate::attach::frame::{Direction, FrameReader};
use crate::attach::msg::{ByeReason, HostMsg};
use crate::attach::wire_grid::WireGrid;
use crate::vt::snapshot::GridSnapshot;

/// What the fake window saw.
#[derive(Debug)]
enum Got {
    Win(ToWindow),
    Clip(String),
    Layer(GuiLayerUpdate),
    Font(FontNotice),
}

struct FakeSink(mpsc::UnboundedSender<Got>);

impl WindowSink for FakeSink {
    fn send(&mut self, m: ToWindow) {
        let _ = self.0.send(Got::Win(m));
    }
    fn set_clipboard(&mut self, text: &str) {
        let _ = self.0.send(Got::Clip(text.into()));
    }
    fn gui_layer(&mut self, layer: GuiLayerUpdate) {
        let _ = self.0.send(Got::Layer(layer));
    }
    fn font(&mut self, font: FontNotice) {
        let _ = self.0.send(Got::Font(font));
    }
}

/// A fake host: answers the handshake, forwards every client message to `from_client`, and
/// writes whatever the test pushes into `to_client`; dropping `to_client` hangs up.
struct Host {
    to_client: mpsc::UnboundedSender<HostMsg>,
    from_client: mpsc::UnboundedReceiver<ClientMsg>,
}

async fn fake_host() -> (ThinLink, Host) {
    let (a, b) = tokio::io::duplex(1 << 20);
    let (to_tx, mut to_rx) = mpsc::unbounded_channel::<HostMsg>();
    let (from_tx, from_rx) = mpsc::unbounded_channel::<ClientMsg>();
    tokio::spawn(async move {
        let (mut rd, mut wr) = tokio::io::split(b);
        let reader = tokio::spawn(async move {
            let (mut fr, mut buf, mut hello) = (FrameReader::new(Direction::ClientToHost), vec![0u8; 65536], true);
            loop {
                let n = match rd.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                for f in fr.push_all(&buf[..n]).unwrap() {
                    if std::mem::take(&mut hello) {
                        continue;
                    }
                    if from_tx.send(ClientMsg::decode(&f).unwrap()).is_err() {
                        return;
                    }
                }
            }
        });
        // The first frame (`Hello`) is answered before anything the test sends.
        let ok = HostMsg::HelloOk { proto: 2, host_version: crate::version_info::VERSION.into(), host_name: "h".into(), host_pid: 7, caps: vec![], sessions: vec![], client_id: 3 };
        tokio::time::sleep(Duration::from_millis(20)).await;
        wr.write_all(&ok.encode().unwrap()).await.unwrap();
        while let Some(m) = to_rx.recv().await {
            if wr.write_all(&m.encode().unwrap()).await.is_err() {
                break;
            }
        }
        let _ = wr.shutdown().await;
        reader.abort();
    });
    let link = crate::attach::client::link::Link::connect(Box::new(a) as crate::thin::connect::BoxStream, crate::attach::msg::Role::Rw, 80, 24).await.unwrap();
    (link, Host { to_client: to_tx, from_client: from_rx })
}

fn target(dir: &std::path::Path) -> GuiTarget {
    let opts = ComposeOpts { client_name: "t".into(), info: super::super::gui_client_info((9, 18)), env: vec![], extra_caps: vec![], scope: None, window: None, read_only: false };
    GuiTarget { connector: Connector::local(dir.to_path_buf(), "main".into(), dir.join("host-main.attach.sock")), opts, image_limits: ImageLimits::default() }
}

fn snapshot(text: &str) -> HostMsg {
    let mut g = GridSnapshot::empty(2, 10);
    for (i, c) in text.chars().enumerate() {
        g.grid_rows[0].cells[i].grapheme = c.to_string();
    }
    let mut body = WireGrid::from(&g).to_body();
    body.insert("title".into(), "t1 - bilterm".into());
    HostMsg::Snapshot { pane: SCREEN_PANE, seq: 1, generation: 1, body }
}

async fn next_client(h: &mut Host, want: impl Fn(&ClientMsg) -> bool) -> ClientMsg {
    loop {
        let m = tokio::time::timeout(Duration::from_secs(5), h.from_client.recv()).await.expect("client message").expect("open");
        if want(&m) {
            return m;
        }
    }
}

async fn next_win(rx: &mut mpsc::UnboundedReceiver<Got>, want: impl Fn(&Got) -> bool) -> Got {
    loop {
        let g = tokio::time::timeout(Duration::from_secs(5), rx.recv()).await.expect("window message").expect("open");
        if want(&g) {
            return g;
        }
    }
}

type Running = tokio::task::JoinHandle<Outcome>;

fn start(dir: &std::path::Path, link: ThinLink) -> (Running, mpsc::UnboundedSender<FromWindow>, mpsc::UnboundedReceiver<Got>) {
    let (win_tx, win_rx) = mpsc::unbounded_channel();
    let (got_tx, got_rx) = mpsc::unbounded_channel();
    let mut t = target(dir);
    let task = tokio::spawn(async move {
        let mut io = WindowIo::new(win_rx, FakeSink(got_tx));
        run(&mut t, link, &mut io).await
    });
    (task, win_tx, got_rx)
}

#[tokio::test]
async fn frames_title_bell_clipboard_and_input_flow_between_window_and_host() {
    let dir = tempfile::tempdir().unwrap();
    let (link, mut host) = fake_host().await;
    let (task, win, mut got) = start(dir.path(), link);
    win.send(FromWindow::Resize { cols: 120, rows: 40, px_w: 1080, px_h: 720 }).unwrap();
    // Start: the window's facts reach the host.
    assert!(matches!(next_client(&mut host, |m| matches!(m, ClientMsg::ClientInfo { .. })).await, ClientMsg::ClientInfo { info } if info.cell_px_w == 9));
    let resize = next_client(&mut host, |m| matches!(m, ClientMsg::Event { ev: crate::attach::compose::ClientEvent::Resize { cols: 120, .. } })).await;
    assert!(matches!(resize, ClientMsg::Event { ev: crate::attach::compose::ClientEvent::Resize { rows: 40, px_w: Some(1080), .. } }));

    host.to_client.send(snapshot("hello")).unwrap();
    // The title goes out with the frame's message, the grid right after it.
    assert!(matches!(next_win(&mut got, |g| matches!(g, Got::Win(ToWindow::Title(_)))).await, Got::Win(ToWindow::Title(t)) if t == "t1 - bilterm"));
    let Got::Win(ToWindow::Frame(g)) = next_win(&mut got, |g| matches!(g, Got::Win(ToWindow::Frame(_)))).await else { unreachable!() };
    assert_eq!(g.row_text(0), "hello");
    assert!(matches!(next_client(&mut host, |m| matches!(m, ClientMsg::Ack { .. })).await, ClientMsg::Ack { pane: SCREEN_PANE, seq: 1 }));

    host.to_client.send(HostMsg::Bell { pane: 0 }).unwrap();
    next_win(&mut got, |g| matches!(g, Got::Win(ToWindow::Bell))).await;
    host.to_client.send(HostMsg::ClipboardSet { pane: 0, data_b64: "aGk=".into(), kind: "c".into() }).unwrap();
    assert!(matches!(next_win(&mut got, |g| matches!(g, Got::Clip(_))).await, Got::Clip(t) if t == "hi"));

    win.send(FromWindow::Input(Event::Key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE)))).unwrap();
    let key = next_client(&mut host, |m| matches!(m, ClientMsg::Event { ev: crate::attach::compose::ClientEvent::Key { .. } })).await;
    assert!(matches!(key, ClientMsg::Event { ev: crate::attach::compose::ClientEvent::Key { code, .. } } if code == "x"));

    win.send(FromWindow::CellPx(11, 22)).unwrap();
    assert!(matches!(next_client(&mut host, |m| matches!(m, ClientMsg::ClientInfo { .. })).await, ClientMsg::ClientInfo { info } if (info.cell_px_w, info.cell_px_h) == (11, 22)));

    // Closing the window detaches.
    win.send(FromWindow::Closed).unwrap();
    next_client(&mut host, |m| matches!(m, ClientMsg::Detach {})).await;
    assert_eq!(task.await.unwrap(), out(EXIT_DETACHED, ""));
}

#[tokio::test]
async fn a_valid_surface_frame_reaches_the_window_and_a_bad_one_becomes_a_notice() {
    let dir = tempfile::tempdir().unwrap();
    let (link, host) = fake_host().await;
    let (task, win, mut got) = start(dir.path(), link);
    let item = |col| SurfaceItem { id: 1, rev: 1, col, row: 0, cols: 2, rows: 1, px_w: 1, px_h: 1, data_b64: Some("AAAA/w==".into()) };
    host.to_client.send(HostMsg::Surfaces { screen_cols: 10, screen_rows: 2, items: vec![item(0)] }).unwrap();
    assert!(matches!(next_win(&mut got, |g| matches!(g, Got::Win(ToWindow::Surfaces { .. }))).await, Got::Win(ToWindow::Surfaces { items, .. }) if items.len() == 1));
    host.to_client.send(HostMsg::Surfaces { screen_cols: 10, screen_rows: 2, items: vec![item(9)] }).unwrap();
    let n = next_win(&mut got, |g| matches!(g, Got::Win(ToWindow::Notice(Some(_))))).await;
    assert!(matches!(n, Got::Win(ToWindow::Notice(Some(t))) if t.contains("malformed pixel frame")));
    win.send(FromWindow::Closed).unwrap();
    assert_eq!(task.await.unwrap().code, EXIT_DETACHED);
}

#[tokio::test]
async fn gui_layer_and_font_notice_reach_the_window_sink_validated() {
    let dir = tempfile::tempdir().unwrap();
    let (link, host) = fake_host().await;
    let (task, win, mut got) = start(dir.path(), link);
    let rect = |col, cols| CellRect { col, row: 0, cols, rows: 1 };
    let layer = |overlays: Vec<CellRect>| HostMsg::GuiLayer { screen_cols: 10, screen_rows: 2, overlays, scroll: vec![ScrollHint { rect: rect(0, 10), phase_milli: 300 }] };
    host.to_client.send(layer(vec![rect(2, 3)])).unwrap();
    let Got::Layer(l) = next_win(&mut got, |g| matches!(g, Got::Layer(_))).await else { unreachable!() };
    assert_eq!((l.overlays, l.scroll[0].phase_milli), (vec![rect(2, 3)], 300));
    // A rect off the screen is refused whole and noted once.
    host.to_client.send(layer(vec![rect(8, 5)])).unwrap();
    let n = next_win(&mut got, |g| matches!(g, Got::Win(ToWindow::Notice(Some(_))) | Got::Layer(_))).await;
    assert!(matches!(n, Got::Win(ToWindow::Notice(Some(t))) if t.contains("malformed pixel frame")));
    // A font notice with a control character never reaches the window; a valid one does.
    host.to_client.send(HostMsg::FontNotice { family: "Evil\x1b[2J".into(), size_pt: 12, scale_pct: 100 }).unwrap();
    host.to_client.send(HostMsg::FontNotice { family: "IBM Plex Mono".into(), size_pt: 14, scale_pct: 125 }).unwrap();
    let Got::Font(f) = next_win(&mut got, |g| matches!(g, Got::Font(_))).await else { unreachable!() };
    assert_eq!(f, FontNotice { family: "IBM Plex Mono".into(), size_pt: 14, scale_pct: 125 });
    win.send(FromWindow::Closed).unwrap();
    assert_eq!(task.await.unwrap().code, EXIT_DETACHED);
}

#[test]
fn a_gui_window_offers_the_11d_sideband_caps() {
    let caps = super::super::gui_caps();
    for c in [CAP_GUI_PIXELS, CAP_FONT_NOTICE, crate::attach::sideband::CAP_SURFACES] {
        assert!(caps.iter().any(|x| x == c), "{c} in {caps:?}");
    }
}

#[tokio::test]
async fn a_host_bye_ends_the_session() {
    let dir = tempfile::tempdir().unwrap();
    let (link, host) = fake_host().await;
    let (task, _win, _got) = start(dir.path(), link);
    host.to_client.send(HostMsg::Bye { reason: ByeReason::Kicked }).unwrap();
    assert_eq!(task.await.unwrap().code, crate::attach::client::EXIT_KICKED);
}

#[tokio::test]
async fn a_lost_host_that_cannot_return_shows_the_reconnect_notice_then_ends() {
    let dir = tempfile::tempdir().unwrap();
    let (link, host) = fake_host().await;
    let (task, _win, mut got) = start(dir.path(), link);
    drop(host); // hang up without a Bye
    let n = next_win(&mut got, |g| matches!(g, Got::Win(ToWindow::Notice(Some(t))) if t.contains("reconnecting"))).await;
    assert!(matches!(n, Got::Win(ToWindow::Notice(Some(_)))));
    let o = task.await.unwrap();
    assert_eq!((o.code, o.message.as_str()), (EXIT_IO, "the host is no longer running"));
}

#[tokio::test]
async fn a_failed_window_ends_the_session_with_its_reason() {
    let dir = tempfile::tempdir().unwrap();
    let (link, _host) = fake_host().await;
    let (task, win, _got) = start(dir.path(), link);
    win.send(FromWindow::Failed("no display".into())).unwrap();
    assert_eq!(task.await.unwrap(), out(EXIT_IO, "no display"));
}

#[test]
fn host_clipboard_payloads_are_validated_before_the_native_clipboard() {
    assert_eq!(clipboard_text("c", "aGk=").as_deref(), Some("hi"));
    assert_eq!(clipboard_text("", "aGk=").as_deref(), Some("hi"));
    assert_eq!(clipboard_text("x;y", "aGk="), None);
    assert_eq!(clipboard_text("c", "not base64!"), None);
    assert_eq!(clipboard_text("c", ""), None);
    let big = "A".repeat(MAX_CLIPBOARD_BYTES / 3 * 4 + 8);
    assert_eq!(clipboard_text("c", &big), None, "over the clipboard cap");
}
