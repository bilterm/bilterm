//! macOS window of the GUI thin client (`bilterm --thin-gui`, plan step 11f): an AppKit
//! `NSWindow` and the in-process GUI's CoreText canvas ([`MacosGuiCanvas`]), fed by the session
//! over channels ([`crate::thin::gui`]) instead of a local `WindowManager`. Decisions that need
//! no AppKit live in [`crate::thin::gui::mac_core`] (tested on every OS).
//!
//! - Event-driven: the loop blocks in `nextEventMatchingMask:untilDate:distantFuture`. A helper
//!   thread waits on the session's wake pipe and posts an application-defined `NSEvent`, so a
//!   new frame wakes the loop the same way a key does; nothing runs while nothing happens.
//! - Live resize: AppKit runs a resize drag in its own tracking loop, so the window's delegate
//!   ([`super::thin_live`]) drives the same [`Core::tick`] at every size step and for session
//!   wakes during the drag: the picture follows the drag and the host gets the new grid at most
//!   every 50 ms, plus the final one when the drag ends ([`mac_core::ResizeGate`]).
//! - AppKit needs the main thread: [`crate::thin::gui::run`] keeps it for this window and runs
//!   the session on the tokio workers.
//! - Fonts come from the client's own config and the zoom is client-local (`Cmd+=`/`Cmd+-`/
//!   `Cmd+0`, `Cmd`/`Ctrl`+wheel); the Retina backing scale is the DPI.

use std::cell::RefCell;
use std::ffi::c_int;
use std::rc::Rc;
use std::time::Instant;

use super::thin_live::{self, LiveEvent};
use super::*;
use crate::config::BiltermConfig;
use crate::input::keyenv::{HostOs, KeyEnv, Surface};
use crate::input::keyprofile::KeyProfile;
use crate::thin::gui::mac_core::{self, KeyRoute, MacGeometry, ResizeGate, ViewChange};
use crate::thin::gui::window_core::{self, TextDump, ZoomStep};
use crate::thin::gui::{FromWindow, ToWindow, WindowEnds};
use crate::thin::gui_paint::{GuiDefaults, GuiSurfaces};
use crate::vt::snapshot::GridSnapshot;

type FromTx = tokio::sync::mpsc::UnboundedSender<FromWindow>;

const NS_EVENT_TYPE_APPLICATION_DEFINED: u64 = 15;
/// `subtype` of the wake event (any value; only this window posts application events).
const WAKE_SUBTYPE: i16 = 0x11F;

unsafe extern "C" {
    fn pthread_main_np() -> c_int;
}

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {
    fn NSBeep();
}

#[allow(clippy::too_many_arguments)]
unsafe fn msg_send_other_event(
    cls: Id,
    s: Sel,
    ty: u64,
    loc: CGPoint,
    flags: u64,
    timestamp: f64,
    window_number: isize,
    context: Id,
    subtype: i16,
    data1: isize,
    data2: isize,
) -> Id {
    let f: unsafe extern "C" fn(Id, Sel, u64, CGPoint, u64, f64, isize, Id, i16, isize, isize) -> Id =
        // SAFETY: objc_msgSend must be called through a pointer typed with the target method's exact C ABI; this matches +[NSEvent otherEventWithType:location:modifierFlags:timestamp:windowNumber:context:subtype:data1:data2:] (object return, no stret).
        unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    // SAFETY: the caller guarantees `cls`/`s` name that NSEvent class method, so the typed call matches its signature.
    unsafe { f(cls, s, ty, loc, flags, timestamp, window_number, context, subtype, data1, data2) }
}

unsafe fn msg_send_void_id_bool(obj: Id, s: Sel, a: Id, b: bool) {
    // SAFETY: objc_msgSend is retyped to the `(id, SEL, id, BOOL) -> void` ABI of the selectors this is used with (`postEvent:atStart:`).
    let f: unsafe extern "C" fn(Id, Sel, Id, bool) = unsafe { std::mem::transmute(objc_msgSend as *const ()) };
    // SAFETY: the caller guarantees `obj` is a live object responding to `s` with that signature.
    unsafe { f(obj, s, a, b) }
}

