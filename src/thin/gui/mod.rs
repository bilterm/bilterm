//! GUI thin client (thin-client plan PR 11, opt-in `bilterm --thin-gui`; windows on Linux/X11 and
//! macOS/CoreText): attaches to host `main` like `bilterm --thin` but as `ClientKind::Gui`, and paints the
//! composed cell stream plus `Surfaces` in a native window through the in-process GUI's canvas.
//!
//! Two halves talk over channels: the async session ([`session`], on tokio: link, reconnect,
//! notices, clipboard, image paste, URL opening, ping, all through [`super::session_core`]) and
//! the window thread (event loop and painting), which only ever sees [`ToWindow`] messages and
//! answers with [`FromWindow`] events. AppKit wants the main thread, so on macOS the window runs
//! there and the session on the tokio workers; elsewhere the window gets a blocking thread. See
//! `docs/plans/gui-thin-client-spike.md`.

#[cfg(any(target_os = "macos", test))]
pub mod mac_core;
pub mod session;
pub mod window_core;

use std::sync::mpsc as std_mpsc;

use crossterm::event::Event;
use tokio::sync::mpsc;

use crate::attach::client::link::{ComposeOpts, LinkError};
use crate::attach::compose::{ClientInfo, ColorDepth, InfoOs, InfoSurface};
use crate::attach::sideband::{SurfaceItem, CAP_IMAGE_UPLOAD, CAP_OPEN_URL, CAP_SURFACES};
use crate::vt::snapshot::GridSnapshot;

/// Switch selecting the GUI thin client (opt-in until the soak; plan decision 6).
pub const SWITCH: &str = super::THIN_GUI_SWITCH;

/// Session -> window.
#[derive(Debug)]
pub enum ToWindow {
    /// A new composed grid to paint.
    Frame(Box<GridSnapshot>),
    /// The complete pixel-placement list (validated by the session; the window decodes).
    Surfaces { screen_cols: u16, screen_rows: u16, items: Vec<SurfaceItem> },
    /// The notice line (`None` clears it).
    Notice(Option<String>),
    /// Window title, already stripped of control characters.
    Title(String),
    Bell,
    /// Overlay rects and smooth-scroll hints (11d, validated): `GuiSurfaces::apply_layer`.
    Layer(session::GuiLayerUpdate),
    /// The host's `:font` / `:fontsize` changed (11d, validated): apply it to this window.
    Font(crate::attach::gui_layer::FontNotice),
    /// The session ended: close the window.
    Quit,
}

/// Window -> session.
#[derive(Debug)]
pub enum FromWindow {
    /// A key or mouse event, cell-granular.
    Input(Event),
    /// The window's grid and pixel size changed (also sent once at start).
    Resize { cols: u16, rows: u16, px_w: u32, px_h: u32 },
    /// The measured cell size changed (font load, client-local font zoom).
    CellPx(u16, u16),
    /// The user asked to close the window (close button, `Cmd+Q`); it stays open while the
    /// host asks for confirmation.
    CloseRequested,
    /// The window is gone.
    Closed,
    /// The window could not be created or died.
    Failed(String),
}

/// The window thread's ends of the channels. `wake` becomes readable whenever `rx` has a new
/// message or the session is gone, so a window can block on its display connection and the
/// session together (one `poll`, no busy loop).
pub struct WindowEnds {
    pub rx: std_mpsc::Receiver<ToWindow>,
    pub tx: mpsc::UnboundedSender<FromWindow>,
    pub wake: window_core::WakeRx,
}

/// What a GUI window tells the host about itself (`surface = gui`, so keys resolve with the GUI
/// `KeyEnv`; it paints RGBA surfaces natively).
pub fn gui_client_info(cell_px: (u16, u16)) -> ClientInfo {
    ClientInfo {
        os: match crate::input::keyenv::HostOs::detect() {
            crate::input::keyenv::HostOs::MacOs => InfoOs::Macos,
            crate::input::keyenv::HostOs::Windows => InfoOs::Windows,
            crate::input::keyenv::HostOs::Linux => InfoOs::Linux,
        },
        surface: InfoSurface::Gui,
        kitty_kb: true,
        inside_tmux: false,
        cell_px_w: cell_px.0,
        cell_px_h: cell_px.1,
        color_depth: ColorDepth::Truecolor,
        graphics: vec!["kitty".to_string()],
        browsers: crate::url_open::installed_browser_ids(),
    }
}

