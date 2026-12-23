//! The GUI thin client's session (plan step 11b): the link side of `--thin-gui`, on tokio. It
//! owns the composed [`Screen`] and drives everything through [`crate::thin::session_core`]
//! (input pacing, notices, URL gesture window, image paste upload, ping, `Bye`, reconnect with
//! backoff); the window only receives [`ToWindow`] messages through a [`WindowSink`], so the
//! whole session is testable with a fake sink and no window.
//!
//! Not here (deferred): the live host-upgrade prompt (the GUI shows the plain skew notice).

use std::time::Instant;

use crossterm::event::{KeyEvent, Event, KeyCode, KeyModifiers};
use tokio::sync::mpsc;

use super::{FromWindow, ToWindow};
use crate::attach::sideband::CAP_QUIT_CONFIRM;
use crate::attach::client::link::{ComposeOpts, LinkError};
use crate::attach::client::{EXIT_DETACHED, EXIT_IO, EXIT_PROTOCOL};
use crate::attach::compose::SCREEN_PANE;
use crate::attach::limits::{MAX_ATTACH_COLS, MAX_ATTACH_ROWS, MAX_CLIPBOARD_BYTES};
use crate::attach::msg::ClientMsg;
use crate::attach::gui_layer::{validate_gui_layer, CellRect, FontNotice, ScrollHint, CAP_FONT_NOTICE, CAP_GUI_PIXELS};
use crate::attach::limits::SurfaceLimits;
use crate::attach::sideband::{validate_surfaces_with, SurfaceItem, CAP_IMAGE_UPLOAD};
use crate::clipboard_image::ImageLimits;
use crate::thin::connect::{Connector, ThinLink};
use crate::thin::screen::Screen;
use crate::thin::session_core::{
    join_notices, out, reconnect, restart_notice, skew_notice, Drive, HostSink, LinkState, Outcome, ReconnectUi, Step, UiInput, RECONNECT_WINDOW, SHUTDOWN_GRACE, TICK,
};

/// Where the window's messages go. The real one is a channel to the window thread.
pub trait WindowSink {
    fn send(&mut self, m: ToWindow);
    /// Host `OSC 52` text for the native clipboard (a seam so tests never touch the real one).
    fn set_clipboard(&mut self, text: &str) {
        crate::clipboard::set_system_clipboard(text);
    }
    /// The host's overlay rects and smooth-scroll hints (11d, validated). The window applies them
    /// with [`crate::thin::gui_paint::GuiSurfaces::apply_layer`]. Default: dropped.
    fn gui_layer(&mut self, _layer: GuiLayerUpdate) {}
    /// The host font changed (`:font` / `:fontsize`, validated): the window applies it locally and
    /// reports its new cell size with `FromWindow::CellPx`. Default: dropped.
    fn font(&mut self, _font: FontNotice) {}
}

/// One validated `GuiLayer` for the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuiLayerUpdate {
    pub screen_cols: u16,
    pub screen_rows: u16,
    pub overlays: Vec<CellRect>,
    pub scroll: Vec<ScrollHint>,
}

/// The 11d capabilities a GUI client offers (`gui_pixels` needs `surfaces`); part of `gui_caps`.
pub fn gui_sideband_caps() -> Vec<String> {
    [CAP_GUI_PIXELS, CAP_FONT_NOTICE].iter().map(|c| (*c).to_string()).collect()
}

/// Where to reconnect to and how to introduce ourselves.
pub struct GuiTarget {
    pub connector: Connector,
    /// Kept current with the window's cell size, so a reconnect reports the right `ClientInfo`.
    pub opts: ComposeOpts,
    pub image_limits: ImageLimits,
}

/// The session's view of the window: its events, its sink, and its last reported geometry.
pub struct WindowIo<S: WindowSink> {
    pub rx: mpsc::UnboundedReceiver<FromWindow>,
    pub sink: S,
    /// Grid in cells, pixel size of the drawing area.
    pub grid: (u16, u16),
    pub px: (Option<u32>, Option<u32>),
    shown_notice: Option<String>,
}

impl<S: WindowSink> WindowIo<S> {
    pub fn new(rx: mpsc::UnboundedReceiver<FromWindow>, sink: S) -> Self {
        Self { rx, sink, grid: (100, 32), px: (None, None), shown_notice: None }
    }

    /// Sends the notice only when it changed.
    fn notice(&mut self, text: Option<&str>) {
        if self.shown_notice.as_deref() != text {
            self.shown_notice = text.map(str::to_string);
            self.sink.send(ToWindow::Notice(self.shown_notice.clone()));
        }
    }

    fn set_geometry(&mut self, cols: u16, rows: u16, px_w: u32, px_h: u32) {
        self.grid = (cols.clamp(1, MAX_ATTACH_COLS), rows.clamp(1, MAX_ATTACH_ROWS));
        self.px = ((px_w > 0).then_some(px_w), (px_h > 0).then_some(px_h));
    }
}

/// Host side effects for a window: bell, title and pixels go to the window, the clipboard to the
/// native clipboard (validated and size-capped here, never as escapes).
struct GuiSink<'a, S: WindowSink> {
    io: &'a mut WindowIo<S>,
    /// Surface caps of this link (`gui_pixels` granted: the larger GUI caps).
    lim: SurfaceLimits,
}