/// A raw AppKit object handed to the wake thread (`NSApp` is a process-wide singleton and
/// `postEvent:atStart:` may be called from any thread; so may `performSelectorOnMainThread:`).
struct SendId(Id);
// SAFETY: only used for `postEvent:atStart:` on the shared `NSApplication` and
// `performSelectorOnMainThread:...` on the window delegate, both thread-safe.
unsafe impl Send for SendId {}

/// Posts one application-defined event so a blocked `nextEventMatchingMask:` returns, and
/// queues a delegate wake for a resize drag (which does not take posted events).
fn post_wake(ns_app: Id, delegate: Id) {
    // `ns_app` is the process-wide NSApplication (never deallocated); `postEvent:atStart:` and
    // `performSelectorOnMainThread:` are documented as callable from any thread, and `delegate` is
    // kept alive by the wake thread's own retain (see `spawn_waker`) even after `uninstall`.
    // SAFETY: every receiver is live, every selector matches its typed msg_send, and the pool is drained once.
    unsafe {
        let pool = msg_send_id_0(msg_send_id_0(class(c"NSAutoreleasePool"), sel(c"alloc")), sel(c"init"));
        let ev = msg_send_other_event(
            class(c"NSEvent"),
            sel(c"otherEventWithType:location:modifierFlags:timestamp:windowNumber:context:subtype:data1:data2:"),
            NS_EVENT_TYPE_APPLICATION_DEFINED,
            CGPoint::default(),
            0,
            0.0,
            0,
            null_mut(),
            WAKE_SUBTYPE,
            0,
            0,
        );
        if !ev.is_null() {
            msg_send_void_id_bool(ns_app, sel(c"postEvent:atStart:"), ev, false);
        }
        thin_live::schedule_wake(delegate);
        msg_send_void_0(pool, sel(c"drain"));
    }
}

/// Turns wake-pipe bytes into posted events; ends (after a last wake) when the session is gone.
///
/// The thread holds its own retain on `delegate`: it outlives the window loop (the session, and
/// so the wake pipe, is dropped only after `run_thin_cocoa` returns and `uninstall` has released
/// the loop's reference), and a late wake must never message a freed delegate.
fn spawn_waker(wake: window_core::WakeRx, ns_app: Id, delegate: Id) -> std::io::Result<()> {
    use std::os::fd::AsRawFd;
    if !delegate.is_null() {
        // SAFETY: main thread; `delegate` is the live +1 object from `thin_live::install`; `retain` takes no args.
        unsafe { msg_send_id_0(delegate, sel(c"retain")) };
    }
    let release = |d: Id| {
        if !d.is_null() {
            // SAFETY: balances the `retain` above exactly once; NSObject reference counting is thread-safe.
            unsafe { msg_send_void_0(d, sel(c"release")) };
        }
    };
    let delegate_for_error = delegate;
    let (app, delegate) = (SendId(ns_app), SendId(delegate));
    let spawned = std::thread::Builder::new().name("thin-gui-wake".into()).spawn(move || {
        let (app, delegate) = (app, delegate);
        loop {
            let fd = wake.as_raw_fd();
            let ready = window_core::wait_readable(fd, fd, -1);
            if !(ready.display || ready.wake) {
                continue;
            }
            let gone = wake.drain();
            post_wake(app.0, delegate.0);
            if gone {
                break;
            }
        }
        release(delegate.0);
    });
    match spawned {
        Ok(_) => Ok(()),
        Err(e) => {
            release(delegate_for_error);
            Err(e)
        }
    }
}

/// The window's AppKit objects and its CoreText canvas.
struct Win {
    ns_app: Id,
    window: Id,
    view: Id,
    canvas: MacosGuiCanvas,
}

