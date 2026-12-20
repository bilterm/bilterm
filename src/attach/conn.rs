//! One attach connection: bounded handshake (`Hello` -> `HelloOk`/`Refuse`) then a small control
//! loop (`Attach`, `Detach`, `Ping`, `Input`/`Act`/`Resize` for `rw` clients) that, once attached,
//! also streams screen data from the hub through a bounded outbound queue (T-A6).
//! Generic over the stream so tests drive it with in-memory duplex pipes. Never panics on bad
//! peers: every failure becomes a best-effort `Error`/`Refuse`/`Bye` and a close.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::watch;
use tokio::time::timeout;

use super::compose::{ComposeSink, CAP_COMPOSE, SCREEN_SESSION};
use super::frame::{Direction, Frame, FrameError, FrameReader, HANDSHAKE_MAX_PAYLOAD};
use super::gui_layer::{CAP_FONT_NOTICE, CAP_GUI_PIXELS};
use super::handshake::{negotiate_with, HOST_PROTO_MAX, HOST_PROTO_MIN};
use super::hub::AttachHub;
use super::input::{HostRequest, InputError, RequestSink, TokenBucket, decode_input_b64};
use super::limits::validate_dims;
use super::limits::{
    CONTROL_BURST, EVENT_BURST, HANDSHAKE_MAX_BYTES, HANDSHAKE_TIMEOUT, MAX_CONTROL_PER_SEC, MAX_EVENTS_PER_SEC, INPUT_BURST_BYTES, INPUT_RATE_BYTES_PER_SEC, MAX_ACT_PER_SEC, MAX_MISSED_PINGS,
    PING_INTERVAL,
};
use super::msg::{ByeReason, ClientMsg, ErrorCode, HostMsg, MsgError, Role};
use super::outq::OutQueue;
use super::registry::ClientSlot;
use super::session::{AckError, ClientSession};
use super::sideband::{CAP_QUIT_CONFIRM, upload_bucket, UploadState, CAP_IMAGE_UPLOAD, CAP_SURFACES};
use super::size_owner::SizeError;
use super::stream::{ConnStream, StreamEnd};
use crate::colon_command::parse_colon_command;

/// Consecutive recoverable protocol errors tolerated before the connection is dropped.
pub const MAX_CONSECUTIVE_ERRORS: u32 = 16;
/// Largest single socket read.
const READ_CHUNK: usize = 4096;

/// What the host says about itself in `HelloOk`.
#[derive(Clone, Debug)]
pub struct HostInfo {
    pub name: String,
    pub pid: u32,
    pub version: String,
    pub caps: Vec<String>,
    /// Bounded queue into the control plane for accepted `Input`/`Act`; `None` = not supported.
    pub requests: Option<RequestSink>,
    /// Streaming rendezvous with the control plane; `None` = control-only (no screen data).
    pub hub: Option<Arc<AttachHub>>,
    /// Bounded queue for accepted v2 `Event`/`ClientInfo`/`Env`; `Some` is what makes the host
    /// advertise the `compose` capability (it also needs `hub`).
    pub compose: Option<ComposeSink>,
}

#[derive(Clone, Copy, Debug)]
pub struct ConnConfig {
    pub handshake_timeout: Duration,
    pub idle_timeout: Duration,
    pub write_timeout: Duration,
    /// Sustained `Input` bytes per second (decoded) and burst size.
    pub input_rate: usize,
    pub input_burst: usize,
    /// Sustained `Act` messages per second (burst equals one second's worth).
    pub act_per_sec: u32,
    /// Sustained composed-mode `Event`s per second (burst `EVENT_BURST`-scaled) and
    /// `ClientInfo`/`Env` messages per second.
    pub events_per_sec: u32,
    pub control_per_sec: u32,
    /// Highest protocol version this host will negotiate (default: the build's). Lowering it
    /// makes the host behave as an older build, which is how the version matrix is tested.
    pub max_proto: u16,
}

impl Default for ConnConfig {
    fn default() -> Self {
        Self {
            handshake_timeout: HANDSHAKE_TIMEOUT,
            idle_timeout: PING_INTERVAL * MAX_MISSED_PINGS,
            write_timeout: Duration::from_secs(5),
            input_rate: INPUT_RATE_BYTES_PER_SEC,
            input_burst: INPUT_BURST_BYTES,
            act_per_sec: MAX_ACT_PER_SEC,
            events_per_sec: MAX_EVENTS_PER_SEC,
            control_per_sec: MAX_CONTROL_PER_SEC,
            max_proto: HOST_PROTO_MAX,
        }
    }
}

/// Why a connection ended (logging and tests).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnEnd {
    Eof,
    Detached,
    HandshakeTimeout,
    HandshakeInvalid,
    Refused,
    Protocol,
    Idle,
    HostShutdown,
    WriteFailed,
    /// Closed by the lag policy (`Bye{lagged_resync_failed}`) or an operator `attach.kick` (`Bye{kicked}`).
    Kicked,
}

struct Rx {
    reader: FrameReader,
    ready: VecDeque<Frame>,
    read_total: usize,
}

