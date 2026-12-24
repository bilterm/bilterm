//! Front-end-agnostic core of a thin-client session (thin-client plan PR 11b), shared by the
//! terminal client (`super::session`) and the GUI client (`super::gui::session`): per-link state
//! (input queue and pacing, notices, the URL gesture window, image-paste probe and upload, ping),
//! what to do with each host message, `Bye` handling, and reconnect with backoff. The front end
//! supplies a [`HostSink`] for side effects (bell, title, clipboard, pixels, URL opening) and a
//! [`ReconnectUi`] for the "host restarting" screen; nothing here touches a terminal or a window.

use std::time::{Duration, Instant};

use crossterm::event::Event;

use super::connect::{Connector, ThinLink};
use super::imgup::{self, Capture, Uploader};
use super::screen::Applied;
use super::translate::{translate, Dropped, EventQueue};
use crate::attach::client::link::{ComposeOpts, LinkError};
use crate::attach::client::{EXIT_DETACHED, EXIT_IO, EXIT_KICKED, EXIT_REFUSED};
use crate::attach::compose::ClientEvent;
use crate::attach::msg::{ByeReason, ClientMsg, ErrorCode, HostMsg};
use crate::attach::gui_layer::{CellRect, FontNotice, ScrollHint};
use crate::attach::sideband::SurfaceItem;
use crate::clipboard_image::ImageLimits;

pub const TICK: Duration = Duration::from_millis(25);
/// A host `OpenUrl` is honoured only this soon after a local click or key press (`URL-01`).
pub const OPEN_URL_GESTURE_WINDOW: Duration = Duration::from_secs(10);
pub const PING_EVERY: Duration = Duration::from_secs(10);
pub const NOTICE_TTL: Duration = Duration::from_secs(4);
/// Skew and host-restart notices carry options the user must be able to read.
pub const LONG_NOTICE_TTL: Duration = Duration::from_secs(25);
/// Shown after the host came back as a different process following a crash.
pub const HOST_RESTARTED_NOTICE: &str = "host restarted - shells are fresh, scrollback restored";
/// How long to keep looking for a host that went away on its own (crash, supervisor restart).
pub const RECONNECT_WINDOW: Duration = Duration::from_secs(60);
/// How long after a deliberate `Bye{host_shutdown}` to wait for a successor (live restart).
pub const SHUTDOWN_GRACE: Duration = Duration::from_secs(5);
/// How long to wait for the new host after a live upgrade this client asked for.
pub const UPGRADE_WINDOW: Duration = Duration::from_secs(60);
const RECONNECT_BASE: Duration = Duration::from_millis(100);
const RECONNECT_MAX: Duration = Duration::from_secs(1);
/// How long a broken link may take to hand over what the host already sent (its `Bye`).
const BYE_DRAIN: Duration = Duration::from_millis(500);

/// How the session ended: process exit code plus an optional line for stderr.
#[derive(Debug, PartialEq, Eq)]
pub struct Outcome {
    pub code: i32,
    pub message: String,
}

pub fn out(code: i32, message: impl Into<String>) -> Outcome {
    Outcome { code, message: message.into() }
}

/// How one link ended.
pub enum Drive {
    Exit(Outcome),
    /// The link broke (`deliberate`: the host said `Bye{host_shutdown}` first).
    Lost { why: String, deliberate: bool },
}

pub fn join_notices(a: Option<String>, b: Option<String>) -> Option<String> {
    match (a, b) {
        (Some(a), Some(b)) => Some(format!("{a} | {b}")),
        (a, b) => a.or(b),
    }
}

/// The skew notice for a host of version `host_version`, relative to this build.
pub fn skew_notice(host_version: &str) -> Option<String> {
    super::skew::skew_notice(crate::version_info::VERSION, host_version)
}

/// The notice to show on reconnect: a different host process after the link broke without a
/// deliberate shutdown means the host crashed and the supervisor restarted it (a live hand-off
/// says `Bye{host_shutdown}` first and keeps the shells).
pub fn restart_notice(deliberate: bool, old_pid: u32, new_pid: u32) -> Option<String> {
    (!deliberate && old_pid != new_pid).then(|| HOST_RESTARTED_NOTICE.to_string())
}