impl Win {
    fn view_metrics(&self) -> (f64, f64, f64) {
        // SAFETY: main thread only (Core is main-thread); `self.view` is the window's live content view and `-[NSView bounds]` takes no args and returns NSRect (stret handled by msg_send_rect_0).
        let b = unsafe { msg_send_rect_0(self.view, sel(c"bounds")) };
        // SAFETY: `self.window` is a live NSWindow (never released while Win exists); `backingScaleFactor` takes no args and returns CGFloat.
        let scale = unsafe { msg_send_f64_0(self.window, sel(c"backingScaleFactor")) };
        (b.size.width, b.size.height, scale)
    }

    /// Whether a resize drag is in progress.
    fn in_live_resize(&self) -> bool {
        // SAFETY: main thread; `self.window` is a live NSWindow and `inLiveResize` takes no args and returns BOOL.
        unsafe { msg_send_bool_0(self.window, sel(c"inLiveResize")) & 1 != 0 }
    }

    fn is_open(&self) -> bool {
        // SAFETY: main thread; `self.window` is a live NSWindow (setReleasedWhenClosed:NO keeps it alive after close) and `self.ns_app` the NSApplication singleton; all three selectors take no args and return BOOL.
        let (visible, miniaturized, hidden) = unsafe {
            (
                msg_send_bool_0(self.window, sel(c"isVisible")) & 1 != 0,
                msg_send_bool_0(self.window, sel(c"isMiniaturized")) & 1 != 0,
                msg_send_bool_0(self.ns_app, sel(c"isHidden")) & 1 != 0,
            )
        };
        !crate::ui::gui_macos_keys::window_closed(visible, miniaturized, hidden)
    }

    fn set_title(&self, title: &str) {
        let cf = create_cfstring(title);
        if !cf.is_null() {
            // SAFETY: main thread; `cf` is a non-null +1 CFString (toll-free bridged to NSString) that `setTitle:` copies, so releasing our reference afterwards balances create_cfstring.
            unsafe {
                msg_send_void_id(self.window, sel(c"setTitle:"), cf as Id);
                crate::ui::gui_font::macos_ct::CFRelease(cf);
            }
        }
    }

    /// Re-measures the font at the geometry's zoom and scale; returns the events to send.
    fn sync_font(&mut self, geo: &mut MacGeometry) -> Vec<FromWindow> {
        Self::sync_cell(&mut self.canvas, geo)
    }

    fn sync_cell(canvas: &mut MacosGuiCanvas, geo: &mut MacGeometry) -> Vec<FromWindow> {
        let (cw, ch, _) = canvas.sync_font(geo.font_prefs(), geo.scale);
        geo.set_cell(cw, ch)
    }

    fn present(&mut self, geo: &MacGeometry, surface: &GuiFrameSurface, bg: [u8; 4]) {
        let (w, h) = geo.win_px();
        let img = self.canvas.render_frame_cgimage(w, h, surface, bg);
        if img.is_null() {
            return;
        }
        // SAFETY: main thread; `self.view` is layer-backed (setWantsLayer:YES) and its layer is null-checked; `img` is a non-null +1 CGImage that setContents: retains, so the final CGImageRelease balances our reference exactly once.
        unsafe {
            let layer = msg_send_id_0(self.view, sel(c"layer"));
            if !layer.is_null() {
                let tx = class(c"CATransaction");
                msg_send_void_0(tx, sel(c"begin"));
                msg_send_void_bool(tx, sel(c"setDisableActions:"), true);
                msg_send_void_f64(layer, sel(c"setContentsScale:"), geo.scale);
                msg_send_void_id(layer, sel(c"setContents:"), img.cast());
                msg_send_void_0(tx, sel(c"commit"));
            }
            CGImageRelease(img);
        }
    }
}

