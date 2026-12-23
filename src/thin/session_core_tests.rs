//! Front-end-agnostic session tests (moved from `thin::session`, plus the shared host-message
//! effects through a fake [`HostSink`]).

use super::*;
use crate::attach::client::EXIT_KICKED;

#[derive(Default)]
pub(crate) struct FakeSink {
    pub bells: usize,
    pub titles: Vec<String>,
    pub clips: Vec<(String, String)>,
    pub surfaces: Vec<usize>,
    pub refuse_surfaces: bool,
    pub opened: Vec<String>,
}

impl HostSink for FakeSink {
    fn bell(&mut self) {
        self.bells += 1;
    }
    fn title(&mut self, title: &str) {
        self.titles.push(title.into());
    }
    fn clipboard(&mut self, kind: &str, data_b64: &str) {
        self.clips.push((kind.into(), data_b64.into()));
    }
    fn surfaces(&mut self, _c: u16, _r: u16, items: &[SurfaceItem]) -> Result<(), String> {
        if self.refuse_surfaces {
            return Err("bad".into());
        }
        self.surfaces.push(items.len());
        Ok(())
    }
    fn open_url(&mut self, url: &str, _browser: Option<&str>) -> Result<String, String> {
        self.opened.push(url.into());
        Ok(format!("opened {url}"))
    }
}

#[test]
fn bye_reasons_split_into_exit_and_reconnect() {
    assert_eq!(bye(ByeReason::ClientQuit).unwrap().code, EXIT_DETACHED);
    assert_eq!(bye(ByeReason::Kicked).unwrap().code, EXIT_KICKED);
    assert!(bye(ByeReason::HostShutdown).unwrap_err().1, "a deliberate shutdown gets the short grace window");
    for r in [ByeReason::LaggedResyncFailed, ByeReason::IdleTimeout, ByeReason::Unknown] {
        assert!(!bye(r).unwrap_err().1);
    }
}

/// A handshaken link whose host then says `bye` and hangs up (a fake host on a duplex pipe).
pub(crate) async fn link_then_bye(bye: Option<ByeReason>) -> ThinLink {
    use crate::attach::frame::{Direction, FrameReader};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (a, mut b) = tokio::io::duplex(8192);
    let host = tokio::spawn(async move {
        let (mut r, mut buf, mut got) = (FrameReader::new(Direction::ClientToHost), [0u8; 1024], 0);
        while got < 2 {
            let n = b.read(&mut buf).await.unwrap();
            let before = got;
            got += r.push_all(&buf[..n]).unwrap().len();
            if before == 0 && got >= 1 {
                let ok = HostMsg::HelloOk { proto: 1, host_version: "t".into(), host_name: "h".into(), host_pid: 7, caps: vec![], sessions: vec![], client_id: 3 };
                b.write_all(&ok.encode().unwrap()).await.unwrap();
            }
        }
        b.write_all(&HostMsg::Pong { n: 1 }.encode().unwrap()).await.unwrap();
        if let Some(reason) = bye {
            b.write_all(&HostMsg::Bye { reason }.encode().unwrap()).await.unwrap();
        }
    });
    let link = crate::attach::client::link::Link::connect(Box::new(a) as super::super::connect::BoxStream, crate::attach::msg::Role::Rw, 80, 24).await.unwrap();
    host.await.unwrap(); // the host side is closed now: our next write fails
    link
}

#[tokio::test]
async fn a_failed_send_after_the_host_said_bye_is_that_bye_not_a_crash() {
    // `:quit --end` races our Ack: the write hits EPIPE while the Bye sits unread.
    let mut link = link_then_bye(Some(ByeReason::HostShutdown)).await;
    let e = link.send(&ClientMsg::Ping { n: 1 }).await.unwrap_err();
    assert!(matches!(lost(&mut link, e.to_string()).await, Drive::Lost { deliberate: true, .. }), "host shutdown gets the deliberate path");
    let mut link = link_then_bye(Some(ByeReason::Kicked)).await;
    assert!(matches!(lost(&mut link, "x".into()).await, Drive::Exit(o) if o.code == EXIT_KICKED));
}

#[tokio::test]
async fn a_silent_hang_up_stays_an_unannounced_loss() {
    let mut link = link_then_bye(None).await;
    let e = link.send(&ClientMsg::Ping { n: 1 }).await.unwrap_err();
    assert!(matches!(lost(&mut link, e.to_string()).await, Drive::Lost { deliberate: false, .. }));
}

#[test]
fn restart_notice_only_for_a_new_host_after_an_unannounced_loss() {
    assert_eq!(restart_notice(false, 1, 2).as_deref(), Some(HOST_RESTARTED_NOTICE));
    assert_eq!(restart_notice(false, 7, 7), None, "same process: just a dropped link");
    assert_eq!(restart_notice(true, 1, 2), None, "live hand-off keeps the shells");
}

#[test]
fn jitter_stays_within_a_quarter_of_the_base() {
    for salt in 0..200 {
        let d = jitter(Duration::from_millis(1000), salt);
        assert!(d >= Duration::from_millis(750) && d <= Duration::from_millis(1250), "{d:?}");
    }
}