impl Rx {
    /// Next complete frame; `Ok(None)` on clean EOF. Cancel-safe (only `read` awaits).
    async fn next_frame<R: AsyncRead + Unpin>(&mut self, r: &mut R) -> Result<Option<Frame>, FrameError> {
        let mut buf = [0u8; READ_CHUNK];
        loop {
            if let Some(f) = self.ready.pop_front() {
                return Ok(Some(f));
            }
            let n = match r.read(&mut buf).await {
                Ok(0) | Err(_) => return Ok(None),
                Ok(n) => n,
            };
            self.read_total = self.read_total.saturating_add(n);
            let frames = self.reader.push_all(&buf[..n])?;
            self.ready.extend(frames);
        }
    }
}

struct Io<S> {
    stream: S,
    rx: Rx,
    cfg: ConnConfig,
}

impl<S: AsyncRead + AsyncWrite + Unpin> Io<S> {
    async fn next_frame(&mut self) -> Result<Option<Frame>, FrameError> {
        self.rx.next_frame(&mut self.stream).await
    }

    /// Direct write; only used before the control loop owns the writer (handshake).
    async fn send(&mut self, msg: &HostMsg) -> bool {
        let Ok(bytes) = msg.encode() else {
            return false;
        };
        matches!(
            timeout(self.cfg.write_timeout, async {
                self.stream.write_all(&bytes).await?;
                self.stream.flush().await
            })
            .await,
            Ok(Ok(()))
        )
    }

    async fn send_error(&mut self, code: ErrorCode, message: &str) -> bool {
        self.send(&HostMsg::Error { code, message: message.to_string() }).await
    }
}

/// Runs the whole connection to completion. The slot is released when this returns.
pub async fn serve_connection<S>(
    stream: S,
    slot: ClientSlot,
    host: Arc<HostInfo>,
    mut shutdown: watch::Receiver<bool>,
    cfg: ConnConfig,
) -> ConnEnd
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let mut io = Io {
        stream,
        rx: Rx { reader: FrameReader::with_max_payload(HANDSHAKE_MAX_PAYLOAD), ready: VecDeque::new(), read_total: 0 },
        cfg,
    };
    let neg = match timeout(cfg.handshake_timeout, handshake(&mut io, &slot, &host)).await {
        Err(_) => {
            io.send_error(ErrorCode::BadRequest, "handshake timeout").await;
            return ConnEnd::HandshakeTimeout;
        }
        Ok(Err(end)) => return end,
        Ok(Ok(neg)) => neg,
    };
    // Hello accepted: widen the cap for later headers; buffered/queued bytes are kept so a
    // pipelined follow-up frame is not lost.
    io.rx.reader.set_max_payload(Direction::ClientToHost.max_payload());
    control_loop(&mut io, &slot, &host, &mut shutdown, neg).await
}

/// What `Hello` settled on.
#[derive(Clone, Copy, Debug)]
struct Negotiated {
    /// Proto >= 2, both sides listed `compose`, and the host can serve it.
    compose: bool,
    /// `compose` plus both sides listed `surfaces` (the client paints kitty-graphics pixels).
    surfaces: bool,
    /// `compose` plus both sides listed `image_upload` (client-side image paste).
    image_upload: bool,
    /// `surfaces` plus both sides listed `gui_pixels` (11d GUI pixel scenes and `GuiLayer`).
    gui_pixels: bool,
}