fn open_window(prefs: &crate::ui::gui_font::GuiFontPrefs) -> Result<Win> {
    let gui = |m: &str| crate::error::BiltermError::GuiUnavailable(m.into());
    // SAFETY: pthread_main_np has no preconditions; it only reports whether this is the main thread.
    if unsafe { pthread_main_np() } == 0 {
        return Err(gui("the macOS window must run on the main thread"));
    }
    // SAFETY: on the main thread (checked above); `+[NSApplication sharedApplication]` takes no args and returns the singleton.
    let ns_app = unsafe { msg_send_id_0(class(c"NSApplication"), sel(c"sharedApplication")) };
    if ns_app.is_null() {
        return Err(gui("NSApplication is unavailable"));
    }
    // SAFETY: main thread; `ns_app` is the non-null NSApplication singleton and `setActivationPolicy:` takes NSInteger and returns BOOL.
    unsafe {
        let _ = msg_send_bool_isize(ns_app, sel(c"setActivationPolicy:"), NS_APPLICATION_ACTIVATION_POLICY_REGULAR);
    }
    let (w, h) = crate::ui::gui_font::window_limits::DEFAULT_WINDOW_PX;
    let rect = CGRect { origin: CGPoint { x: 100.0, y: 100.0 }, size: CGSize { width: f64::from(w), height: f64::from(h) } };
    let style = NS_WINDOW_STYLE_MASK_TITLED | NS_WINDOW_STYLE_MASK_CLOSABLE | NS_WINDOW_STYLE_MASK_MINIATURIZABLE | NS_WINDOW_STYLE_MASK_RESIZABLE;
    // SAFETY: main thread; `initWithContentRect:styleMask:backing:defer:` is sent to a fresh `+alloc` (nil-safe) with the argument types msg_send_init_window declares.
    let window = unsafe {
        let alloc = msg_send_id_0(class(c"NSWindow"), sel(c"alloc"));
        msg_send_init_window(alloc, sel(c"initWithContentRect:styleMask:backing:defer:"), rect, style, NS_BACKING_STORE_BUFFERED, false)
    };
    if window.is_null() {
        return Err(gui("NSWindow could not be created"));
    }
    // SAFETY: main thread; `window` is the non-null NSWindow just created and `ns_app` the singleton; each selector is sent with its declared argument/return types (messages to a nil contentView are no-ops).
    let view = unsafe {
        msg_send_void_bool(window, sel(c"setReleasedWhenClosed:"), false);
        msg_send_void_0(window, sel(c"center"));
        let view = msg_send_id_0(window, sel(c"contentView"));
        msg_send_void_bool(view, sel(c"setWantsLayer:"), true);
        crate::ui::gui_font::apply_macos_dock_icon(ns_app);
        msg_send_void_0(ns_app, sel(c"finishLaunching"));
        msg_send_void_id(window, sel(c"makeKeyAndOrderFront:"), null_mut());
        msg_send_void_bool(ns_app, sel(c"activateIgnoringOtherApps:"), true);
        view
    };
    // SAFETY: main thread; `window` is a live NSWindow and `backingScaleFactor` takes no args and returns CGFloat.
    let scale = mac_core::clamp_scale(unsafe { msg_send_f64_0(window, sel(c"backingScaleFactor")) });
    let canvas = MacosGuiCanvas::new(prefs, scale);
    let win = Win { ns_app, window, view, canvas };
    win.set_title("bilterm");
    Ok(win)
}

/// The window's view of the session: what it last sent.
#[derive(Default)]
struct Painted {
    snap: Option<Box<GridSnapshot>>,
    notice: Option<String>,
    surfaces: GuiSurfaces,
    /// The latest host font notice (11d), applied by the run loop (it owns the geometry).
    font: Option<crate::attach::gui_layer::FontNotice>,
    dirty: bool,
}