/// A host `Bye` as either the end of the session or a reason to look for the host again.
pub fn bye(reason: ByeReason) -> Result<Outcome, (String, bool)> {
    match reason {
        ByeReason::ClientQuit => Ok(out(EXIT_DETACHED, "")),
        ByeReason::Kicked => Ok(out(EXIT_KICKED, "kicked by the host")),
        ByeReason::HostShutdown => Err(("host shut down".into(), true)),
        ByeReason::LaggedResyncFailed => Err(("fell too far behind the host".into(), false)),
        ByeReason::IdleTimeout => Err(("idle timeout".into(), false)),
        ByeReason::Unknown => Err(("disconnected by the host".into(), false)),
    }
}

/// The link broke with `why`. A host that ends (`:quit --end`) writes `Bye{host_shutdown}` and
/// closes; if we were sending at that moment (an `Ack`, a key) the write fails with `EPIPE`
/// before the `Bye` was read, so read what the host already sent before deciding the loss was
/// unannounced. Bounded: a host that is alive but stuck cannot hold the client here.
pub async fn lost(link: &mut ThinLink, why: String) -> Drive {
    let said_bye = async {
        loop {
            match link.recv().await {
                Ok(HostMsg::Bye { reason }) => return Some(reason),
                Ok(_) => {}
                Err(_) => return None,
            }
        }
    };
    match tokio::time::timeout(BYE_DRAIN, said_bye).await {
        Ok(Some(reason)) => match bye(reason) {
            Ok(o) => Drive::Exit(o),
            Err((why, deliberate)) => Drive::Lost { why, deliberate },
        },
        _ => Drive::Lost { why, deliberate: false },
    }
}

/// Sends every queued event the pacer allows.
pub async fn flush(link: &mut ThinLink, queue: &mut EventQueue) -> Result<(), LinkError> {
    let now = Instant::now();
    while let Some(ev) = queue.next(now) {
        link.send(&ClientMsg::Event { ev }).await?;
        queue.on_sent();
    }
    Ok(())
}

pub fn jitter(base: Duration, salt: u32) -> Duration {
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
    let frac = f64::from(n.wrapping_mul(2_654_435_761).wrapping_add(salt) % 1000) / 1000.0; // 0..1
    base.mul_f64(0.75 + 0.5 * frac)
}

/// A button press/release or a key press: the only events that may lead the host to open a URL.
pub fn is_user_gesture(ev: &Event) -> bool {
    use crossterm::event::{KeyEventKind, MouseEventKind};
    match ev {
        Event::Mouse(m) => matches!(m.kind, MouseEventKind::Down(_) | MouseEventKind::Up(_)),
        Event::Key(k) => k.kind == KeyEventKind::Press,
        _ => false,
    }
}

/// Side effects of host messages, provided by the front end.
pub trait HostSink {
    fn bell(&mut self);
    /// `title` is already stripped of control characters.
    fn title(&mut self, title: &str);
    /// Host `OSC 52` write: `data_b64` for clipboard `kind`, not yet validated.
    fn clipboard(&mut self, kind: &str, data_b64: &str);
    /// A `Surfaces` frame; `Err` when it was malformed (refused whole).
    fn surfaces(&mut self, screen_cols: u16, screen_rows: u16, items: &[SurfaceItem]) -> Result<(), String>;
    /// A `GuiLayer` (overlay rects, smooth-scroll hints; 11d); `Err` when it was malformed
    /// (refused whole). Front ends without a pixel layer ignore it.
    fn gui_layer(&mut self, _screen_cols: u16, _screen_rows: u16, _overlays: &[CellRect], _scroll: &[ScrollHint]) -> Result<(), String> {
        Ok(())
    }
    /// A validated `FontNotice` (11d): apply the host's new font locally. Front ends that do not
    /// own a font (a terminal) ignore it.
    fn font(&mut self, _font: &FontNotice) {}
    /// Opens a validated-by-the-caller URL here; the message is shown as a notice.
    fn open_url(&mut self, url: &str, browser: Option<&str>) -> Result<String, String> {
        crate::url_open::open_url(url, browser).map_err(|e| e.to_string())
    }
}

