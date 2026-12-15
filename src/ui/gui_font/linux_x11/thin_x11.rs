//! X11 window of the GUI thin client (`bilterm --thin-gui`, plan PR 11, productionized in 11e):
//! the in-process GUI's window and Xft canvas, fed by the session over channels
//! ([`crate::thin::gui`]) instead of a local `WindowManager`. It sends input as crossterm events
//! (cell-granular) and its geometry, and paints whatever composed grid, surfaces and notice the
//! session last sent.
//!
//! - Event-driven: the thread blocks in one `poll` on the X connection fd and the session's wake
//!   pipe ([`window_core::wait_readable`]); nothing runs while nothing happens.
//! - Fonts come from the client's own config ([`GuiFontPrefs::from_config`]) and the zoom is
//!   client-local (plan decision 4): `Ctrl+=`/`Ctrl+-`/`Ctrl+0` and `Ctrl+wheel` change this
//!   window's font only, then report the new cell size and grid to the host.
//! - DPI-ready: fonts are rasterized at the display's `Xft.dpi` (96 when unset).
//! - 11d: pixel surfaces (host-rendered scenes and agents textures at this window's cell px) are
//!   clipped per cell under the host's overlay rects, smooth-scrolling rows are offset, and a host
//!   `:font` / `:fontsize` (`FontNotice`) is applied to this window's font.

use std::ffi::{CStr, CString};
use std::os::fd::AsRawFd;
use std::time::{Duration, Instant};

use super::*;
use crate::thin::gui::window_core::{self, ClientZoom, TextDump, ZoomStep};
use crate::thin::gui::{FromWindow, ToWindow, WindowEnds};
use crate::thin::gui_paint::{grid_to_surface, overlay_notice, GuiDefaults, GuiSurfaces};
use crate::vt::snapshot::GridSnapshot;

type FromTx = tokio::sync::mpsc::UnboundedSender<FromWindow>;

/// Input-to-paint samples and per-frame paint cost, printed on exit with `BILTERM_GUI_SPIKE_STATS=1`.
#[derive(Default)]
struct Stats {
    frames: usize,
    wakes: usize,
    paint: Vec<Duration>,
    input_to_paint: Vec<Duration>,
}

fn pct(v: &mut [Duration], p: usize) -> Duration {
    if v.is_empty() {
        return Duration::ZERO;
    }
    v.sort();
    v[(v.len() * p / 100).min(v.len() - 1)]
}

impl Stats {
    fn print(&mut self) {
        let (p50, p95) = (pct(&mut self.paint, 50), pct(&mut self.paint, 95));
        let (i50, i95) = (pct(&mut self.input_to_paint, 50), pct(&mut self.input_to_paint, 95));
        eprintln!(
            "gui-thin: frames={} wakes={} paint(prep+present) p50={p50:.2?} p95={p95:.2?} key->painted n={} p50={i50:.2?} p95={i95:.2?}",
            self.frames,
            self.wakes,
            self.input_to_paint.len()
        );
    }
}

/// Symbols the thin window needs beyond [`X11Api`] (looked up in the same libX11).
struct ThinSyms {
    connection_number: unsafe extern "C" fn(*mut c_void) -> c_int,
    get_default: Option<unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> *mut c_char>,
}

impl ThinSyms {
    fn load(api: &X11Api) -> Option<Self> {
        Some(Self {
            // SAFETY: `_lib_x11` is the non-null libX11 handle X11Api::load dlopen'd (never closed), and XConnectionNumber has the `int (Display*)` signature of the field type.
            connection_number: unsafe { load_sym(api._lib_x11, b"XConnectionNumber\0") }?,
            // SAFETY: same live libX11 handle; XGetDefault matches `char* (Display*, const char*, const char*)`; a missing symbol yields None.
            get_default: unsafe { load_sym(api._lib_x11, b"XGetDefault\0") },
        })
    }

    /// The display's `Xft.dpi` resource, else 96.
    fn dpi(&self, dpy: *mut c_void) -> u32 {
        let Some(get) = self.get_default else { return window_core::DEFAULT_DPI };
        // SAFETY: `dpy` is the non-null display from XOpenDisplay (still open), and both arguments are NUL-terminated C-string literals.
        let raw = unsafe { get(dpy, c"Xft".as_ptr(), c"dpi".as_ptr()) };
        if raw.is_null() {
            return window_core::DEFAULT_DPI;
        }
        // SAFETY: `raw` is non-null (checked above) and points to a NUL-terminated string owned by Xlib that stays valid while `dpy` is open; it is copied out immediately.
        window_core::parse_xft_dpi(&unsafe { CStr::from_ptr(raw) }.to_string_lossy()).unwrap_or(window_core::DEFAULT_DPI)
    }
}