#[test]
fn host_effects_go_through_the_sink() {
    let mut st = LinkState::new(false, None);
    let mut sink = FakeSink::default();
    assert_eq!(st.on_applied(Applied::Nothing, &mut sink), Step::Continue);
    st.dirty = false;
    assert_eq!(st.on_applied(Applied::Frame { seq: 9 }, &mut sink), Step::Frame(9));
    assert!(st.dirty);
    st.on_applied(Applied::Bell, &mut sink);
    st.on_applied(Applied::Clipboard { kind: "c".into(), data_b64: "aGk=".into() }, &mut sink);
    st.on_applied(Applied::Surfaces { screen_cols: 10, screen_rows: 5, items: vec![] }, &mut sink);
    assert_eq!((sink.bells, sink.clips.len(), sink.surfaces.clone()), (1, 1, vec![0]));
    assert_eq!(st.on_applied(Applied::Bye(ByeReason::ClientQuit), &mut sink), Step::Exit(out(EXIT_DETACHED, "")));
    assert!(matches!(st.on_applied(Applied::Bye(ByeReason::HostShutdown), &mut sink), Step::Lost { deliberate: true, .. }));
}

#[test]
fn a_malformed_pixel_frame_is_noted_once() {
    let mut st = LinkState::new(false, None);
    let mut sink = FakeSink { refuse_surfaces: true, ..FakeSink::default() };
    let s = || Applied::Surfaces { screen_cols: 1, screen_rows: 1, items: vec![] };
    st.on_applied(s(), &mut sink);
    assert_eq!(st.notice_text(), Some("ignored a malformed pixel frame from the host"));
    st.notice = None;
    st.on_applied(s(), &mut sink);
    assert_eq!(st.notice_text(), None);
}

#[test]
fn urls_open_only_right_after_a_local_gesture() {
    let mut st = LinkState::new(false, None);
    let mut sink = FakeSink::default();
    let url = || Applied::OpenUrl { url: "https://example.org".into(), browser: None };
    st.on_applied(url(), &mut sink);
    assert!(sink.opened.is_empty());
    assert!(st.notice_text().unwrap().contains("without a recent click"));
    st.last_gesture = Some(Instant::now());
    st.on_applied(url(), &mut sink);
    assert_eq!(sink.opened.len(), 1);
    assert_eq!(st.last_gesture, None, "one gesture opens one URL");
    st.last_gesture = Instant::now().checked_sub(OPEN_URL_GESTURE_WINDOW + Duration::from_secs(1));
    st.on_applied(url(), &mut sink);
    assert_eq!(sink.opened.len(), 1, "a stale gesture does not count");
}

#[test]
fn remote_transport_client_ignores_file_urls_from_the_host() {
    let mut st = LinkState::new(false, None);
    let mut sink = FakeSink::default();
    for url in ["file:///etc/hosts", "FILE:///etc/hosts"] {
        st.last_gesture = Some(Instant::now());
        st.on_applied(Applied::OpenUrl { url: url.into(), browser: None }, &mut sink);
        assert!(sink.opened.is_empty(), "{url}");
        assert!(st.notice_text().unwrap().contains("local"), "{:?}", st.notice_text());
    }
    st.local_files = true;
    st.last_gesture = Some(Instant::now());
    st.on_applied(Applied::OpenUrl { url: "file:///etc/hosts".into(), browser: None }, &mut sink);
    assert_eq!(sink.opened, ["file:///etc/hosts"]);
}

#[test]
fn host_errors_become_notices_and_rate_limits_back_off() {
    let mut st = LinkState::new(false, None);
    let mut sink = FakeSink::default();
    st.on_applied(Applied::HostError(ErrorCode::RateLimited, "slow".into()), &mut sink);
    assert_eq!(st.notice_text(), Some("host rate-limited input; backing off"));
    st.on_applied(Applied::HostError(ErrorCode::ReadOnly, "ro".into()), &mut sink);
    assert_eq!(st.notice_text(), Some("host says this client is read-only"));
}

#[tokio::test]
async fn input_is_translated_queued_and_marks_gestures() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let mut st = LinkState::new(false, None);
    st.on_input(&Event::Key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE)), (None, None), ImageLimits::default());
    assert!(st.last_gesture.is_some());
    assert_eq!(st.queue.len(), 1);
    // Without the `image_upload` capability a Ctrl+V is an ordinary key.
    st.on_input(&Event::Key(KeyEvent::new(KeyCode::Char('v'), KeyModifiers::CONTROL)), (None, None), ImageLimits::default());
    assert_eq!(st.queue.len(), 2);
}

#[test]
fn notices_expire_after_their_ttl() {
    let mut st = LinkState::new(false, Some("first".into()));
    assert_eq!(st.notice_text(), Some("first"));
    assert!(!st.expire_notice(Instant::now()));
    assert!(st.expire_notice(Instant::now() + LONG_NOTICE_TTL + Duration::from_secs(1)));
    assert_eq!(st.notice_text(), None);
}