/// What the loop must do after a host message.
#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    Continue,
    /// The grid changed: repaint and `Ack{pane: SCREEN_PANE, seq}`.
    Frame(u64),
    Exit(Outcome),
    Lost { why: String, deliberate: bool },
}

/// A `Ctrl+V` whose clipboard is being probed off-thread: its key events are held back (and the
/// events typed meanwhile, in order) until we know whether it was an image.
pub struct Probe {
    rx: tokio::sync::oneshot::Receiver<Capture>,
    key: Vec<ClientEvent>,
    held: Vec<ClientEvent>,
}

/// State of one link: input queue, notice line, gesture window, image paste, ping.
pub struct LinkState {
    pub queue: EventQueue,
    /// The notice line (text, shown at, time to live).
    pub notice: Option<(String, Instant, Duration)>,
    /// Something visible changed (frame or notice): repaint.
    pub dirty: bool,
    pub last_gesture: Option<Instant>,
    /// This client is on the host's machine (it offered `open_path_local`).
    pub local_files: bool,
    can_upload: bool,
    probe: Option<Probe>,
    upload: Option<Uploader>,
    bad_pixels_noted: bool,
    last_ping: Instant,
    ping_n: u64,
}

impl LinkState {
    /// A fresh link (a reconnect starts from a fresh keyboard: nothing typed during the outage is
    /// replayed). `first_notice` is shown with the long time to live.
    pub fn new(can_upload: bool, first_notice: Option<String>) -> Self {
        Self {
            queue: EventQueue::new(),
            notice: first_notice.map(|m| (m, Instant::now(), LONG_NOTICE_TTL)),
            dirty: true,
            last_gesture: None,
            local_files: false,
            can_upload,
            probe: None,
            upload: None,
            bad_pixels_noted: false,
            last_ping: Instant::now(),
            ping_n: 0,
        }
    }

    pub fn say(&mut self, text: impl Into<String>) {
        self.notice = Some((text.into(), Instant::now(), NOTICE_TTL));
        self.dirty = true;
    }

    pub fn say_long(&mut self, text: impl Into<String>) {
        self.notice = Some((text.into(), Instant::now(), LONG_NOTICE_TTL));
        self.dirty = true;
    }

    pub fn notice_text(&self) -> Option<&str> {
        self.notice.as_ref().map(|(m, _, _)| m.as_str())
    }

    /// Drops an expired notice; `true` when one was dropped.
    pub fn expire_notice(&mut self, now: Instant) -> bool {
        if self.notice.as_ref().is_some_and(|(_, t, ttl)| now.duration_since(*t) > *ttl) {
            self.notice = None;
            self.dirty = true;
            return true;
        }
        false
    }

    pub fn push(&mut self, list: Vec<ClientEvent>) {
        for e in list {
            self.queue.push(e);
        }
    }

    /// One local input event: records gestures, translates, and holds a plain `Ctrl+V` back while
    /// the local clipboard is probed for an image (`limits` caps that image).
    pub fn on_input(&mut self, ev: &Event, px: (Option<u32>, Option<u32>), limits: ImageLimits) {
        if is_user_gesture(ev) {
            self.last_gesture = Some(Instant::now());
        }
        match translate(ev, px) {
            Ok(list) => {
                if self.can_upload && self.probe.is_none() && self.upload.is_none() && imgup::is_plain_ctrl_v(ev) {
                    let (tx, rx) = tokio::sync::oneshot::channel();
                    tokio::task::spawn_blocking(move || {
                        let _ = tx.send(imgup::capture(&limits));
                    });
                    self.probe = Some(Probe { rx, key: list, held: Vec::new() });
                } else if let Some(p) = self.probe.as_mut() {
                    p.held.extend(list);
                } else {
                    self.push(list);
                }
            }
            Err(Dropped::PasteTooLarge) => self.say("paste too large: dropped"),
            Err(Dropped::Unmappable) => {}
        }
    }