/// The window's font and geometry state.
struct Geometry {
    prefs: GuiFontPrefs,
    base_pt: u16,
    zoom: ClientZoom,
    dpi: u32,
    win: (u32, u32),
    cell: (u16, u16),
    grid: (u16, u16),
}

impl Geometry {
    fn send_size(&self, tx: &FromTx) {
        let _ = tx.send(FromWindow::Resize { cols: self.grid.0, rows: self.grid.1, px_w: self.win.0, px_h: self.win.1 });
    }

    /// Re-measures the font at the current zoom; on a new cell size tells the session (cell px
    /// for pixel surfaces, then the new grid) and republishes the size hints.
    fn sync_font(&mut self, api: &X11Api, dpy: *mut c_void, win: c_ulong, canvas: &mut X11GuiCanvas, tx: &FromTx) -> bool {
        self.prefs.size_pt = self.zoom.size_pt(self.base_pt);
        let (cw, ch, _) = canvas.sync_font_at_dpi(&self.prefs, self.dpi);
        if (cw, ch) == self.cell {
            return false;
        }
        self.cell = (cw, ch);
        publish_size_hints(api, dpy, win, cw, ch, self.win.0, self.win.1);
        let _ = tx.send(FromWindow::CellPx(cw, ch));
        let g = window_core::grid_for(self.win.0, self.win.1, cw, ch);
        if g != self.grid {
            self.grid = g;
            self.send_size(tx);
        }
        true
    }
}