/// Decodes a host `OSC 52` payload for the native clipboard: plain base64 within the clipboard
/// cap, UTF-8 (lossy), selections `c`/`p`/`s`/`0`-`7` (all map to the one native clipboard).
pub fn clipboard_text(kind: &str, data_b64: &str) -> Option<String> {
    let kind = if kind.is_empty() { "c" } else { kind };
    if kind.len() > 8 || !kind.bytes().all(|b| matches!(b, b'c' | b'p' | b'q' | b's' | b'0'..=b'7')) {
        return None;
    }
    let bytes = crate::attach::input::decode_b64_capped(data_b64, MAX_CLIPBOARD_BYTES).ok()?;
    (!bytes.is_empty()).then(|| String::from_utf8_lossy(&bytes).into_owned())
}

impl<S: WindowSink> HostSink for GuiSink<'_, S> {
    fn bell(&mut self) {
        self.io.sink.send(ToWindow::Bell);
    }
    fn title(&mut self, title: &str) {
        self.io.sink.send(ToWindow::Title(title.to_string()));
    }
    fn clipboard(&mut self, kind: &str, data_b64: &str) {
        if let Some(text) = clipboard_text(kind, data_b64) {
            self.io.sink.set_clipboard(&text);
        }
    }
    fn surfaces(&mut self, screen_cols: u16, screen_rows: u16, items: &[SurfaceItem]) -> Result<(), String> {
        validate_surfaces_with(screen_cols, screen_rows, items, &self.lim).map_err(|e| e.to_string())?;
        self.io.sink.send(ToWindow::Surfaces { screen_cols, screen_rows, items: items.to_vec() });
        Ok(())
    }
    fn gui_layer(&mut self, screen_cols: u16, screen_rows: u16, overlays: &[CellRect], scroll: &[ScrollHint]) -> Result<(), String> {
        validate_gui_layer(screen_cols, screen_rows, overlays, scroll).map_err(|e| e.to_string())?;
        self.io.sink.gui_layer(GuiLayerUpdate { screen_cols, screen_rows, overlays: overlays.to_vec(), scroll: scroll.to_vec() });
        Ok(())
    }
    fn font(&mut self, font: &FontNotice) {
        self.io.sink.font(font.clone());
    }
}

/// Runs the session until it ends (window closed, host said goodbye, host gone for good).
pub async fn run<S: WindowSink>(target: &mut GuiTarget, link: ThinLink, io: &mut WindowIo<S>) -> Outcome {
    let mut screen = Screen::default();
    let mut link = link;
    let mut next_upload = 0u64;
    let mut pending = join_notices(target.connector.attached_notice(), skew_notice(&link.info.host_version));
    loop {
        match drive(target, &mut screen, &mut link, io, &mut next_upload, pending.take()).await {
            Drive::Exit(o) => return o,
            Drive::Lost { why, deliberate } => {
                let why = target.connector.explain(&why).await;
                let old_pid = link.info.host_pid;
                let window = if deliberate { SHUTDOWN_GRACE } else { RECONNECT_WINDOW };
                let size = io.grid;
                let mut ui = GuiReconnect { io: &mut *io };
                match reconnect(&mut ui, &target.connector, &target.opts, size, &why, deliberate, window).await {
                    Ok(l) => {
                        let restarted = restart_notice(deliberate, old_pid, l.info.host_pid);
                        if restarted.is_some() {
                            io.sink.send(ToWindow::Bell); // a crashed host that came back is worth a bell
                        }
                        pending = join_notices(restarted, skew_notice(&l.info.host_version));
                        link = l;
                    }
                    Err(o) => return o,
                }
            }
        }
    }
}

/// The window's part of reconnecting: the reason as the notice line; Ctrl-C or closing gives up.
struct GuiReconnect<'a, S: WindowSink> {
    io: &'a mut WindowIo<S>,
}

impl<S: WindowSink> ReconnectUi for GuiReconnect<'_, S> {
    fn show(&mut self, text: &str) {
        self.io.notice(Some(text));
    }
    async fn next_input(&mut self) -> UiInput {
        match self.io.rx.recv().await {
            None | Some(FromWindow::Closed | FromWindow::CloseRequested) => UiInput::Closed,
            Some(FromWindow::Failed(_)) => UiInput::Closed,
            Some(FromWindow::Input(Event::Key(k))) if k.code == KeyCode::Char('c') && k.modifiers.contains(KeyModifiers::CONTROL) => UiInput::Cancel,
            Some(FromWindow::Resize { cols, rows, px_w, px_h }) => {
                self.io.set_geometry(cols, rows, px_w, px_h);
                UiInput::Resize(self.io.grid.0, self.io.grid.1)
            }
            Some(_) => UiInput::Other,
        }
    }
}