impl Painted {
    /// Applies every queued session message; `true` when the session asked to quit or is gone.
    fn drain(&mut self, rx: &std::sync::mpsc::Receiver<ToWindow>, win: &Win) -> bool {
        use std::sync::mpsc::TryRecvError;
        loop {
            match rx.try_recv() {
                Ok(ToWindow::Frame(s)) => {
                    self.snap = Some(s);
                    self.dirty = true;
                }
                Ok(ToWindow::Surfaces { screen_cols, screen_rows, items }) => {
                    // Validated by the session; a decode failure here just keeps the cells.
                    let _ = self.surfaces.apply(screen_cols, screen_rows, &items);
                    self.dirty = true;
                }
                Ok(ToWindow::Layer(l)) => {
                    // Validated by the session; a mismatch here just keeps the previous layer.
                    let _ = self.surfaces.apply_layer(l.screen_cols, l.screen_rows, &l.overlays, &l.scroll);
                    self.dirty = true;
                }
                Ok(ToWindow::Font(f)) => self.font = Some(f),
                Ok(ToWindow::Notice(n)) => {
                    self.notice = n;
                    self.dirty = true;
                }
                Ok(ToWindow::Title(t)) => win.set_title(&t),
                // SAFETY: NSBeep takes no arguments; drain runs on the main thread inside Core::tick.
                Ok(ToWindow::Bell) => unsafe { NSBeep() },
                Ok(ToWindow::Quit) | Err(TryRecvError::Disconnected) => return true,
                Err(TryRecvError::Empty) => return false,
            }
        }
    }
}

/// Per-event input state: the drag cell (cell-granular on the wire) and a pending zoom.
#[derive(Default)]
struct InputState {
    last_drag: Option<(u16, u16)>,
    zoom: Option<ZoomStep>,
    close: bool,
}

fn send_all(tx: &FromTx, events: Vec<FromWindow>) {
    for e in events {
        let _ = tx.send(e);
    }
}

/// Everything a repaint needs, shared by the window's loop and its delegate (a resize drag runs
/// inside AppKit's tracking loop, where only the delegate is called). Main thread only.
struct Core {
    win: Win,
    geo: MacGeometry,
    painted: Painted,
    surface: GuiFrameSurface,
    dump: TextDump,
    defaults: GuiDefaults,
    gate: ResizeGate,
    tx: FromTx,
    rx: std::sync::mpsc::Receiver<ToWindow>,
    /// The session asked to quit or is gone.
    quit: bool,
}

impl Core {
    /// One pass: applies the session's messages, re-measures the view (sending the new grid,
    /// throttled while `live`, i.e. during a resize drag), applies a zoom step, then repaints
    /// when anything changed.
    fn tick(&mut self, zoom: Option<ZoomStep>, live: bool) {
        if self.painted.drain(&self.rx, &self.win) {
            self.quit = true;
        }
        let (w_pt, h_pt, scale) = self.win.view_metrics();
        let sized = match self.geo.set_view(w_pt, h_pt, scale) {
            ViewChange::None => Vec::new(),
            ViewChange::Resized(ev) => {
                self.painted.dirty = true;
                ev
            }
            ViewChange::Rescaled => {
                let ev = self.win.sync_font(&mut self.geo);
                send_all(&self.tx, ev);
                self.painted.dirty = true;
                Vec::new()
            }
        };
        send_all(&self.tx, mac_core::gate_resize(&self.geo, &mut self.gate, sized, Instant::now(), live));
        if let Some(f) = self.painted.font.take()
            && self.geo.apply_font_notice(&f)
        {
            let ev = self.win.sync_font(&mut self.geo);
            send_all(&self.tx, ev);
            self.painted.dirty = true;
        }
        if let Some(step) = zoom
            && self.geo.apply_zoom(step)
        {
            let ev = self.win.sync_font(&mut self.geo);
            send_all(&self.tx, ev);
            self.painted.dirty = true;
        }
        self.paint();
    }

    fn paint(&mut self) {
        if !self.painted.dirty {
            return;
        }
        let Some(s) = self.painted.snap.as_deref() else { return };
        let geo = &self.geo;
        mac_core::compose_frame(s, geo, self.defaults, &self.painted.surfaces, self.painted.notice.as_deref(), &mut self.surface);
        self.win.present(geo, &self.surface, self.defaults.bg);
        if self.dump.enabled() {
            self.dump.record(s, &format!("--\nzoom={} cell={}x{} dpi={}\n", geo.zoom.pct, geo.cell.0, geo.cell.1, geo.dpi()));
        }
        self.painted.dirty = false;
    }
}