async fn handshake<S: AsyncRead + AsyncWrite + Unpin>(io: &mut Io<S>, slot: &ClientSlot, host: &HostInfo) -> Result<Negotiated, ConnEnd> {
    let frame = match io.next_frame().await {
        Ok(Some(f)) => f,
        Ok(None) => return Err(ConnEnd::Eof),
        Err(e) => {
            let (msg, end) = frame_error_reply(e);
            io.send(&msg).await;
            return Err(end);
        }
    };
    if io.rx.read_total > HANDSHAKE_MAX_BYTES + READ_CHUNK {
        io.send_error(ErrorCode::LimitExceeded, "handshake too large").await;
        return Err(ConnEnd::HandshakeInvalid);
    }
    let msg = match ClientMsg::decode(&frame) {
        Ok(m) => m,
        Err(e) => {
            io.send_error(e.code(), &e.to_string()).await;
            return Err(ConnEnd::HandshakeInvalid);
        }
    };
    let ClientMsg::Hello { proto_min, proto_max, client_kind, client_name, caps } = msg else {
        io.send_error(ErrorCode::BadRequest, "expected Hello").await;
        return Err(ConnEnd::HandshakeInvalid);
    };
    let proto = match negotiate_with(proto_min, proto_max, HOST_PROTO_MIN, io.cfg.max_proto.clamp(HOST_PROTO_MIN, HOST_PROTO_MAX)) {
        Ok(p) => p,
        Err(r) => {
            io.send(&refuse(r.0)).await;
            return Err(ConnEnd::Refused);
        }
    };
    let compose = proto >= 2 && host.compose.is_some() && host.hub.is_some() && caps.iter().any(|c| c == CAP_COMPOSE);
    let surfaces = compose && caps.iter().any(|c| c == CAP_SURFACES);
    let image_upload = compose && caps.iter().any(|c| c == CAP_IMAGE_UPLOAD);
    let gui_pixels = surfaces && caps.iter().any(|c| c == CAP_GUI_PIXELS);
    // `font_notice` is routed by the plane from the registry's caps (GUI `@screen` clients only).
    let font_notice = compose && caps.iter().any(|c| c == CAP_FONT_NOTICE);
    let quit_confirm = compose && caps.iter().any(|c| c == CAP_QUIT_CONFIRM);
    slot.registry().lock().set_hello(slot.id(), client_kind, client_name, caps);
    let mut host_caps: Vec<String> = host.caps.iter().filter(|c| ![CAP_COMPOSE, CAP_SURFACES, CAP_IMAGE_UPLOAD, CAP_GUI_PIXELS, CAP_FONT_NOTICE, CAP_QUIT_CONFIRM].contains(&c.as_str())).cloned().collect();
    if compose {
        host_caps.push(CAP_COMPOSE.to_string());
    }
    if surfaces {
        host_caps.push(CAP_SURFACES.to_string());
    }
    if image_upload {
        host_caps.push(CAP_IMAGE_UPLOAD.to_string());
    }
    if gui_pixels {
        host_caps.push(CAP_GUI_PIXELS.to_string());
    }
    if font_notice {
        host_caps.push(CAP_FONT_NOTICE.to_string());
    }
    if quit_confirm {
        host_caps.push(CAP_QUIT_CONFIRM.to_string());
    }
    let ok = HostMsg::HelloOk {
        proto,
        host_version: host.version.clone(),
        host_name: host.name.clone(),
        host_pid: host.pid,
        caps: host_caps,
        // Session/pane listing arrives with `Layout` (T-A4); nothing to report from here.
        sessions: Vec::new(),
        client_id: slot.id(),
    };
    if io.send(&ok).await { Ok(Negotiated { compose, surfaces, image_upload, gui_pixels }) } else { Err(ConnEnd::WriteFailed) }
}

fn refuse(reason: String) -> HostMsg {
    HostMsg::Refuse { reason, host_proto_min: HOST_PROTO_MIN, host_proto_max: HOST_PROTO_MAX }
}

/// Frame-level failure: version skew gets a `Refuse`, the rest an `Error`.
fn frame_error_reply(e: FrameError) -> (HostMsg, ConnEnd) {
    match e {
        FrameError::UnsupportedVersion(_) => (refuse(e.to_string()), ConnEnd::Refused),
        _ => {
            let code = MsgError::Frame(e.clone()).code();
            (HostMsg::Error { code, message: e.to_string() }, ConnEnd::Protocol)
        }
    }
}

/// Granularity of the deadline/idle/pump tick inside the control loop.
fn tick_period(cfg: &ConnConfig) -> Duration {
    (cfg.idle_timeout / 4).clamp(Duration::from_millis(10), Duration::from_millis(250))
}

fn soft(out: &mut OutQueue, code: ErrorCode, text: &str) -> bool {
    out.push(&HostMsg::Error { code, message: text.to_string() })
}

/// Streaming state created by a successful `Attach` when the host has a hub.
pub(super) struct Streaming {
    conn: ConnStream,
    frames: watch::Receiver<Arc<super::hub::Published>>,
    replies: tokio::sync::mpsc::Receiver<HostMsg>,
}

/// Mutable streaming state kept apart from the two receivers so `select!` can poll them together.
struct StreamState {
    conn: ConnStream,
    latest: Option<Arc<super::hub::Published>>,
}

