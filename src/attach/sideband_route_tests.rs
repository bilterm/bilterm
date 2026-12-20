//! Thin-client PR 9 at the connection + control-plane level over duplex pipes: capability
//! negotiation matrix, a kitty-graphics placement drawn by a pane reaching only the clients that
//! can paint pixels, overlays hiding pixels, and client image uploads being routed to the
//! focused pane (storing is covered by the real-binary e2e: it writes under the runtime dir).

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
use super::sideband::*;
use crate::api::AutomationControlPlane;
use crate::ui::pixel_canvas::base64_encode;

struct Peer {
    s: DuplexStream,
    fr: FrameReader,
    q: VecDeque<Frame>,
    surfaces: Vec<Vec<SurfaceItem>>,
    errors: Vec<(ErrorCode, String)>,
    caps: Vec<String>,
}

impl Peer {
    async fn send(&mut self, m: &ClientMsg) {
        let _ = self.s.write_all(&m.encode().unwrap()).await;
    }

    /// Drains what is arriving, acking snapshots/deltas and collecting `Surfaces` and errors.
    async fn pump(&mut self) {
        let mut b = [0u8; 16384];
        loop {
            while let Some(f) = self.q.pop_front() {
                match HostMsg::decode(&f).unwrap() {
                    HostMsg::Surfaces { items, .. } => self.surfaces.push(items),
                    HostMsg::Error { code, message } => self.errors.push((code, message)),
                    HostMsg::Snapshot { pane, seq, .. } | HostMsg::Delta { pane, seq, .. } => self.send(&ClientMsg::Ack { pane, seq }).await,
                    _ => {}
                }
            }
            match tokio::time::timeout(Duration::from_millis(20), self.s.read(&mut b)).await {
                Ok(Ok(n)) if n > 0 => self.q.extend(self.fr.push_all(&b[..n]).unwrap()),
                _ => return,
            }
        }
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
    Rig { plane, host, reg, sd: watch::channel(false).0 }
}

impl Rig {
    async fn ticks(&mut self, n: usize) {
        for _ in 0..n {
            self.plane.host_tick();
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    }

    async fn client(&self, caps: &[&str], role: Role, proto_max: u16) -> Peer {
        let (a, b) = duplex(1 << 22);
        let slot = self.reg.reserve().unwrap();
        let (host, rx) = (self.host.clone(), self.sd.subscribe());
        let cfg = ConnConfig { max_proto: 2, ..ConnConfig::default() };
        tokio::spawn(async move { let _: ConnEnd = serve_connection(b, slot, host, rx, cfg).await; });
        let mut p = Peer { s: a, fr: FrameReader::with_max_payload(MAX_ATTACH_FRAME_BYTES), q: VecDeque::new(), surfaces: vec![], errors: vec![], caps: vec![] };
        let caps: Vec<String> = caps.iter().map(|c| c.to_string()).collect();
        p.send(&ClientMsg::Hello { proto_min: 1, proto_max, client_kind: ClientKind::Tui, client_name: "t".into(), caps }).await;
        let mut b = [0u8; 4096];
        let n = tokio::time::timeout(Duration::from_secs(2), p.s.read(&mut b)).await.unwrap().unwrap();
        let f = p.fr.push_all(&b[..n]).unwrap().remove(0);
        let HostMsg::HelloOk { caps, .. } = HostMsg::decode(&f).unwrap() else { panic!("no HelloOk") };
        p.caps = caps;
        if proto_max >= 2 {
            p.send(&ClientMsg::Attach { session: SCREEN_SESSION.into(), role, cols: 80, rows: 24, pane_filter: None, scope: None, window: None }).await;
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
        p
    }

    /// Draws a 4x4 opaque red kitty graphic into the focused pane, sized 6x3 cells.
    fn draw_graphic(&mut self) {
        let px: Vec<u8> = (0..16).flat_map(|_| [255u8, 0, 0, 255]).collect();
        let seq = format!("\x1b_Ga=T,f=32,s=4,v=4,c=6,r=3,i=3,q=2;{}\x1b\\", base64_encode(&px));
        self.plane.wm.active_pane_mut().vt_mut().process(seq.as_bytes());
    }
}

const FULL: [&str; 3] = ["compose", "surfaces", "image_upload"];

#[tokio::test(start_paused = true)]
async fn capabilities_are_granted_only_to_v2_compose_clients_that_ask() {
    let r = rig();
    assert_eq!(r.client(&FULL, Role::Rw, 2).await.caps.iter().filter(|c| *c != "compose").cloned().collect::<Vec<_>>(), ["surfaces", "image_upload"]);
    let only_compose = r.client(&["compose"], Role::Rw, 2).await;
    assert!(only_compose.caps.iter().all(|c| c != "surfaces" && c != "image_upload"), "{:?}", only_compose.caps);
    let no_compose = r.client(&["surfaces", "image_upload"], Role::Rw, 2).await;
    assert!(no_compose.caps.is_empty(), "sideband needs compose: {:?}", no_compose.caps);
    let v1 = r.client(&FULL, Role::Rw, 1).await;
    assert!(v1.caps.is_empty(), "a v1 client is never granted v2 capabilities: {:?}", v1.caps);
}

#[tokio::test(start_paused = true)]
async fn kitty_graphic_reaches_only_surfaces_clients_and_updates_on_change() {
    let mut r = rig();
    let mut pix = r.client(&FULL, Role::Rw, 2).await;
    let mut cells = r.client(&["compose"], Role::Rw, 2).await;
    r.draw_graphic();
    r.ticks(4).await;
    pix.pump().await;
    cells.pump().await;
    assert!(cells.surfaces.is_empty(), "a client without the capability gets cells only");
    assert_eq!(pix.surfaces.len(), 1, "sent once, not every tick");
    let item = &pix.surfaces[0][0];
    assert_eq!((item.px_w, item.px_h, item.cols, item.rows), (4, 4, 6, 3));
    let rgba = item.decode_rgba().unwrap().expect("first send carries pixels");
    assert_eq!(&rgba[..4], &[255, 0, 0, 255]);
    r.ticks(3).await;
    pix.pump().await;
    assert_eq!(pix.surfaces.len(), 1, "unchanged placements are not resent");
    // The child clears its graphics: the client is told to drop them.
    r.plane.wm.active_pane_mut().vt_mut().clear_graphics();
    r.ticks(3).await;
    pix.pump().await;
    assert_eq!(pix.surfaces.len(), 2);
    assert!(pix.surfaces[1].is_empty());
    assert!(pix.errors.is_empty(), "{:?}", pix.errors);
}

#[tokio::test(start_paused = true)]
async fn a_late_surfaces_client_is_sent_the_current_pixels() {
    let mut r = rig();
    let mut first = r.client(&FULL, Role::Rw, 2).await;
    r.draw_graphic();
    r.ticks(3).await;
    first.pump().await;
    let mut late = r.client(&FULL, Role::Ro, 2).await;
    r.ticks(3).await;
    late.pump().await;
    assert_eq!(late.surfaces.len(), 1);
    assert!(late.surfaces[0][0].data_b64.is_some(), "its own per-client state: it holds nothing yet");
}

#[tokio::test(start_paused = true)]
async fn an_overlay_hides_pixels_and_closing_it_brings_them_back() {
    let mut r = rig();
    let mut pix = r.client(&FULL, Role::Rw, 2).await;
    r.draw_graphic();
    r.ticks(3).await;
    pix.pump().await;
    assert_eq!(pix.surfaces.len(), 1);
    let action = crate::colon_command::parse_colon_command(":inspector").expect("command").expect("parses");
    r.plane.wm.apply(action).unwrap();
    r.ticks(3).await;
    pix.pump().await;
    assert!(pix.surfaces.last().is_some_and(Vec::is_empty), "modal up: pixels must not cover it");
    r.plane.wm.close_modal();
    r.ticks(3).await;
    pix.pump().await;
    assert!(pix.surfaces.last().is_some_and(|s| s.len() == 1), "modal closed: pixels return");
}

#[tokio::test(start_paused = true)]
async fn image_upload_needs_the_capability_the_rw_role_and_valid_chunks() {
    let mut r = rig();
    let png_like = base64_encode(b"not an image at all");
    let chunk = |seq: u32, total: Option<u64>, last: bool, data: &str| ClientMsg::ImageChunk { id: 1, seq, total, last, data_b64: data.into() };
    // No capability negotiated: refused and nothing reaches the plane.
    let mut plain = r.client(&["compose"], Role::Rw, 2).await;
    plain.send(&chunk(0, Some(19), true, &png_like)).await;
    r.ticks(2).await;
    plain.pump().await;
    assert!(plain.errors.iter().any(|(c, _)| *c == ErrorCode::UnknownMessage), "{:?}", plain.errors);
    // Read-only client: refused.
    let mut ro = r.client(&FULL, Role::Ro, 2).await;
    ro.send(&chunk(0, Some(19), true, &png_like)).await;
    r.ticks(2).await;
    ro.pump().await;
    assert!(ro.errors.iter().any(|(c, _)| *c == ErrorCode::ReadOnly), "{:?}", ro.errors);
    // Declared size over the limit: refused before any byte is kept.
    let mut rw = r.client(&FULL, Role::Rw, 2).await;
    rw.send(&chunk(0, Some(11 * 1024 * 1024), false, &png_like)).await;
    r.ticks(2).await;
    rw.pump().await;
    assert!(rw.errors.iter().any(|(c, m)| *c == ErrorCode::LimitExceeded && m.contains("size limit")), "{:?}", rw.errors);
    // A continuation with no upload, and a chunk that is not base64.
    rw.send(&chunk(3, None, false, &png_like)).await;
    rw.send(&chunk(0, Some(4), false, "!!!!")).await;
    r.ticks(2).await;
    rw.pump().await;
    assert!(rw.errors.iter().filter(|(c, _)| *c == ErrorCode::BadRequest).count() >= 2, "{:?}", rw.errors);
    assert!(r.plane.wm.active_pane().status_message().is_none_or(|m| !m.contains("Pasted")), "nothing was pasted");
}

#[tokio::test(start_paused = true)]
async fn a_complete_upload_is_validated_by_the_host_and_reported_in_the_focused_pane() {
    let mut r = rig();
    let mut rw = r.client(&FULL, Role::Rw, 2).await;
    // Valid framing but the bytes are not an image: the host's own validation (shared with the
    // in-process paste) refuses it and says so on the pane status line. (No file is written.)
    let data = b"definitely not a png".to_vec();
    let mut up = crate::thin::imgup::Uploader::new(1, data).unwrap();
    while let Some(m) = up.next_msg() {
        rw.send(&m).await;
    }
    r.ticks(3).await;
    rw.pump().await;
    assert!(rw.errors.is_empty(), "{:?}", rw.errors);
    let status = r.plane.wm.active_pane().status_message().unwrap_or_default().to_string();
    assert!(status.contains("not a supported image"), "{status}");
    // Disabled in config: refused with the same message the in-process paste gives.
    r.plane.wm.config_mut().clipboard.images.enabled = false;
    let mut up = crate::thin::imgup::Uploader::new(2, b"x".to_vec()).unwrap();
    while let Some(m) = up.next_msg() {
        rw.send(&m).await;
    }
    r.ticks(3).await;
    assert!(r.plane.wm.active_pane().status_message().unwrap_or_default().contains("disabled"));
}