/// Tells the host this window's cell size (for pixel surfaces) and current grid.
async fn announce<S: WindowSink>(target: &GuiTarget, link: &mut ThinLink, st: &mut LinkState, io: &WindowIo<S>) -> Result<(), LinkError> {
    link.send(&ClientMsg::ClientInfo { info: target.opts.info.clone() }).await?;
    st.on_input(&Event::Resize(io.grid.0, io.grid.1), io.px, target.image_limits);
    crate::thin::session_core::flush(link, &mut st.queue).await
}

async fn drive<S: WindowSink>(target: &mut GuiTarget, screen: &mut Screen, link: &mut ThinLink, io: &mut WindowIo<S>, next_upload: &mut u64, first_notice: Option<String>) -> Drive {
    let mut st = LinkState::new(link.info.caps.iter().any(|c| c == CAP_IMAGE_UPLOAD), first_notice);
    st.local_files = target.opts.extra_caps.iter().any(|c| c == crate::attach::sideband::CAP_OPEN_PATH_LOCAL);
    let lim = SurfaceLimits::for_gui_pixels(link.info.caps.iter().any(|c| c == CAP_GUI_PIXELS));
    let mut tick = tokio::time::interval(TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut new_frame = false;
    if let Err(e) = announce(target, link, &mut st, io).await {
        return crate::thin::session_core::lost(link, e.to_string()).await;
    }
    loop {
        if std::mem::take(&mut new_frame)
            && let Some(s) = screen.snapshot()
        {
            io.sink.send(ToWindow::Frame(Box::new(s.clone())));
        }
        if std::mem::take(&mut st.dirty) {
            io.notice(st.notice_text());
        }
        let lost: String = tokio::select! {
            ev = io.rx.recv() => match ev {
                None | Some(FromWindow::Closed) => {
                    let _ = link.send(&ClientMsg::Detach {}).await;
                    return Drive::Exit(out(EXIT_DETACHED, ""));
                }
                // A host that can ask "are you sure?" decides; an older one just loses the client.
                Some(FromWindow::CloseRequested) if link.info.caps.iter().any(|c| c == CAP_QUIT_CONFIRM) => {
                    let quit = KeyEvent::new(KeyCode::Char('q'), KeyModifiers::SUPER);
                    st.on_input(&Event::Key(quit), io.px, target.image_limits);
                    match crate::thin::session_core::flush(link, &mut st.queue).await { Ok(()) => continue, Err(e) => e.to_string() }
                }
                Some(FromWindow::CloseRequested) => {
                    let _ = link.send(&ClientMsg::Detach {}).await;
                    return Drive::Exit(out(EXIT_DETACHED, ""));
                }
                Some(FromWindow::Failed(e)) => return Drive::Exit(out(EXIT_IO, e)),
                Some(FromWindow::CellPx(w, h)) => {
                    target.opts.info.cell_px_w = w;
                    target.opts.info.cell_px_h = h;
                    match link.send(&ClientMsg::ClientInfo { info: target.opts.info.clone() }).await { Ok(()) => continue, Err(e) => e.to_string() }
                }
                Some(FromWindow::Resize { cols, rows, px_w, px_h }) => {
                    io.set_geometry(cols, rows, px_w, px_h);
                    st.on_input(&Event::Resize(io.grid.0, io.grid.1), io.px, target.image_limits);
                    match crate::thin::session_core::flush(link, &mut st.queue).await { Ok(()) => continue, Err(e) => e.to_string() }
                }
                Some(FromWindow::Input(ev)) => {
                    st.on_input(&ev, io.px, target.image_limits);
                    match crate::thin::session_core::flush(link, &mut st.queue).await { Ok(()) => continue, Err(e) => e.to_string() }
                }
            },
            cap = st.probe_done() => {
                st.on_probe(cap, next_upload);
                match crate::thin::session_core::flush(link, &mut st.queue).await { Ok(()) => continue, Err(e) => e.to_string() }
            }
            msg = link.recv() => match msg {
                Ok(m) => {
                    let applied = match screen.apply(m) {
                        Ok(a) => a,
                        Err(e) => return Drive::Exit(out(EXIT_PROTOCOL, format!("protocol error: {e}"))),
                    };
                    match st.on_applied(applied, &mut GuiSink { io: &mut *io, lim }) {
                        Step::Continue => continue,
                        Step::Frame(seq) => {
                            new_frame = true;
                            if let Some(t) = screen.take_title() {
                                io.sink.send(ToWindow::Title(t));
                            }
                            match link.send(&ClientMsg::Ack { pane: SCREEN_PANE, seq }).await { Ok(()) => continue, Err(e) => e.to_string() }
                        }
                        Step::Exit(o) => return Drive::Exit(o),
                        Step::Lost { why, deliberate } => return Drive::Lost { why, deliberate },
                    }
                }
                Err(LinkError::Frame(_) | LinkError::Msg(_)) => return Drive::Exit(out(EXIT_PROTOCOL, "malformed data from the host")),
                Err(e) => e.to_string(),
            },
            _ = tick.tick() => {
                let now = Instant::now();
                st.expire_notice(now);
                match st.on_tick(link, now).await { Ok(()) => continue, Err(e) => e.to_string() }
            }
        };
        return crate::thin::session_core::lost(link, lost).await;
    }
}

#[cfg(test)]
#[path = "session_tests.rs"]
mod tests;