async fn control_loop<S: AsyncRead + AsyncWrite + Unpin>(
    io: &mut Io<S>,
    slot: &ClientSlot,
    host: &HostInfo,
    shutdown: &mut watch::Receiver<bool>,
    neg: Negotiated,
) -> ConnEnd {
    let Io { stream, rx, cfg } = io;
    let cfg = *cfg;
    let (mut rd, mut wr) = tokio::io::split(stream);
    let mut out = OutQueue::with_limits(&super::limits::SurfaceLimits::for_gui_pixels(neg.gui_pixels));
    let mut errors = 0u32;
    let mut limits = Limits {
        input: TokenBucket::new(cfg.input_rate, cfg.input_burst),
        act: TokenBucket::new(cfg.act_per_sec as usize, cfg.act_per_sec as usize),
        events: TokenBucket::new(cfg.events_per_sec as usize, (cfg.events_per_sec.max(1) * EVENT_BURST / MAX_EVENTS_PER_SEC) as usize),
        control: TokenBucket::new(cfg.control_per_sec as usize, (cfg.control_per_sec.max(1) * CONTROL_BURST / MAX_CONTROL_PER_SEC) as usize),
        compose: neg.compose,
        paste_total: 0,
        surfaces: neg.surfaces,
        image_upload: neg.image_upload,
        gui_pixels: neg.gui_pixels,
        upload: UploadState::default(),
        upload_bucket: upload_bucket(),
    };
    let mut streaming: Option<StreamState> = None;
    let mut frames_rx: Option<watch::Receiver<Arc<super::hub::Published>>> = None;
    let mut replies_rx: Option<tokio::sync::mpsc::Receiver<HostMsg>> = None;
    let epoch = tokio::time::Instant::now();
    let mut last_rx = epoch;
    let mut tick = tokio::time::interval(tick_period(&cfg));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let end = loop {
        tokio::select! {
            biased;
            _ = shutdown.changed() => {
                out.push(&HostMsg::Bye { reason: ByeReason::HostShutdown });
                break ConnEnd::HostShutdown;
            }
            () = slot.kicked() => {
                out.push(&HostMsg::Bye { reason: ByeReason::Kicked });
                break ConnEnd::Kicked;
            }
            w = out.write_some(&mut wr), if !out.is_empty() => match w {
                Ok(_) => {
                    if let Some(s) = streaming.as_mut() {
                        s.conn.on_progress(epoch.elapsed(), &out);
                    }
                }
                Err(_) => break ConnEnd::WriteFailed,
            },
            r = rx.next_frame(&mut rd) => {
                last_rx = tokio::time::Instant::now();
                let frame = match r {
                    Ok(Some(f)) => f,
                    Ok(None) => break ConnEnd::Eof,
                    Err(e) => {
                        let (msg, end) = frame_error_reply(e);
                        out.push(&msg);
                        break end;
                    }
                };
                let step = match ClientMsg::decode(&frame) {
                    Ok(msg) => handle(&mut out, streaming.as_mut().map(|s| &mut s.conn), slot, host, &mut limits, msg),
                    Err(e) => Step::Soft(e.code(), e.to_string()),
                };
                match step {
                    Step::Continue => errors = 0,
                    Step::Soft(code, text) => {
                        errors += 1;
                        if !soft(&mut out, code, &text) {
                            break ConnEnd::WriteFailed;
                        }
                    }
                    Step::Attached(j) => {
                        errors = 0;
                        let Streaming { conn, frames, replies } = *j;
                        streaming = Some(StreamState { conn, latest: None });
                        frames_rx = Some(frames);
                        replies_rx = Some(replies);
                    }
                    Step::End(end) => break end,
                }
                if errors >= MAX_CONSECUTIVE_ERRORS {
                    soft(&mut out, ErrorCode::RateLimited, "too many protocol errors");
                    break ConnEnd::Protocol;
                }
            }
            c = wait_frames(&mut frames_rx) => {
                if c.is_err() {
                    break ConnEnd::HostShutdown;
                }
                if let (Some(s), Some(f)) = (streaming.as_mut(), frames_rx.as_mut()) {
                    s.latest = Some(f.borrow_and_update().clone());
                    s.conn.mark_fresh();
                    if let Some(end) = stream_step(s, &mut out, epoch.elapsed(), false) {
                        break end;
                    }
                }
            }
            reply = next_reply(&mut replies_rx) => {
                match reply {
                    Some(m) => {
                        if !out.push(&m) {
                            break ConnEnd::WriteFailed;
                        }
                        // A `Bye` pushed by the control plane (`ClientQuit`) ends this connection after it is flushed.
                        if matches!(m, HostMsg::Bye { .. }) {
                            break ConnEnd::Detached;
                        }
                    }
                    None => replies_rx = None,
                }
            }
            _ = tick.tick() => {
                if last_rx.elapsed() >= cfg.idle_timeout {
                    out.push(&HostMsg::Bye { reason: ByeReason::IdleTimeout });
                    break ConnEnd::Idle;
                }
                if let Some(end) = streaming.as_mut().and_then(|s| stream_step(s, &mut out, epoch.elapsed(), true)) {
                    break end;
                }
            }
        }
    };
    // Best effort: deliver the last Error/Bye (bounded, so a dead peer cannot hold the task).
    out.flush(&mut wr, cfg.write_timeout.min(Duration::from_secs(1))).await;
    end
}

/// Pumps the diff session and applies the lag policy. `Some` = the connection must end.
fn stream_step(s: &mut StreamState, out: &mut OutQueue, now: Duration, deadlines: bool) -> Option<ConnEnd> {
    let latest = s.latest.clone()?;
    let mut r = s.conn.pump(&latest, out, now);
    if deadlines && r == StreamEnd::Continue {
        r = s.conn.check_stall(out, now);
    }
    match r {
        StreamEnd::Continue => None,
        StreamEnd::Overflow => Some(ConnEnd::WriteFailed),
        StreamEnd::Kick(reason) => {
            out.push(&HostMsg::Bye { reason });
            Some(ConnEnd::Kicked)
        }
    }
}

async fn wait_frames(s: &mut Option<watch::Receiver<Arc<super::hub::Published>>>) -> Result<(), watch::error::RecvError> {
    match s {
        Some(r) => r.changed().await,
        None => std::future::pending().await,
    }
}

async fn next_reply(s: &mut Option<tokio::sync::mpsc::Receiver<HostMsg>>) -> Option<HostMsg> {
    match s {
        Some(r) => r.recv().await,
        None => std::future::pending().await,
    }
}

