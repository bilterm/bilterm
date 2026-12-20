//! Thin-client 11d at the connection + control-plane level over duplex pipes: capability
//! negotiation of `gui_pixels` / `font_notice`, per-cell-px GUI pixel scenes for GUI clients only,
//! per-cell occlusion (`GuiLayer`) instead of hide-all, and `FontNotice` routing.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{duplex, AsyncReadExt, AsyncWriteExt, DuplexStream};
use tokio::sync::{mpsc, watch};

use super::compose::*;
use super::conn::{serve_connection, ConnConfig, ConnEnd, HostInfo};
use super::frame::{Frame, FrameReader};
use super::gui_layer::{CAP_FONT_NOTICE, CAP_GUI_PIXELS, GUI_SCENE_ID_BASE};
use super::hub::AttachHub;
use super::limits::*;
use super::msg::*;
use super::registry::SharedRegistry;
use super::sideband::{SurfaceItem, CAP_SURFACES};
use crate::action::Action;
use crate::api::AutomationControlPlane;

struct Peer {
    s: DuplexStream,
    fr: FrameReader,
    q: VecDeque<Frame>,
    /// Every host message after `HelloOk`.
    got: Vec<HostMsg>,
    caps: Vec<String>,
}

impl Peer {
    async fn send(&mut self, m: &ClientMsg) {
        let _ = self.s.write_all(&m.encode().unwrap()).await;
    }

    /// Drains what is arriving, acking every frame.
    async fn pump(&mut self) {
        let mut b = [0u8; 65536];
        loop {
            while let Some(f) = self.q.pop_front() {
                let m = HostMsg::decode(&f).unwrap();
                if let HostMsg::Snapshot { pane, seq, .. } | HostMsg::Delta { pane, seq, .. } = &m {
                    let (pane, seq) = (*pane, *seq);
                    self.send(&ClientMsg::Ack { pane, seq }).await;
                }
                self.got.push(m);
            }
            match tokio::time::timeout(Duration::from_millis(20), self.s.read(&mut b)).await {
                Ok(Ok(n)) if n > 0 => self.q.extend(self.fr.push_all(&b[..n]).unwrap()),
                _ => return,
            }
        }
    }

    /// The latest `Surfaces` items received.
    fn surfaces(&self) -> Option<&[SurfaceItem]> {
        self.got.iter().rev().find_map(|m| if let HostMsg::Surfaces { items, .. } = m { Some(&items[..]) } else { None })
    }

    fn scene(&self) -> Option<&SurfaceItem> {
        self.surfaces().and_then(|s| s.iter().find(|i| i.id & 0xf000_0000 == GUI_SCENE_ID_BASE))
    }

    fn layers(&self) -> Vec<&HostMsg> {
        self.got.iter().filter(|m| matches!(m, HostMsg::GuiLayer { .. })).collect()
    }

    fn fonts(&self) -> Vec<&HostMsg> {
        self.got.iter().filter(|m| matches!(m, HostMsg::FontNotice { .. })).collect()
    }
}

struct Rig {
    plane: AutomationControlPlane,
    host: Arc<HostInfo>,
    reg: SharedRegistry,
    sd: watch::Sender<bool>,
}

fn rig() -> Rig {
    let mut plane = AutomationControlPlane::new_headless(16, 48);
    let hub = Arc::new(AttachHub::new());
    plane.set_attach_hub(hub.clone());
    let reg = SharedRegistry::new(MAX_ATTACH_CLIENTS);
    plane.wm.set_attach_registry(reg.clone());
    let (ctx, crx) = mpsc::channel(IN_QUEUE_FRAMES);
    plane.set_compose_requests(crx);
    let host = Arc::new(HostInfo { name: "h".into(), pid: 1, version: "t".into(), caps: vec![], requests: None, hub: Some(hub), compose: Some(ctx) });
    plane.wm.active_pane_mut().execute_canvas_command("circle 12 12 6 fill").unwrap();
    Rig { plane, host, reg, sd: watch::channel(false).0 }
}

fn info(surface: InfoSurface, px: (u16, u16)) -> ClientInfo {
    ClientInfo { os: InfoOs::Linux, surface, kitty_kb: false, inside_tmux: false, cell_px_w: px.0, cell_px_h: px.1, color_depth: ColorDepth::Truecolor, graphics: vec![], browsers: vec![] }
}