    /// Resolves when a pending clipboard probe finished (never when there is none).
    pub async fn probe_done(&mut self) -> Capture {
        match self.probe.as_mut() {
            Some(pr) => (&mut pr.rx).await.unwrap_or(Capture::NoImage),
            None => std::future::pending().await,
        }
    }

    /// The probe answered `cap`: start an upload, or release the held keys.
    pub fn on_probe(&mut self, cap: Capture, next_upload: &mut u64) {
        let Some(p) = self.probe.take() else { return };
        match cap {
            Capture::Image(bytes) => {
                *next_upload += 1;
                match Uploader::new(*next_upload, bytes) {
                    Some(u) => {
                        self.upload = Some(u);
                        self.say("sending clipboard image to the host...");
                    }
                    None => self.say("clipboard image is empty or too large"),
                }
            }
            Capture::NoImage => self.push(p.key),
            Capture::Refused(why) => self.say(why),
        }
        self.push(p.held);
    }

    /// A malformed pixel frame or layer was refused: say so once per link.
    fn note_bad_pixels(&mut self) {
        if !self.bad_pixels_noted {
            self.bad_pixels_noted = true;
            self.say("ignored a malformed pixel frame from the host");
        }
    }

    /// Applies one decoded host message's effect through `sink`.
    pub fn on_applied(&mut self, applied: Applied, sink: &mut impl HostSink) -> Step {
        match applied {
            Applied::Nothing => Step::Continue,
            Applied::Frame { seq } => {
                self.dirty = true;
                Step::Frame(seq)
            }
            Applied::Bell => {
                sink.bell();
                Step::Continue
            }
            Applied::Surfaces { screen_cols, screen_rows, items } => {
                if sink.surfaces(screen_cols, screen_rows, &items).is_err() {
                    self.note_bad_pixels();
                } else {
                    self.dirty = true;
                }
                Step::Continue
            }
            Applied::GuiLayer { screen_cols, screen_rows, overlays, scroll } => {
                if sink.gui_layer(screen_cols, screen_rows, &overlays, &scroll).is_err() {
                    self.note_bad_pixels();
                } else {
                    self.dirty = true;
                }
                Step::Continue
            }
            Applied::Font(f) => {
                if f.validate().is_ok() {
                    sink.font(&f);
                }
                Step::Continue
            }
            Applied::OpenUrl { url, browser } => {
                if self.last_gesture.is_none_or(|t| t.elapsed() > OPEN_URL_GESTURE_WINDOW) {
                    self.say("ignored a URL open the host sent without a recent click");
                    return Step::Continue;
                }
                self.last_gesture = None;
                if !self.local_files && crate::links::fileurl::is_file_url(&url) {
                    self.say("ignored a file URL: only a local client may open files");
                    return Step::Continue;
                }
                match sink.open_url(&url, browser.as_deref()) {
                    Ok(m) => self.say(m),
                    Err(e) => self.say(format!("could not open URL: {e}")),
                }
                Step::Continue
            }
            Applied::Clipboard { kind, data_b64 } => {
                sink.clipboard(&kind, &data_b64);
                Step::Continue
            }
            Applied::Bye(r) => match bye(r) {
                Ok(o) => Step::Exit(o),
                Err((why, deliberate)) => Step::Lost { why, deliberate },
            },
            Applied::HostError(code, text) => {
                if self.upload.take().is_some() {
                    // The host refused the image (size, budget, role): stop sending the rest.
                    self.say(format!("image paste refused by the host: {text}"));
                    return Step::Continue;
                }
                match code {
                    ErrorCode::RateLimited => {
                        self.queue.on_refused(Instant::now());
                        self.say("host rate-limited input; backing off");
                    }
                    ErrorCode::ReadOnly => self.say("host says this client is read-only"),
                    _ => self.say(format!("host: {text}")),
                }
                Step::Continue
            }
        }
    }