/// Per-connection rate limiters.
pub(super) struct Limits {
    pub(super) input: TokenBucket,
    pub(super) act: TokenBucket,
    pub(super) events: TokenBucket,
    pub(super) control: TokenBucket,
    /// `compose` was negotiated: v2 messages and `@screen` are allowed.
    pub(super) compose: bool,
    /// Bytes of the paste currently being chunked in (`Paste.more`); reset when it completes.
    pub(super) paste_total: usize,
    /// `surfaces` / `image_upload` were negotiated.
    pub(super) surfaces: bool,
    pub(super) image_upload: bool,
    /// `gui_pixels` was negotiated (a `@screen` attach also gets the GUI layer).
    pub(super) gui_pixels: bool,
    /// The image upload being assembled and its byte-rate bucket.
    pub(super) upload: UploadState,
    pub(super) upload_bucket: TokenBucket,
}

pub(super) enum Step {
    Continue,
    Soft(ErrorCode, String),
    Attached(Box<Streaming>),
    End(ConnEnd),
}

pub(super) fn soft_step(code: ErrorCode, text: &str) -> Step {
    Step::Soft(code, text.to_string())
}

fn handle(
    out: &mut OutQueue,
    stream: Option<&mut ConnStream>,
    slot: &ClientSlot,
    host: &HostInfo,
    limits: &mut Limits,
    msg: ClientMsg,
) -> Step {
    match msg {
        ClientMsg::Hello { .. } => soft_step(ErrorCode::BadRequest, "already greeted"),
        ClientMsg::Attach { session, role, cols, rows, pane_filter, scope, window } => {
            if slot.registry().lock().is_attached(slot.id()) {
                return soft_step(ErrorCode::BadRequest, "already attached");
            }
            if validate_dims(cols, rows).is_err() {
                return soft_step(ErrorCode::LimitExceeded, "terminal size out of bounds");
            }
            let screen = session == SCREEN_SESSION;
            if screen && !limits.compose {
                return soft_step(ErrorCode::BadRequest, "compose capability not negotiated");
            }
            let wants_scope = super::scope::attach_requests_scope(
                &session,
                pane_filter.as_deref(),
                scope.as_ref(),
                window.as_deref(),
                &host.name,
            );
            let resolved = if let Some(h) = &host.hub {
                let cat = h.catalog();
                match super::scope::resolve_attach_scope(
                    &session,
                    pane_filter.as_deref(),
                    scope.as_ref(),
                    window.as_deref(),
                    &host.name,
                    &cat,
                ) {
                    Ok(r) => r,
                    Err(e) => {
                        out.push(&HostMsg::Error { code: ErrorCode::BadRequest, message: e.to_string() });
                        return Step::End(ConnEnd::Refused);
                    }
                }
            } else if wants_scope {
                out.push(&HostMsg::Error {
                    code: ErrorCode::BadRequest,
                    message: "scoped attach requires live session catalog".into(),
                });
                return Step::End(ConnEnd::Refused);
            } else {
                None
            };
            let joined = match &host.hub {
                Some(h) => {
                    let res = match &resolved {
                        Some(sc) => h.join_scoped(slot.id(), sc.clone(), screen, cols, rows),
                        None => h.join(slot.id(), role, cols, rows),
                    };
                    match res {
                        Ok(j) => Some(j),
                        Err(_) => return soft_step(ErrorCode::BadRequest, "cannot register terminal size"),
                    }
                }
                None => None,
            };
            let reg_session = match (&resolved, screen) {
                (Some(sc), false) => format!("{}{}", super::scope::SCOPE_SESSION_PREFIX, sc.session),
                _ => session,
            };
            slot.registry().lock().set_attached(slot.id(), reg_session, role, cols, rows);
            match joined {
                Some(j) => Step::Attached(Box::new(Streaming {
                    conn: {
                        let filter_vec = resolved.as_ref().and_then(|s| s.pane_filter_vec());
                        let cs = if screen {
                            ClientSession::new_screen(role).with_client(slot.id())
                        } else {
                            ClientSession::new(role, filter_vec.as_deref().or(pane_filter.as_deref()))
                        };
                        let c = ConnStream::new(cs, j.guard);
                        // Scoped v2 clients receive their dedicated composed screen only (no host-wide pixel sidebands).
                        let c = if screen && resolved.is_none() && limits.surfaces { c.with_surfaces() } else { c };
                        if screen && resolved.is_none() && limits.gui_pixels { c.with_gui_pixels(slot.id()) } else { c }
                    },
                    frames: j.frames,
                    replies: j.replies,
                })),
                None => Step::Continue,
            }
        }
        ClientMsg::Detach {} => Step::End(ConnEnd::Detached),
        ClientMsg::Ping { n } => {
            if out.push(&HostMsg::Pong { n }) {
                Step::Continue
            } else {
                Step::End(ConnEnd::WriteFailed)
            }
        }
        ClientMsg::ClipboardReply { .. } => Step::Continue,
        m @ (ClientMsg::Event { .. } | ClientMsg::ClientInfo { .. } | ClientMsg::Env { .. } | ClientMsg::ImageChunk { .. }) => {
            super::conn_compose::handle(slot, host, limits, m)
        }
        ClientMsg::Ack { pane, seq } => match stream {
            Some(s) => match s.session.on_ack(pane, seq) {
                Ok(()) | Err(AckError::UnknownPane) => Step::Continue,
                Err(AckError::FromFuture) => soft_step(ErrorCode::BadRequest, "ack for a frame never sent"),
            },
            None => Step::Continue,
        },
        ClientMsg::Input { pane, data_b64 } => {
            let Some(sink) = &host.requests else {
                return unsupported();
            };
            if let Err(step) = require_rw(slot) {
                return step;
            }
            let bytes = match decode_input_b64(&data_b64) {
                Ok(b) => b,
                Err(InputError::TooLarge) => {
                    return soft_step(ErrorCode::LimitExceeded, "input too large");
                }
                Err(_) => return soft_step(ErrorCode::BadRequest, "invalid input payload"),
            };
            if !limits.input.try_take(bytes.len(), Instant::now()) {
                return soft_step(ErrorCode::RateLimited, "input rate limit exceeded");
            }
            if let Some(h) = &host.hub {
                h.activity(slot.id());
            }
            enqueue(sink, HostRequest::PaneInput { client: slot.id(), pane, bytes })
        }
        ClientMsg::Act { cmd } => {
            let Some(sink) = &host.requests else {
                return unsupported();
            };
            if let Err(step) = require_rw(slot) {
                return step;
            }
            if !limits.act.try_take(1, Instant::now()) {
                return soft_step(ErrorCode::RateLimited, "act rate limit exceeded");
            }
            // Same parser as the keyboard `:` prompt and `wm.command`; typed Actions are never on the wire.
            let text = if cmd.trim_start().starts_with(':') { cmd.trim().to_string() } else { format!(":{}", cmd.trim()) };
            match parse_colon_command(&text) {
                Some(Ok(action)) => enqueue(sink, HostRequest::Act { client: slot.id(), action }),
                _ => soft_step(ErrorCode::BadRequest, "not a valid colon command"),
            }
        }
        ClientMsg::Resize { cols, rows, .. } => {
            let Some(hub) = &host.hub else {
                return unsupported();
            };
            if let Err(step) = require_rw(slot) {
                return step;
            }
            match hub.resize(slot.id(), cols, rows) {
                Ok(()) => Step::Continue,
                Err(SizeError::BadDims(_)) => soft_step(ErrorCode::LimitExceeded, "terminal size out of bounds"),
                Err(SizeError::ReadOnly) => soft_step(ErrorCode::ReadOnly, "read-only client"),
                Err(_) => soft_step(ErrorCode::BadRequest, "cannot resize"),
            }
        }
    }
}