/// Capabilities a GUI client offers beside `compose`: pixels (with the 11d GUI pixel layer and
/// font notice), image paste and URL opening.
pub fn gui_caps() -> Vec<String> {
    let mut caps: Vec<String> = [CAP_SURFACES, CAP_IMAGE_UPLOAD, CAP_OPEN_URL].iter().map(|c| (*c).to_string()).collect();
    caps.push(crate::attach::sideband::CAP_QUIT_CONFIRM.to_string());
    caps.extend(session::gui_sideband_caps());
    caps
}

/// Entry point for `bilterm --thin-gui`: returns the process exit code.
pub async fn run(args: &[String]) -> i32 {
    use crate::attach::client::{EXIT_IO, EXIT_REFUSED};
    let cfg = super::load_config(args).unwrap_or_default();
    let opts = ComposeOpts {
        client_name: "bilterm-gui".into(),
        info: gui_client_info((cfg.cell_width_px.max(8), cfg.cell_height_px.max(16))),
        env: super::term::current_env(),
        extra_caps: gui_caps(),
        scope: None,
        window: None,
        read_only: false,
    };
    let Some((connector, link, ())) = super::connect_local(100, 32, &opts, || Ok(())).await else { return EXIT_IO };
    let link = match link {
        Ok(l) => l,
        Err(e @ (LinkError::HostTooOld { .. } | LinkError::Refused(_) | LinkError::Host(..) | LinkError::Handshake(_))) => {
            eprintln!("bilterm: {e}");
            return EXIT_REFUSED;
        }
        Err(e) => {
            eprintln!("bilterm: cannot attach to the host: {e}");
            return EXIT_IO;
        }
    };
    let image_limits = cfg.clipboard.images.settings().limits;
    let (waker, wake) = match window_core::wake_pair() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("bilterm: cannot create the window wake pipe: {e}");
            return EXIT_IO;
        }
    };
    let (to_tx, to_rx) = std_mpsc::channel::<ToWindow>();
    let (from_tx, from_rx) = mpsc::unbounded_channel::<FromWindow>();
    let ends = WindowEnds { rx: to_rx, tx: from_tx, wake };
    let session = async move {
        let mut target = session::GuiTarget { connector, opts, image_limits };
        let mut io = session::WindowIo::new(from_rx, ChannelSink { tx: to_tx, waker });
        let outcome = session::run(&mut target, link, &mut io).await;
        io.sink.send_quit();
        outcome
    };
    #[cfg(target_os = "macos")]
    let outcome = {
        // `main` drives this future with `block_on` on the main thread: keep it for AppKit.
        let session = tokio::spawn(session);
        window(ends, cfg);
        match session.await {
            Ok(o) => o,
            Err(e) => super::session_core::Outcome { code: EXIT_IO, message: format!("session task failed: {e}") },
        }
    };
    #[cfg(not(target_os = "macos"))]
    let outcome = {
        let window = tokio::task::spawn_blocking(move || window(ends, cfg));
        let outcome = session.await;
        let _ = window.await;
        outcome
    };
    if !outcome.message.is_empty() {
        eprintln!("bilterm: {}", outcome.message);
    }
    outcome.code
}

/// The real window sink: a channel to the window thread plus its wake pipe (woken after every
/// message, and by `Drop` so a window blocked in `poll` sees the session end).
pub struct ChannelSink {
    tx: std_mpsc::Sender<ToWindow>,
    waker: window_core::Waker,
}

impl ChannelSink {
    fn send_quit(&mut self) {
        session::WindowSink::send(self, ToWindow::Quit);
    }
}

impl session::WindowSink for ChannelSink {
    fn send(&mut self, m: ToWindow) {
        let _ = self.tx.send(m);
        self.waker.wake();
    }
    fn gui_layer(&mut self, layer: session::GuiLayerUpdate) {
        self.send(ToWindow::Layer(layer));
    }
    fn font(&mut self, font: crate::attach::gui_layer::FontNotice) {
        self.send(ToWindow::Font(font));
    }
}

impl Drop for ChannelSink {
    fn drop(&mut self) {
        self.waker.wake();
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn window(ends: WindowEnds, cfg: crate::config::BiltermConfig) {
    let tx = ends.tx.clone();
    if let Err(e) = crate::ui::gui_font::linux_x11::thin_x11::run_thin_x11(ends, cfg) {
        let _ = tx.send(FromWindow::Failed(e.to_string()));
    }
}

#[cfg(target_os = "macos")]
fn window(ends: WindowEnds, cfg: crate::config::BiltermConfig) {
    let tx = ends.tx.clone();
    if let Err(e) = crate::ui::gui_macos::thin_cocoa::run_thin_cocoa(ends, cfg) {
        let _ = tx.send(FromWindow::Failed(e.to_string()));
    }
}