/// The delegate's hook: a size step or a mid-drag wake runs one pass (throttled while the drag
/// lasts); the end of the drag runs one unthrottled pass, which sends the final grid.
fn live_hook(core: Rc<RefCell<Core>>) -> Box<dyn FnMut(LiveEvent)> {
    Box::new(move |ev| {
        // Busy means the window's own loop is mid-pass; it re-measures when it is done.
        let Ok(mut c) = core.try_borrow_mut() else { return };
        let live = ev != LiveEvent::EndedLiveResize && c.win.in_live_resize();
        c.tick(None, live);
    })
}

/// Translates one NSEvent; forwards everything except keys to AppKit (window chrome, resize).
/// `core` must not be borrowed: `sendEvent:` may run a resize drag that calls the delegate.
fn handle_event(ev: Id, ns_app: Id, core: &RefCell<Core>, keymap: &crate::input::keyprofile::EffectiveKeymap, compose: bool, tx: &FromTx, st: &mut InputState) {
    // SAFETY: main thread; `ev` is a non-null NSEvent from nextEventMatchingMask:, alive in the loop's autorelease pool; `type` returns NSEventType (NSUInteger).
    let ty = unsafe { msg_send_u64_0(ev, sel(c"type")) };
    // SAFETY: same live `ev`; `modifierFlags` takes no args and returns NSUInteger.
    let flags = unsafe { msg_send_u64_0(ev, sel(c"modifierFlags")) };
    let send = |e: Event| {
        let _ = tx.send(FromWindow::Input(e));
    };
    let cell_at = |ev: Id| {
        // SAFETY: only called with the live `ev` of this call (a mouse/scroll event); `locationInWindow` takes no args and returns NSPoint (returned in registers).
        let loc = unsafe { msg_send_point_0(ev, sel(c"locationInWindow")) };
        core.borrow().geo.point_to_cell(loc.x, loc.y)
    };
    match ty {
        NS_EVENT_TYPE_KEY_DOWN => {
            // SAFETY: `ev` is a live key-down NSEvent, for which `keyCode` is valid and returns unsigned short.
            let code = unsafe { msg_send_u16_0(ev, sel(c"keyCode")) };
            // SAFETY: `characters` is valid on a key event and returns an autoreleased NSString (bridged CFString) or nil, which cfstring_to_string null-checks.
            let chars = cfstring_to_string(unsafe { msg_send_id_0(ev, sel(c"characters")) }.cast());
            // SAFETY: as above for `charactersIgnoringModifiers` on the same live key event.
            let ign = cfstring_to_string(unsafe { msg_send_id_0(ev, sel(c"charactersIgnoringModifiers")) }.cast());
            let is_bound = |k: KeyEvent| keymap.option_chord_wanted(k);
            let policy = OptionPolicy { compose_unbound: compose, is_bound: &is_bound };
            match translate_macos_key_event(code, flags, &chars, &ign, &policy).map(mac_core::route_key) {
                Some(KeyRoute::Send(e)) => send(e),
                Some(KeyRoute::Zoom(step)) => st.zoom = Some(step),
                Some(KeyRoute::Paste) => send(mac_core::paste_event(read_macos_pasteboard())),
                Some(KeyRoute::Close) => st.close = true,
                None => {}
            }
        }
        NS_EVENT_TYPE_KEY_UP | NS_EVENT_TYPE_APPLICATION_DEFINED => {}
        NS_EVENT_TYPE_SCROLL_WHEEL => {
            // SAFETY: main thread; `ns_app` is the NSApplication singleton and `ev` a live NSEvent; `core` is not borrowed here, so delegate callbacks during sendEvent: can borrow it.
            unsafe { msg_send_void_id(ns_app, sel(c"sendEvent:"), ev) };
            // SAFETY: `ev` is a live scroll-wheel event, for which `scrollingDeltaY` is valid and returns CGFloat.
            let dy = unsafe { msg_send_f64_0(ev, sel(c"scrollingDeltaY")) };
            if let Some(step) = mac_core::wheel_zoom(flags, dy) {
                st.zoom = Some(step);
            } else if let Some(kind) = mac_core::wheel_kind(dy)
                && let Some((column, row)) = cell_at(ev)
            {
                send(Event::Mouse(MouseEvent { kind, column, row, modifiers: KeyModifiers::empty() }));
            }
        }
        _ => {
            // SAFETY: main thread; `ns_app` is the NSApplication singleton and `ev` a live NSEvent; `core` is not borrowed, so a resize drag run inside sendEvent: may call the delegate safely.
            unsafe { msg_send_void_id(ns_app, sel(c"sendEvent:"), ev) };
            let Some(kind) = mac_core::mouse_kind(ty) else { return };
            let Some((column, row)) = cell_at(ev) else { return };
            if kind == MouseEventKind::Drag(MouseButton::Left) {
                if st.last_drag == Some((column, row)) {
                    return;
                }
                st.last_drag = Some((column, row));
            } else {
                st.last_drag = None;
            }
            send(Event::Mouse(MouseEvent { kind, column, row, modifiers: mac_core::mouse_mods(flags) }));
        }
    }
}