pub(super) fn unsupported() -> Step {
    soft_step(ErrorCode::UnknownMessage, "not supported by this host build yet")
}

/// Input and `Act` need a completed `Attach` with the `rw` role; `ro` observers are refused.
pub(super) fn require_rw(slot: &ClientSlot) -> Result<(), Step> {
    match slot.registry().lock().role_of(slot.id()) {
        Some(Role::Rw) => Ok(()),
        Some(Role::Ro) => Err(soft_step(ErrorCode::ReadOnly, "read-only client")),
        None => Err(soft_step(ErrorCode::BadRequest, "attach first")),
    }
}

pub(super) fn enqueue_compose(sink: &ComposeSink, req: super::compose::ComposeRequest) -> Step {
    match sink.try_send(req) {
        Ok(()) => Step::Continue,
        Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => soft_step(ErrorCode::RateLimited, "host busy"),
        Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => Step::End(ConnEnd::HostShutdown),
    }
}

/// Never awaits the plane: a full queue is back-pressure on this client, not a stall.
pub(super) fn enqueue(sink: &RequestSink, req: HostRequest) -> Step {
    match sink.try_send(req) {
        Ok(()) => Step::Continue,
        Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => soft_step(ErrorCode::RateLimited, "host busy"),
        Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => Step::End(ConnEnd::HostShutdown),
    }
}

#[cfg(test)]
mod scoped_tests {
    use super::*;
    use crate::attach::msg::ClientKind;
    use crate::attach::registry::SharedRegistry;
    use crate::attach::scope::{AttachScope, ScopeCatalog, SessionCatalog, SCOPE_SESSION_PREFIX};
    use std::collections::BTreeMap;
    use tokio::io::{duplex, DuplexStream};

    struct Peer {
        stream: DuplexStream,
        fr: FrameReader,
        q: VecDeque<Frame>,
    }

    impl Peer {
        async fn send(&mut self, msg: &ClientMsg) {
            self.stream.write_all(&msg.encode().unwrap()).await.unwrap();
        }
        async fn recv(&mut self) -> Option<HostMsg> {
            let mut b = [0u8; 4096];
            loop {
                if let Some(f) = self.q.pop_front() {
                    return Some(HostMsg::decode(&f).unwrap());
                }
                let n = timeout(Duration::from_secs(2), self.stream.read(&mut b)).await.ok()?.ok()?;
                if n == 0 {
                    return None;
                }
                self.q.extend(self.fr.push_all(&b[..n]).unwrap());
            }
        }
    }