pub fn run_thin_x11(ends: WindowEnds, cfg: crate::config::BiltermConfig) -> Result<()> {
    let gui = |m: &str| crate::error::BiltermError::GuiUnavailable(m.into());
    let api = X11Api::load().ok_or_else(|| gui("libX11 could not be loaded"))?;
    let syms = ThinSyms::load(&api).ok_or_else(|| gui("libX11 lacks XConnectionNumber"))?;
    // SAFETY: XOpenDisplay accepts a null name (use $DISPLAY); the result is null-checked before any use.
    let dpy = unsafe { (api.x_open_display)(null()) };
    if dpy.is_null() {
        return Err(gui("cannot open the X display (DISPLAY unset or unreachable)"));
    }
    // SAFETY: `dpy` is the non-null display just opened; it is closed only at the end of this function.
    let display_fd = unsafe { (syms.connection_number)(dpy) };
    let defaults = GuiDefaults::from_config(&cfg);
    // SAFETY: `dpy` is the open, non-null display.
    let root = unsafe { (api.x_default_root_window)(dpy) };
    let (win_w, win_h) = DEFAULT_WINDOW_PX;
    // SAFETY: `dpy` is the open display and `root` its default root window.
    let win = unsafe { (api.x_create_simple_window)(dpy, root, 80, 60, win_w, win_h, 0, 0, 0) };
    // SAFETY: `dpy` is the open display; the atom name is a NUL-terminated C-string literal.
    let mut wm_delete = unsafe { (api.x_intern_atom)(dpy, c"WM_DELETE_WINDOW".as_ptr(), 0) };
    let title = CString::new("bilterm").unwrap_or_default();
    // SAFETY: `dpy` is open and `win` was created on it; `title` is a NUL-terminated CString alive for the calls, and `wm_delete` is a valid 1-element atom array matching the count of 1.
    unsafe {
        (api.x_store_name)(dpy, win, title.as_ptr());
        super::wm_icon::apply_wm_icon_and_class(&api, dpy, win);
        (api.x_set_wm_protocols)(dpy, win, &mut wm_delete, 1);
        (api.x_select_input)(dpy, win, KEY_PRESS_MASK | BUTTON_PRESS_MASK | BUTTON_RELEASE_MASK | POINTER_MOTION_MASK | EXPOSURE_MASK | STRUCTURE_NOTIFY_MASK);
        (api.x_map_window)(dpy, win);
    }
    let prefs = GuiFontPrefs::from_config(&cfg);
    let mut canvas = X11GuiCanvas::new(&api, dpy, win, &prefs);
    let zoom = ClientZoom::from_pct(cfg.font_scale_pct);
    let mut geo = Geometry { base_pt: prefs.size_pt, prefs, zoom, dpi: syms.dpi(dpy), win: (win_w, win_h), cell: (0, 0), grid: (0, 0) };
    let tx = ends.tx.clone();
    if !geo.sync_font(&api, dpy, win, &mut canvas, &tx) {
        let _ = tx.send(FromWindow::CellPx(geo.cell.0, geo.cell.1));
    }
    geo.grid = window_core::grid_for(geo.win.0, geo.win.1, geo.cell.0, geo.cell.1);
    geo.send_size(&tx);
    let send_input = |ev: Event| {
        let _ = tx.send(FromWindow::Input(ev));
    };

    let mut snap: Option<Box<GridSnapshot>> = None;
    let mut notice: Option<String> = None;
    let mut surfaces = GuiSurfaces::default();
    let mut surface = GuiFrameSurface::new(geo.cell.0, geo.cell.1);
    let mut stats = Stats::default();
    let mut dump = TextDump::from_env();
    let mut pending_input: Option<Instant> = None;
    let (mut dirty, mut left_down, mut last_motion) = (true, false, None::<(u16, u16)>);
    'run: loop {
        let mut zoom: Option<ZoomStep> = None;
        // SAFETY: `dpy` is the open display, used only from this thread.
        while unsafe { (api.x_pending)(dpy) } > 0 {
            let mut xev = XEvent { pad: [0; 24] };
            // SAFETY: `xev` is a full 24-long XEvent (the size of Xlib's XEvent), so XNextEvent's write stays in bounds; `dpy` is open.
            unsafe { (api.x_next_event)(dpy, &mut xev) };
            let (cw, ch) = geo.cell;
            let vp = Rect::new(0, 0, geo.grid.0, geo.grid.1);
            // SAFETY: every XEvent variant starts with the `int type` field, and `xev` was fully written by XNextEvent (and zero-initialised via `pad`).
            match unsafe { xev.type_ } {
                KEY_PRESS => {
                    // SAFETY: `type_` is KeyPress, so XNextEvent filled the XKeyEvent variant (plain Copy data).
                    let mut kev = unsafe { xev.key };
                    if let Some(k) = translate_x11_key_event(&api, &mut kev) {
                        if let Some(step) = window_core::zoom_key(&k) {
                            zoom = Some(step);
                            continue;
                        }
                        pending_input.get_or_insert_with(Instant::now);
                        send_input(Event::Key(k));
                    }
                }
                BUTTON_PRESS | BUTTON_RELEASE => {
                    // SAFETY: `type_` is ButtonPress/ButtonRelease, so the XButtonEvent variant is the one XNextEvent filled.
                    let bev = unsafe { xev.button };
                    let (column, row) = pixel_to_cell_coords(bev.x, bev.y, cw, ch, vp);
                    let modifiers = modifiers_from_x11_state(bev.state);
                    // SAFETY: `type_` is the common leading field of every XEvent variant and is always initialised.
                    let down = unsafe { xev.type_ } == BUTTON_PRESS;
                    if down
                        && matches!(bev.button, 4 | 5)
                        && let Some(step) = window_core::zoom_wheel(modifiers, bev.button == 4)
                    {
                        zoom = Some(step);
                        continue;
                    }
                    let kind = match (bev.button, down) {
                        (1, true) => { left_down = true; MouseEventKind::Down(MouseButton::Left) }
                        (1, false) => { left_down = false; MouseEventKind::Up(MouseButton::Left) }
                        (2, true) => MouseEventKind::Down(MouseButton::Middle),
                        (3, true) => MouseEventKind::Down(MouseButton::Right),
                        (4, true) => MouseEventKind::ScrollUp,
                        (5, true) => MouseEventKind::ScrollDown,
                        _ => continue,
                    };
                    send_input(Event::Mouse(MouseEvent { kind, column, row, modifiers }));
                }
                MOTION_NOTIFY => {
                    // SAFETY: `type_` is MotionNotify, so the XMotionEvent variant is the one XNextEvent filled.
                    let mev = unsafe { xev.motion };
                    let (column, row) = pixel_to_cell_coords(mev.x, mev.y, cw, ch, vp);
                    // Cell-granular on the wire: sub-cell motion is never sent.
                    if left_down || last_motion != Some((column, row)) {
                        last_motion = Some((column, row));
                        let kind = if left_down { MouseEventKind::Drag(MouseButton::Left) } else { MouseEventKind::Moved };
                        send_input(Event::Mouse(MouseEvent { kind, column, row, modifiers: modifiers_from_x11_state(mev.state) }));
                    }
                }
                CONFIGURE_NOTIFY => {
                    // SAFETY: `type_` is ConfigureNotify, so the XConfigureEvent variant is the one XNextEvent filled.
                    let cev = unsafe { xev.configure };
                    let (nw, nh) = (cev.width.max(0) as u32, cev.height.max(0) as u32);
                    if (nw, nh) != geo.win && !is_below_min(nw, nh, cw, ch) {
                        geo.win = (nw, nh);
                        let g = window_core::grid_for(nw, nh, cw, ch);
                        if g != geo.grid {
                            geo.grid = g;
                            geo.send_size(&tx);
                        }
                        dirty = true;
                    }
                }
                EXPOSE => dirty = true,
                CLIENT_MESSAGE => {
                    // SAFETY: `type_` is ClientMessage, so the XClientMessageEvent variant is the one XNextEvent filled.
                    let cme = unsafe { xev.client_message };
                    if cme.data_l[0] as c_ulong == wm_delete {
                        // The session closes the window (`ToWindow::Quit`) once the host agrees.
                        let _ = tx.send(FromWindow::CloseRequested);
                    }
                }
                _ => {}
            }
        }
        if let Some(step) = zoom
            && geo.zoom.apply(step)
        {
            geo.sync_font(&api, dpy, win, &mut canvas, &tx);
            dirty = true;
        }
        loop {
            match ends.rx.try_recv() {
                Ok(ToWindow::Frame(s)) => {
                    snap = Some(s);
                    dirty = true;
                }
                Ok(ToWindow::Surfaces { screen_cols, screen_rows, items }) => {
                    // Validated by the session; a decode failure here just keeps the cells.
                    let _ = surfaces.apply(screen_cols, screen_rows, &items);
                    dirty = true;
                }
                Ok(ToWindow::Layer(l)) => {
                    let _ = surfaces.apply_layer(l.screen_cols, l.screen_rows, &l.overlays, &l.scroll);
                    dirty = true;
                }
                Ok(ToWindow::Font(f)) => {
                    if window_core::apply_font_notice(&mut geo.prefs, &mut geo.base_pt, &mut geo.zoom, &f) {
                        geo.sync_font(&api, dpy, win, &mut canvas, &tx);
                        dirty = true;
                    }
                }
                Ok(ToWindow::Notice(n)) => {
                    notice = n;
                    dirty = true;
                }
                Ok(ToWindow::Title(t)) => {
                    if let Ok(t) = CString::new(t) {
                        // SAFETY: `dpy` is open, `win` lives on it, and `t` is a NUL-terminated CString alive for the call.
                        unsafe { (api.x_store_name)(dpy, win, t.as_ptr()) };
                    }
                }
                Ok(ToWindow::Bell) => {
                    if let Some(bell) = api.x_bell {
                        // SAFETY: `dpy` is the open display; XBell(display, percent) was resolved from the same libX11.
                        unsafe { bell(dpy, 0) };
                    }
                }
                Ok(ToWindow::Quit) | Err(std::sync::mpsc::TryRecvError::Disconnected) => break 'run,
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
            }
        }
        if dirty && let Some(s) = snap.as_deref() {
            let t = Instant::now();
            let (cw, ch) = geo.cell;
            grid_to_surface(s, cw, ch, geo.prefs.size_pt, defaults, &mut surface);
            surfaces.push_textures(cw, ch, &mut surface.images);
            surfaces.apply_scroll(&mut surface);
            if let Some(n) = notice.as_deref() {
                overlay_notice(&mut surface, n, defaults);
            }
            canvas.present_frame(&surface, defaults.bg, geo.win.0, geo.win.1);
            if dump.enabled() {
                let family = if geo.prefs.family.is_empty() { "-" } else { geo.prefs.family.as_str() };
                dump.record(s, &format!("--\nzoom={} cell={}x{} dpi={} pt={} surfaces={} family={family}\n", geo.zoom.pct, cw, ch, geo.dpi, geo.base_pt, surface.images.len()));
            }
            stats.frames += 1;
            stats.paint.push(t.elapsed());
            if let Some(at) = pending_input.take() {
                stats.input_to_paint.push(at.elapsed());
            }
            dirty = false;
        }
        // Block until X or the session has something; Xlib may already hold queued events
        // (XPending also flushes our output, so the server has every request before we sleep).
        // SAFETY: `dpy` is the open display, used only from this thread.
        if unsafe { (api.x_pending)(dpy) } > 0 {
            continue;
        }
        let ready = window_core::wait_readable(display_fd, ends.wake.as_raw_fd(), -1);
        stats.wakes += 1;
        if ready.wake && ends.wake.drain() {
            break 'run; // the session is gone
        }
    }
    drop(canvas);
    // SAFETY: `canvas` (which frees its pixmap/XftDraw via `dpy`) was dropped above; `win` is destroyed before `dpy` is closed, and neither is used afterwards.
    unsafe {
        (api.x_destroy_window)(dpy, win);
        (api.x_close_display)(dpy);
    }
    if std::env::var_os("BILTERM_GUI_SPIKE_STATS").is_some() {
        stats.print();
    }
    Ok(())
}