/// Runs the thin client's macOS window until the user closes it or the session ends. Must be
/// called on the main thread.
pub fn run_thin_cocoa(ends: WindowEnds, cfg: BiltermConfig) -> Result<()> {
    let prefs = crate::ui::gui_font::GuiFontPrefs::from_config(&cfg);
    let mut win = open_window(&prefs)?;
    let (w_pt, h_pt, scale) = win.view_metrics();
    let mut geo = MacGeometry::new(prefs, cfg.font_scale_pct, scale, (w_pt, h_pt));
    let tx = ends.tx.clone();
    let (cw, ch, _) = win.canvas.sync_font(geo.font_prefs(), geo.scale);
    send_all(&tx, geo.start(cw, ch));
    let (ns_app, window) = (win.ns_app, win.window);
    let surface = GuiFrameSurface::new(geo.cell.0, geo.cell.1);
    let core = Rc::new(RefCell::new(Core {
        win,
        geo,
        painted: Painted { dirty: true, ..Painted::default() },
        surface,
        dump: TextDump::from_env(),
        defaults: GuiDefaults::from_config(&cfg),
        gate: ResizeGate::default(),
        tx: tx.clone(),
        rx: ends.rx,
        quit: false,
    }));
    let delegate = thin_live::install(window, live_hook(Rc::clone(&core)));
    super::quit_hooks::install(ns_app, None);
    if let Err(e) = spawn_waker(ends.wake, ns_app, delegate) {
        thin_live::uninstall(window, delegate);
        return Err(crate::error::BiltermError::GuiUnavailable(format!("wake thread: {e}")));
    }

    let keymap = KeyProfile::resolve(&cfg.keys, &KeyEnv::new(HostOs::MacOs, Surface::Gui).with_kitty(true));
    let compose = keymap.profile() != crate::config::keys::KeyProfileName::Legacy;
    let mut input = InputState::default();
    let cls_pool = class(c"NSAutoreleasePool");
    let cls_date = class(c"NSDate");
    let sel_next = sel(c"nextEventMatchingMask:untilDate:inMode:dequeue:");
    'run: loop {
        // SAFETY: main thread; NSAutoreleasePool alloc/init yields a pool that every exit path of this iteration drains exactly once.
        let pool = unsafe { msg_send_id_0(msg_send_id_0(cls_pool, sel(c"alloc")), sel(c"init")) };
        let quit = {
            let mut c = core.borrow_mut();
            // `Cmd+Q`, the close button or a Dock quit: the session asks before the window goes.
            if std::mem::take(&mut input.close) | super::quit_hooks::take_close_request() {
                let _ = tx.send(FromWindow::CloseRequested);
            }
            if !c.win.is_open() {
                let _ = tx.send(FromWindow::Closed);
                // SAFETY: drains this iteration's pool once, on the thread that created it, right before leaving the loop.
                unsafe { msg_send_void_0(pool, sel(c"drain")) };
                break 'run;
            }
            let live = c.win.in_live_resize();
            c.tick(input.zoom.take(), live);
            c.quit
        };
        if quit {
            // SAFETY: drains this iteration's pool once (the close path above already broke out), on the creating thread.
            unsafe { msg_send_void_0(pool, sel(c"drain")) };
            break 'run;
        }
        // Block until AppKit or the session (through the wake thread) has something, then take
        // everything already queued.
        // SAFETY: `+[NSDate distantFuture]` takes no args and returns an autoreleased NSDate kept alive by this iteration's pool.
        let mut until = unsafe { msg_send_id_0(cls_date, sel(c"distantFuture")) };
        loop {
            // SAFETY: main thread; `ns_app` is the singleton, `until` a live NSDate, NSDefaultRunLoopMode a valid NSString constant; the argument types match nextEventMatchingMask:untilDate:inMode:dequeue:.
            let ev = unsafe { msg_send_next_event(ns_app, sel_next, NS_EVENT_MASK_ANY, until, NSDefaultRunLoopMode, true) };
            if ev.is_null() {
                break;
            }
            handle_event(ev, ns_app, &core, &keymap, compose, &tx, &mut input);
            // SAFETY: `+[NSDate distantPast]` takes no args and returns an autoreleased NSDate kept alive by this iteration's pool.
            until = unsafe { msg_send_id_0(cls_date, sel(c"distantPast")) };
        }
        // SAFETY: drains this iteration's pool exactly once (no early exit reached this point), on the creating thread.
        unsafe { msg_send_void_0(pool, sel(c"drain")) };
    }
    thin_live::uninstall(window, delegate);
    // SAFETY: main thread; `window` is still a live NSWindow (setReleasedWhenClosed:NO, never released) and `close` takes no args.
    unsafe { msg_send_void_0(window, sel(c"close")) };
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The thin window's paint path without a window: composed grid -> CoreText canvas pixels,
    /// at 1x and Retina 2x, and a zoom step grows the cell.
    #[test]
    fn composed_grid_paints_glyph_pixels_through_the_coretext_canvas() {
        let cfg = BiltermConfig::default();
        let defaults = GuiDefaults { fg: [255, 255, 255, 255], bg: [0, 0, 0, 255] };
        let mut snap = GridSnapshot::empty(2, 10);
        snap.grid_rows[0].cells[0].grapheme = "M".into();
        for scale in [1.0, 2.0] {
            let prefs = crate::ui::gui_font::GuiFontPrefs::from_config(&cfg);
            let mut geo = MacGeometry::new(prefs, 100, scale, (400.0, 200.0));
            let mut canvas = MacosGuiCanvas::new(geo.font_prefs(), geo.scale);
            let (cw, ch, _) = canvas.sync_font(geo.font_prefs(), geo.scale);
            geo.start(cw, ch);
            let mut surface = GuiFrameSurface::new(cw, ch);
            mac_core::compose_frame(&snap, &geo, defaults, &GuiSurfaces::default(), None, &mut surface);
            let (w, h) = geo.win_px();
            let img = canvas.render_frame_cgimage(w, h, &surface, defaults.bg);
            assert!(!img.is_null());
            // SAFETY: `img` is a non-null +1 CGImage from render_frame_cgimage, released exactly once here.
            unsafe { CGImageRelease(img) };
            let lit = |x0: u32, x1: u32, y0: u32, y1: u32| (y0..y1).any(|y| (x0..x1).any(|x| canvas.pixels[(y * w + x) as usize] & 0x00FF_FFFF > 0x0040_4040));
            let (cw, ch) = (u32::from(cw), u32::from(ch));
            assert!(lit(0, cw, 0, ch), "glyph pixels in cell 0,0 at {scale}x");
            assert!(!lit(cw * 3, cw * 9, ch, ch * 2), "blank cells stay background at {scale}x");
            let before = geo.cell;
            assert!(geo.apply_zoom(ZoomStep::In) && geo.apply_zoom(ZoomStep::In));
            let ev = Win::sync_cell(&mut canvas, &mut geo);
            assert!(geo.cell.1 > before.1, "zoom grows the cell at {scale}x");
            assert!(matches!(ev.first(), Some(FromWindow::CellPx(..))));
        }
    }
}