    fn test_catalog() -> ScopeCatalog {
        let mut sessions = BTreeMap::new();
        sessions.insert(
            "active".into(),
            SessionCatalog { name: "active".into(), active: true, panes: vec![1, 2], window_order: vec![1, 2] },
        );
        sessions.insert(
            "ops".into(),
            SessionCatalog { name: "ops".into(), active: false, panes: vec![10, 20], window_order: vec![20, 10] },
        );
        ScopeCatalog { active_session: "active".into(), sessions }
    }

    fn fast_cfg() -> ConnConfig {
        ConnConfig {
            handshake_timeout: Duration::from_millis(500),
            idle_timeout: Duration::from_secs(5),
            write_timeout: Duration::from_millis(500),
            ..ConnConfig::default()
        }
    }

    async fn connect(host: Arc<HostInfo>, reg: &SharedRegistry, caps: &[&str]) -> (Peer, watch::Sender<bool>, tokio::task::JoinHandle<ConnEnd>) {
        let (a, b) = duplex(1 << 16);
        let (tx, rx) = watch::channel(false);
        let slot = reg.reserve().unwrap();
        let task = tokio::spawn(serve_connection(b, slot, host, rx, fast_cfg()));
        let mut peer = Peer { stream: a, fr: FrameReader::new(Direction::HostToClient), q: VecDeque::new() };
        peer.send(&ClientMsg::Hello {
            proto_min: 1,
            proto_max: 2,
            client_kind: ClientKind::Tui,
            client_name: "c".into(),
            caps: caps.iter().map(|c| (*c).to_string()).collect(),
        })
        .await;
        assert!(matches!(peer.recv().await.unwrap(), HostMsg::HelloOk { .. }));
        (peer, tx, task)
    }

    #[tokio::test]
    async fn scoped_attach_rejects_invalid_targets_with_refused() {
        let hub = Arc::new(AttachHub::new());
        hub.set_catalog(test_catalog());
        let hinfo = Arc::new(HostInfo { name: "h".into(), pid: 7, version: "t".into(), caps: vec![], requests: None, hub: Some(hub), compose: None });
        let reg = SharedRegistry::new(4);

        let cases = vec![
            (
                ClientMsg::Attach {
                    session: "h".into(),
                    role: Role::Rw,
                    cols: 80,
                    rows: 24,
                    pane_filter: None,
                    scope: Some(AttachScope::Session("does-not-exist".into())),
                    window: None,
                },
                "does-not-exist",
            ),
            (
                ClientMsg::Attach {
                    session: "h".into(),
                    role: Role::Rw,
                    cols: 80,
                    rows: 24,
                    pane_filter: None,
                    scope: None,
                    window: Some("w9:ops".into()),
                },
                "w9:ops",
            ),
            (
                ClientMsg::Attach {
                    session: "h".into(),
                    role: Role::Rw,
                    cols: 80,
                    rows: 24,
                    pane_filter: Some(vec![10]),
                    scope: Some(AttachScope::Session("ops".into())),
                    window: None,
                },
                "--window",
            ),
            (
                ClientMsg::Attach {
                    session: "h".into(),
                    role: Role::Rw,
                    cols: 80,
                    rows: 24,
                    pane_filter: None,
                    scope: Some(AttachScope::Panes { session: Some("ops".into()), panes: vec![99] }),
                    window: None,
                },
                "99",
            ),
            (
                ClientMsg::Attach {
                    session: "@scope:../evil".into(),
                    role: Role::Rw,
                    cols: 80,
                    rows: 24,
                    pane_filter: None,
                    scope: None,
                    window: None,
                },
                "../evil",
            ),
            (
                ClientMsg::Attach {
                    session: "h".into(),
                    role: Role::Rw,
                    cols: 80,
                    rows: 24,
                    pane_filter: Some(vec![]),
                    scope: None,
                    window: None,
                },
                "empty",
            ),
            (
                ClientMsg::Attach { session: "h".into(), role: Role::Rw, cols: 80, rows: 24, pane_filter: None, scope: Some(AttachScope::Session("../evil".into())), window: None },
                "../evil",
            ),
            (
                ClientMsg::Attach { session: "h".into(), role: Role::Rw, cols: 80, rows: 24, pane_filter: None, scope: Some(AttachScope::Panes { session: Some("ops".into()), panes: vec![] }), window: None },
                "empty",
            ),
            (
                ClientMsg::Attach { session: "h".into(), role: Role::Rw, cols: 80, rows: 24, pane_filter: None, scope: None, window: Some("not-a-window".into()) },
                "not-a-window",
            ),
        ];

        for (msg, expected_sub) in cases {
            let (mut peer, _sd, task) = connect(hinfo.clone(), &reg, &[]).await;
            peer.send(&msg).await;
            match peer.recv().await.unwrap() {
                HostMsg::Error { code: ErrorCode::BadRequest, message } => {
                    assert!(message.contains(expected_sub), "expected '{expected_sub}' in '{message}'");
                }
                other => panic!("expected BadRequest error, got {other:?}"),
            }
            assert_eq!(task.await.unwrap(), ConnEnd::Refused);
            assert_eq!(reg.lock().len(), 0);
        }

        // Over-length `scope` session fails wire bounds (`ClientMsg::validate`) with `LimitExceeded`.
        let (mut peer, _sd, task) = connect(hinfo.clone(), &reg, &[]).await;
        let too_long = "x".repeat(super::super::limits::MAX_HELLO_STRING_BYTES + 1);
        peer.send(&ClientMsg::Attach {
            session: "h".into(),
            role: Role::Rw,
            cols: 80,
            rows: 24,
            pane_filter: None,
            scope: Some(AttachScope::Session(too_long)),
            window: None,
        })
        .await;
        match peer.recv().await.unwrap() {
            HostMsg::Error { code: ErrorCode::LimitExceeded, message } => {
                assert!(message.contains("scope session"), "expected 'scope session' in '{message}'");
            }
            other => panic!("expected LimitExceeded error, got {other:?}"),
        }
        assert_eq!(reg.to_json()["clients"][0]["state"], "ready");
        peer.send(&ClientMsg::Detach {}).await;
        assert_eq!(task.await.unwrap(), ConnEnd::Detached);
        assert_eq!(reg.lock().len(), 0);

        // Without a live hub/catalog, any scoped attach is refused immediately.
        let no_hub = Arc::new(HostInfo { name: "h".into(), pid: 7, version: "t".into(), caps: vec![], requests: None, hub: None, compose: None });
        let (mut peer, _sd, task) = connect(no_hub, &reg, &[]).await;
        peer.send(&ClientMsg::Attach {
            session: "h".into(),
            role: Role::Rw,
            cols: 80,
            rows: 24,
            pane_filter: None,
            scope: Some(AttachScope::Session("ops".into())),
            window: None,
        })
        .await;
        assert!(matches!(peer.recv().await.unwrap(), HostMsg::Error { code: ErrorCode::BadRequest, .. }));
        assert_eq!(task.await.unwrap(), ConnEnd::Refused);
        assert_eq!(reg.lock().len(), 0);
    }