    /// The periodic tick: next upload chunk, paced input, ping. `Err` is a broken link.
    pub async fn on_tick(&mut self, link: &mut ThinLink, now: Instant) -> Result<(), LinkError> {
        if let Some(m) = self.upload.as_mut().and_then(Uploader::next_msg) {
            let last = matches!(m, ClientMsg::ImageChunk { last: true, .. });
            link.send(&m).await?;
            if last {
                self.upload = None;
                self.say("clipboard image sent to the host");
            }
        }
        flush(link, &mut self.queue).await?;
        if now.duration_since(self.last_ping) >= PING_EVERY {
            self.last_ping = now;
            self.ping_n += 1;
            link.send(&ClientMsg::Ping { n: self.ping_n }).await?;
        }
        Ok(())
    }
}

/// What the user did while the client waits for the host to come back.
pub enum UiInput {
    /// Give up (Ctrl-C, window closed with intent).
    Cancel,
    /// The viewport is now this many cells.
    Resize(u16, u16),
    /// The terminal/window is gone (hangup, signal, window destroyed).
    Closed,
    Other,
}

/// The front end's part of reconnecting: draw the "host restarting" text, report input.
#[allow(async_fn_in_trait)]
pub trait ReconnectUi {
    fn show(&mut self, text: &str);
    async fn next_input(&mut self) -> UiInput;
}

/// Tries to reach the host again until it answers, is clearly gone, or `window` closes. The last
/// frame stays on screen with a "host restarting" line; input typed meanwhile is discarded.
pub async fn reconnect(ui: &mut impl ReconnectUi, connector: &Connector, opts: &ComposeOpts, mut size: (u16, u16), why: &str, deliberate: bool, window: Duration) -> Result<ThinLink, Outcome> {
    let start = Instant::now();
    let mut attempt = 0u32;
    let c = connector;
    // The latest failure of a reconnect attempt (remote: what `ssh` said), shown with the reason.
    let mut detail: Option<String> = None;
    loop {
        let reason = detail.as_ref().map_or_else(|| why.to_string(), |d| format!("{why}; {d}"));
        ui.show(&c.reconnect_text(&reason));
        let gone = !c.host_may_return();
        if attempt > 0 || gone {
            match c.connect(size.0, size.1, opts, false).await {
                Ok(l) => return Ok(l),
                Err(e @ (LinkError::Refused(_) | LinkError::Host(..) | LinkError::Handshake(_) | LinkError::HostTooOld { .. })) if !c.is_remote() => return Err(out(EXIT_REFUSED, e.to_string())),
                // Over ssh a handshake that times out is a slow or broken link, not a verdict.
                Err(e @ (LinkError::Refused(_) | LinkError::Host(..) | LinkError::HostTooOld { .. })) => return Err(out(EXIT_REFUSED, e.to_string())),
                Err(e) => detail = Some(c.explain(&e.to_string()).await),
            }
        }
        if gone {
            let msg = if deliberate { "host ended".to_string() } else { c.gone_message() };
            return Err(out(if deliberate { EXIT_DETACHED } else { EXIT_IO }, msg));
        }
        if start.elapsed() >= window {
            // A socket/remote host that shut down on purpose (`:quit --end`) and has no successor ended.
            if deliberate && !c.checks_host() {
                return Err(out(EXIT_DETACHED, "host ended"));
            }
            return Err(out(EXIT_IO, format!("lost connection to {} ({reason}) and it did not come back", c.label())));
        }
        attempt += 1;
        let delay = jitter((RECONNECT_BASE * 2u32.pow(attempt.min(4))).min(RECONNECT_MAX), attempt);
        let sleep = tokio::time::sleep(delay);
        tokio::pin!(sleep);
        loop {
            tokio::select! {
                _ = &mut sleep => break,
                inp = ui.next_input() => match inp {
                    UiInput::Cancel => return Err(out(EXIT_IO, "gave up waiting for the host")),
                    UiInput::Closed => return Err(out(EXIT_DETACHED, "")),
                    UiInput::Resize(c, r) => size = (c, r),
                    UiInput::Other => {}
                },
            }
        }
    }
}

#[cfg(test)]
#[path = "session_core_tests.rs"]
mod tests;