impl Rig {
    async fn ticks(&mut self, n: usize) {
        for _ in 0..n {
            self.plane.host_tick();
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    }

    async fn client(&self, surface: InfoSurface, px: (u16, u16), caps: &[&str]) -> Peer {
        let (a, b) = duplex(1 << 23);
        let slot = self.reg.reserve().unwrap();
        let (host, rx) = (self.host.clone(), self.sd.subscribe());
        let cfg = ConnConfig { max_proto: 2, ..ConnConfig::default() };
        tokio::spawn(async move { let _: ConnEnd = serve_connection(b, slot, host, rx, cfg).await; });
        let mut p = Peer { s: a, fr: FrameReader::with_max_payload(MAX_ATTACH_FRAME_BYTES), q: VecDeque::new(), got: Vec::new(), caps: Vec::new() };
        let kind = if surface == InfoSurface::Gui { ClientKind::Gui } else { ClientKind::Tui };
        let caps = std::iter::once(CAP_COMPOSE).chain(caps.iter().copied()).map(str::to_string).collect();
        p.send(&ClientMsg::Hello { proto_min: 1, proto_max: 2, client_kind: kind, client_name: "t".into(), caps }).await;
        let mut b = [0u8; 4096];
        let n = tokio::time::timeout(Duration::from_secs(2), p.s.read(&mut b)).await.unwrap().unwrap();
        let f = p.fr.push_all(&b[..n]).unwrap().remove(0);
        let HostMsg::HelloOk { caps, .. } = HostMsg::decode(&f).unwrap() else { panic!("expected HelloOk") };
        if caps.iter().any(|c| c == CAP_GUI_PIXELS) {
            p.fr.set_max_payload(super::limits::SurfaceLimits::GUI.frame_bytes); // as the client link does
        }
        p.caps = caps;
        p.send(&ClientMsg::ClientInfo { info: info(surface, px) }).await;
        p.send(&ClientMsg::Attach { session: SCREEN_SESSION.into(), role: Role::Rw, cols: 48, rows: 16, pane_filter: None, scope: None, window: None }).await;
        tokio::time::sleep(Duration::from_millis(30)).await;
        p
    }
}

#[tokio::test(start_paused = true)]
async fn gui_caps_are_granted_only_on_top_of_their_base_capability() {
    let r = rig();
    let all = r.client(InfoSurface::Gui, (8, 16), &[CAP_SURFACES, CAP_GUI_PIXELS, CAP_FONT_NOTICE]).await;
    assert!([CAP_SURFACES, CAP_GUI_PIXELS, CAP_FONT_NOTICE].iter().all(|c| all.caps.iter().any(|x| x == c)), "{:?}", all.caps);
    let no_surfaces = r.client(InfoSurface::Gui, (8, 16), &[CAP_GUI_PIXELS, CAP_FONT_NOTICE]).await;
    assert!(!no_surfaces.caps.iter().any(|c| c == CAP_GUI_PIXELS), "gui_pixels needs surfaces: {:?}", no_surfaces.caps);
    assert!(no_surfaces.caps.iter().any(|c| c == CAP_FONT_NOTICE), "font_notice needs only compose");
    let neither = r.client(InfoSurface::Gui, (8, 16), &[]).await;
    assert!(!neither.caps.iter().any(|c| c == CAP_GUI_PIXELS || c == CAP_FONT_NOTICE));
}

#[tokio::test(start_paused = true)]
async fn scenes_are_rendered_per_client_cell_px_and_only_for_gui_pixel_clients() {
    let mut r = rig();
    let mut small = r.client(InfoSurface::Gui, (8, 16), &[CAP_SURFACES, CAP_GUI_PIXELS]).await;
    let mut big = r.client(InfoSurface::Gui, (10, 20), &[CAP_SURFACES, CAP_GUI_PIXELS]).await;
    let mut plain_gui = r.client(InfoSurface::Gui, (8, 16), &[CAP_SURFACES]).await;
    let mut tui = r.client(InfoSurface::Tui, (8, 16), &[CAP_SURFACES, CAP_GUI_PIXELS]).await;
    r.ticks(4).await;
    for p in [&mut small, &mut big, &mut plain_gui, &mut tui] {
        p.pump().await;
    }
    let s = small.scene().expect("scene for the 8x16 client");
    assert_eq!((s.px_w, s.px_h), (s.cols * 8, s.rows * 16), "rendered at its own cell px");
    let b = big.scene().expect("scene for the 10x20 client");
    assert_eq!((b.px_w, b.px_h), (b.cols * 10, b.rows * 20));
    assert_eq!((s.col, s.row, s.cols, s.rows), (b.col, b.row, b.cols, b.rows), "same cells, different pixels");
    assert!(s.data_b64.is_some() && b.data_b64.is_some());
    assert!(plain_gui.scene().is_none() && plain_gui.layers().is_empty(), "no gui_pixels: shared surfaces only");
    assert!(tui.scene().is_none() && tui.layers().is_empty(), "gui_pixels is for GUI surfaces only");
    assert_eq!(small.layers().len(), 1, "the (empty) layer once");
    // Unchanged scene: nothing is re-sent.
    let n = small.got.len();
    r.ticks(3).await;
    small.pump().await;
    assert!(small.got[n..].iter().all(|m| !matches!(m, HostMsg::Surfaces { .. } | HostMsg::GuiLayer { .. })), "{:?}", &small.got[n..]);
}

#[tokio::test(start_paused = true)]
async fn a_scene_past_the_base_surface_cap_still_renders_at_the_gui_clients_cell_px() {
    let mut r = rig();
    let mut gui = r.client(InfoSurface::Gui, (24, 48), &[CAP_SURFACES, CAP_GUI_PIXELS]).await;
    r.ticks(4).await;
    gui.pump().await;
    let s = gui.scene().expect("scene for the 24x48 client");
    assert_eq!((s.px_w, s.px_h), (s.cols * 24, s.rows * 48), "native cell px, not scaled up");
    let bytes = usize::from(s.px_w) * usize::from(s.px_h) * 4;
    assert!(bytes > MAX_SURFACE_RGBA_BYTES, "past the base cap: {bytes}");
    assert!(s.decode_rgba_with(&super::limits::SurfaceLimits::GUI).unwrap().is_some());
}

#[tokio::test(start_paused = true)]
async fn an_overlay_becomes_rects_for_gui_pixel_clients_instead_of_hiding_their_pixels() {
    let mut r = rig();
    let mut gui = r.client(InfoSurface::Gui, (8, 16), &[CAP_SURFACES, CAP_GUI_PIXELS]).await;
    r.ticks(3).await;
    gui.pump().await;
    assert!(gui.scene().is_some());
    let _ = r.plane.wm.apply(Action::HelpToggle);
    r.ticks(3).await;
    gui.pump().await;
    let Some(HostMsg::GuiLayer { overlays, .. }) = gui.layers().last().copied() else { panic!("layer") };
    assert!(!overlays.is_empty(), "the help modal is an overlay rect");
    assert!(gui.scene().is_some(), "the scene stays listed: the client clips it per cell");
    let _ = r.plane.wm.apply(Action::HelpToggle);
    r.ticks(3).await;
    gui.pump().await;
    let Some(HostMsg::GuiLayer { overlays, .. }) = gui.layers().last().copied() else { panic!("layer") };
    assert!(overlays.is_empty(), "closing the modal clears the rects");
}

#[tokio::test(start_paused = true)]
async fn a_host_font_change_is_noticed_to_gui_font_notice_clients_only() {
    let mut r = rig();
    let mut gui = r.client(InfoSurface::Gui, (8, 16), &[CAP_FONT_NOTICE]).await;
    let mut gui_no_cap = r.client(InfoSurface::Gui, (8, 16), &[]).await;
    let mut tui = r.client(InfoSurface::Tui, (8, 16), &[CAP_FONT_NOTICE]).await;
    r.ticks(3).await;
    for p in [&mut gui, &mut gui_no_cap, &mut tui] {
        p.pump().await;
    }
    assert!(gui.fonts().is_empty(), "attaching sends nothing: the client starts from its own font");
    let before = r.plane.wm.config().font_scale_pct;
    let _ = r.plane.wm.apply(Action::FontZoomIn);
    r.ticks(2).await;
    for p in [&mut gui, &mut gui_no_cap, &mut tui] {
        p.pump().await;
    }
    let fonts = gui.fonts();
    assert_eq!(fonts.len(), 1, "{:?}", gui.got);
    let HostMsg::FontNotice { scale_pct, size_pt, .. } = fonts[0] else { unreachable!() };
    assert!(*scale_pct > before && *size_pt == r.plane.wm.config().font_size_pt);
    assert!(gui_no_cap.fonts().is_empty() && tui.fonts().is_empty());
    r.ticks(2).await;
    gui.pump().await;
    assert_eq!(gui.fonts().len(), 1, "sent once per change");
}