    #[tokio::test]
    async fn scoped_attach_joins_hub_isolated_and_blocks_image_upload() {
        let hub = Arc::new(AttachHub::new());
        hub.set_catalog(test_catalog());
        let _full = hub.join(99, Role::Rw, 140, 40).unwrap();
        let (ctx, _crx) = tokio::sync::mpsc::channel(8);
        let hinfo = Arc::new(HostInfo {
            name: "h".into(),
            pid: 7,
            version: "t".into(),
            caps: vec![],
            requests: None,
            hub: Some(hub.clone()),
            compose: Some(ctx),
        });
        let reg = SharedRegistry::new(4);

        // Raw scoped attach records `@scope:<session>` and preserves main applied_size.
        let (mut raw_peer, _raw_sd, raw_task) = connect(hinfo.clone(), &reg, &[]).await;
        raw_peer
            .send(&ClientMsg::Attach {
                session: "h".into(),
                role: Role::Rw,
                cols: 80,
                rows: 24,
                pane_filter: None,
                scope: None,
                window: Some("w1:ops".into()),
            })
            .await;
        raw_peer.send(&ClientMsg::Ping { n: 1 }).await;
        assert_eq!(raw_peer.recv().await.unwrap(), HostMsg::Pong { n: 1 });
        assert_eq!(reg.to_json()["clients"][0]["session"], format!("{SCOPE_SESSION_PREFIX}ops"));
        assert_eq!(hub.applied_size(), Some((140, 40)));
        assert_eq!(hub.scoped_clients(false).len(), 1);
        assert_eq!(hub.scoped_clients(false)[0].scope.pane_filter_vec(), Some(vec![20]));

        // Composed scoped attach disables image paste.
        let (mut scr_peer, _scr_sd, scr_task) = connect(hinfo, &reg, &[CAP_COMPOSE, CAP_SURFACES, CAP_IMAGE_UPLOAD, CAP_GUI_PIXELS]).await;
        scr_peer
            .send(&ClientMsg::Attach {
                session: SCREEN_SESSION.into(),
                role: Role::Rw,
                cols: 60,
                rows: 20,
                pane_filter: None,
                scope: Some(AttachScope::Session("ops".into())),
                window: None,
            })
            .await;
        scr_peer.send(&ClientMsg::Ping { n: 2 }).await;
        assert_eq!(scr_peer.recv().await.unwrap(), HostMsg::Pong { n: 2 });
        assert_eq!(hub.applied_size(), Some((140, 40)));
        assert_eq!(hub.scoped_clients(true).len(), 1);
        scr_peer
            .send(&ClientMsg::ImageChunk { id: 1, seq: 0, total: Some(1), last: true, data_b64: "AQ==".into() })
            .await;
        match scr_peer.recv().await.unwrap() {
            HostMsg::Error { code: ErrorCode::BadRequest, message } => {
                assert!(message.contains("image paste is disabled in scoped attach"), "{message}");
            }
            other => panic!("expected BadRequest error, got {other:?}"),
        }

        raw_peer.send(&ClientMsg::Detach {}).await;
        scr_peer.send(&ClientMsg::Detach {}).await;
        assert_eq!(raw_task.await.unwrap(), ConnEnd::Detached);
        assert_eq!(scr_task.await.unwrap(), ConnEnd::Detached);
    }
}
