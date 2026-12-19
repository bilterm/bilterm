//! Attach message types (plan section 3.4) and their JSON payload codec.
//!
//! Payloads are `{"t":"<snake_case type>", ...}`. The header `msg_type` must agree with the `t`
//! tag. Unknown fields are ignored (forward compatibility). Grid-shaped bodies (`Layout`,
//! `Snapshot`, `Delta`, `Scrollback`) keep only their routing fields typed here and carry the rest
//! as opaque JSON; T-A4 introduces the `WireGrid` mirror types.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::compose::{validate_env, ClientEvent, ClientInfo as ClientInfoBody};
use super::frame::{encode_frame, Direction, Frame, FrameError, MsgType};
use super::limits::{self, *};

pub type PaneId = usize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClientKind {
    Tui,
    Gui,
    Ctl,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Rw,
    Ro,
}

/// Wire error codes (never free-form). Unknown codes from a newer peer decode as `Unknown`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    FrameTooLarge,
    UnknownMessage,
    ReadOnly,
    BadRequest,
    UnsupportedVersion,
    RateLimited,
    LimitExceeded,
    Internal,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ByeReason {
    HostShutdown,
    Kicked,
    LaggedResyncFailed,
    IdleTimeout,
    /// v2 (`compose`): the client's own input asked to quit (`:quit`, Ctrl-quit): detach it; the host and every terminal keep running.
    ClientQuit,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInfo {
    pub name: String,
    pub panes: u32,
}

/// Client -> host messages.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ClientMsg {
    Hello { proto_min: u16, proto_max: u16, client_kind: ClientKind, client_name: String, #[serde(default)] caps: Vec<String> },
    Attach {
        session: String,
        role: Role,
        cols: u16,
        rows: u16,
        #[serde(default)]
        pane_filter: Option<Vec<PaneId>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scope: Option<super::scope::AttachScope>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        window: Option<String>,
    },
    Detach {},
    Input { pane: PaneId, data_b64: String },
    /// Colon-command text (`":split h"`); parsed host-side, never a serialized `Action`.
    Act { cmd: String },
    Resize { cols: u16, rows: u16, #[serde(default)] pixel_w: Option<u32>, #[serde(default)] pixel_h: Option<u32> },
    Ack { pane: PaneId, seq: u64 },
    Ping { n: u64 },
    ClipboardReply { req_id: u64, #[serde(default)] data_b64: Option<String>, #[serde(default)] denied: bool },
    /// v2 (`compose`): one input event for the composed screen. `rw` clients only.
    Event { ev: ClientEvent },
    /// v2 (`compose`): terminal/window facts; allowed before `Attach`.
    ClientInfo { info: ClientInfoBody },
    /// v2 (`compose`): allowlisted environment for panes spawned on this client's behalf.
    Env { vars: Vec<(String, String)> },
    /// v2 (`image_upload`): one chunk of a client-captured clipboard image. The first chunk
    /// (`seq` 0) declares `total` bytes; the last sets `last`. `rw` clients only.
    ImageChunk { id: u64, seq: u32, #[serde(default)] total: Option<u64>, #[serde(default)] last: bool, data_b64: String },
}

/// Host -> client messages.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum HostMsg {
    HelloOk { proto: u16, host_version: String, host_name: String, host_pid: u32, #[serde(default)] caps: Vec<String>, #[serde(default)] sessions: Vec<SessionInfo>, client_id: u64 },
    Refuse { reason: String, host_proto_min: u16, host_proto_max: u16 },
    Layout { #[serde(flatten)] body: Map<String, Value> },
    Snapshot { pane: PaneId, seq: u64, #[serde(rename = "gen")] generation: u64, #[serde(flatten)] body: Map<String, Value> },
    Delta { pane: PaneId, base_gen: u64, #[serde(rename = "gen")] generation: u64, seq: u64, #[serde(flatten)] body: Map<String, Value> },
    Scrollback { pane: PaneId, from: u64, #[serde(flatten)] body: Map<String, Value> },
    Bell { pane: PaneId },
    Title { pane: PaneId, title: String },
    Exit { pane: PaneId, #[serde(default)] status: Option<i32> },
    ClipboardSet { pane: PaneId, data_b64: String, kind: String },
    Resized { cols: u16, rows: u16, #[serde(default)] owner_client: Option<u64> },
    Error { code: ErrorCode, message: String },
    Pong { n: u64 },
    Bye { reason: ByeReason },
    /// v2 (`surfaces`): the pixel placements on the composed screen (the complete current set;
    /// an item without `data_b64` reuses the pixels the client holds for that id).
    Surfaces { screen_cols: u16, screen_rows: u16, items: Vec<super::sideband::SurfaceItem> },
    /// v2 (`open_url`): the user clicked `url` (optionally choosing browser id `browser` from the
    /// client's own `ClientInfo.browsers`); the client validates it again and opens it locally.
    OpenUrl { url: String, #[serde(default)] browser: Option<String> },
    /// v2 (`gui_pixels`, GUI clients only): overlay rects (pane pixels under them are hidden per
    /// cell) and smooth-scroll hints over the composed screen. The complete current layer.
    GuiLayer {
        screen_cols: u16,
        screen_rows: u16,
        #[serde(default)]
        overlays: Vec<super::gui_layer::CellRect>,
        #[serde(default)]
        scroll: Vec<super::gui_layer::ScrollHint>,
    },
    /// v2 (`font_notice`): `:font` / `:fontsize` changed at the host; the client applies it to its
    /// own window (decision 4 of the GUI spike: client-local font).
    FontNotice { family: String, size_pt: u16, scale_pct: u16 },
}

/// Why a payload could not be turned into (or from) a message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MsgError {
    Frame(FrameError),
    /// Frame type is unknown for this direction (answer `unknown_message`, skip, continue).
    UnknownType(u8),
    /// Header type and JSON `t` tag disagree.
    TypeMismatch,
    /// Binary/compressed payloads are not supported in v1.
    BinaryUnsupported,
    Json(String),
    /// A field exceeded a cap in `limits` (what, detail).
    Invalid(&'static str),
}

impl MsgError {
    /// Wire code for the best-effort `Error` reply.
    pub fn code(&self) -> ErrorCode {
        match self {
            Self::Frame(FrameError::TooLarge { .. }) => ErrorCode::FrameTooLarge,
            Self::Frame(FrameError::UnsupportedVersion(_)) => ErrorCode::UnsupportedVersion,
            Self::UnknownType(_) => ErrorCode::UnknownMessage,
            Self::Invalid(_) => ErrorCode::LimitExceeded,
            _ => ErrorCode::BadRequest,
        }
    }
}

impl std::fmt::Display for MsgError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Frame(e) => write!(f, "{e}"),
            Self::UnknownType(t) => write!(f, "unknown attach message type {t:#04x}"),
            Self::TypeMismatch => write!(f, "attach message type does not match payload tag"),
            Self::BinaryUnsupported => write!(f, "binary attach payloads are not supported in v1"),
            Self::Json(e) => write!(f, "invalid attach payload: {e}"),
            Self::Invalid(w) => write!(f, "attach field out of bounds: {w}"),
        }
    }
}

impl std::error::Error for MsgError {}

impl From<FrameError> for MsgError {
    fn from(e: FrameError) -> Self {
        Self::Frame(e)
    }
}

impl ClientMsg {
    pub fn msg_type(&self) -> MsgType {
        match self {
            Self::Hello { .. } => MsgType::Hello,
            Self::Attach { .. } => MsgType::Attach,
            Self::Detach {} => MsgType::Detach,
            Self::Input { .. } => MsgType::Input,
            Self::Act { .. } => MsgType::Act,
            Self::Resize { .. } => MsgType::Resize,
            Self::Ack { .. } => MsgType::Ack,
            Self::Ping { .. } => MsgType::Ping,
            Self::ClipboardReply { .. } => MsgType::ClipboardReply,
            Self::Event { .. } => MsgType::Event,
            Self::ClientInfo { .. } => MsgType::ClientInfo,
            Self::Env { .. } => MsgType::Env,
            Self::ImageChunk { .. } => MsgType::ImageChunk,
        }
    }

    /// Bounds-checks every untrusted field. Run on every decoded client message.
    pub fn validate(&self) -> Result<(), MsgError> {
        let s = |v: &str, what| if v.len() > MAX_HELLO_STRING_BYTES { Err(MsgError::Invalid(what)) } else { Ok(()) };
        match self {
            Self::Hello { client_name, caps, .. } => {
                s(client_name, "client_name")?;
                if caps.len() > MAX_HELLO_CAPS {
                    return Err(MsgError::Invalid("caps count"));
                }
                caps.iter().try_for_each(|c| s(c, "cap"))
            }
            Self::Attach { session, cols, rows, pane_filter, scope, window, .. } => {
                s(session, "session")?;
                limits::validate_dims(*cols, *rows).map_err(|_| MsgError::Invalid("attach size"))?;
                if pane_filter.as_ref().is_some_and(|p| p.len() > MAX_PANE_FILTER) {
                    return Err(MsgError::Invalid("pane_filter"));
                }
                if let Some(sc) = scope {
                    super::scope::validate_scope_field(sc).map_err(MsgError::Invalid)?;
                }
                if let Some(w) = window {
                    super::scope::parse_window_coord(w).map_err(|_| MsgError::Invalid("window"))?;
                }
                Ok(())
            }
            Self::Input { data_b64, .. } => {
                if data_b64.len() > MAX_INPUT_B64_LEN { Err(MsgError::Invalid("input")) } else { Ok(()) }
            }
            Self::Act { cmd } => {
                if cmd.len() > MAX_ACT_CMD_BYTES { Err(MsgError::Invalid("act cmd")) } else { Ok(()) }
            }
            Self::Resize { cols, rows, pixel_w, pixel_h } => {
                limits::validate_dims(*cols, *rows).map_err(|_| MsgError::Invalid("resize size"))?;
                if pixel_w.is_some_and(|p| p > MAX_ATTACH_PIXELS) || pixel_h.is_some_and(|p| p > MAX_ATTACH_PIXELS) {
                    return Err(MsgError::Invalid("pixel size"));
                }
                Ok(())
            }
            Self::ClipboardReply { data_b64, .. } => {
                if data_b64.as_ref().is_some_and(|d| d.len() > MAX_CLIENT_FRAME_BYTES) {
                    Err(MsgError::Invalid("clipboard"))
                } else {
                    Ok(())
                }
            }
            Self::Event { ev } => ev.validate(),
            Self::ClientInfo { info } => info.validate(),
            Self::Env { vars } => validate_env(vars),
            Self::ImageChunk { total, data_b64, .. } => {
                if data_b64.len() > MAX_IMAGE_CHUNK_B64_LEN || total.is_some_and(|t| t > MAX_IMAGE_UPLOAD_CEILING) {
                    Err(MsgError::Invalid("image chunk"))
                } else {
                    Ok(())
                }
            }
            Self::Detach {} | Self::Ack { .. } | Self::Ping { .. } => Ok(()),
        }
    }

    /// Encodes to a complete frame (client -> host cap enforced).
    pub fn encode(&self) -> Result<Vec<u8>, MsgError> {
        let payload = serde_json::to_vec(self).map_err(|e| MsgError::Json(e.to_string()))?;
        Ok(encode_frame(self.msg_type() as u8, 0, &payload, Direction::ClientToHost)?)
    }

    /// Decodes and validates a client -> host frame.
    pub fn decode(frame: &Frame) -> Result<Self, MsgError> {
        let ty = frame.msg_type(Direction::ClientToHost).ok_or(MsgError::UnknownType(frame.type_code))?;
        if frame.proto_version < ty.min_proto() {
            return Err(MsgError::UnknownType(frame.type_code)); // a v2 message under a v1 header
        }
        let msg: Self = parse_payload(frame)?;
        if msg.msg_type() != ty {
            return Err(MsgError::TypeMismatch);
        }
        msg.validate()?;
        Ok(msg)
    }
}

impl HostMsg {
    pub fn msg_type(&self) -> MsgType {
        match self {
            Self::HelloOk { .. } => MsgType::HelloOk,
            Self::Refuse { .. } => MsgType::Refuse,
            Self::Layout { .. } => MsgType::Layout,
            Self::Snapshot { .. } => MsgType::Snapshot,
            Self::Delta { .. } => MsgType::Delta,
            Self::Scrollback { .. } => MsgType::Scrollback,
            Self::Bell { .. } => MsgType::Bell,
            Self::Title { .. } => MsgType::Title,
            Self::Exit { .. } => MsgType::Exit,
            Self::ClipboardSet { .. } => MsgType::ClipboardSet,
            Self::Resized { .. } => MsgType::Resized,
            Self::Error { .. } => MsgType::Error,
            Self::Pong { .. } => MsgType::Pong,
            Self::Bye { .. } => MsgType::Bye,
            Self::Surfaces { .. } => MsgType::Surfaces,
            Self::OpenUrl { .. } => MsgType::OpenUrl,
            Self::GuiLayer { .. } => MsgType::GuiLayer,
            Self::FontNotice { .. } => MsgType::FontNotice,
        }
    }

    /// Encodes to a complete frame; fails with `FrameTooLarge` above the 4 MiB cap.
    pub fn encode(&self) -> Result<Vec<u8>, MsgError> {
        self.encode_with_max(Direction::HostToClient.max_payload())
    }

    /// As [`HostMsg::encode`] with the connection's frame cap (`SurfaceLimits::frame_bytes`).
    pub fn encode_with_max(&self, max_payload: usize) -> Result<Vec<u8>, MsgError> {
        let payload = serde_json::to_vec(self).map_err(|e| MsgError::Json(e.to_string()))?;
        Ok(super::frame::encode_frame_with_max(self.msg_type() as u8, 0, &payload, max_payload)?)
    }

    pub fn decode(frame: &Frame) -> Result<Self, MsgError> {
        let ty = frame.msg_type(Direction::HostToClient).ok_or(MsgError::UnknownType(frame.type_code))?;
        if frame.proto_version < ty.min_proto() {
            return Err(MsgError::UnknownType(frame.type_code));
        }
        let msg: Self = parse_payload(frame)?;
        if msg.msg_type() != ty {
            return Err(MsgError::TypeMismatch);
        }
        Ok(msg)
    }
}

fn parse_payload<T: serde::de::DeserializeOwned>(frame: &Frame) -> Result<T, MsgError> {
    if frame.flags != 0 {
        return Err(MsgError::BinaryUnsupported);
    }
    serde_json::from_slice(&frame.payload).map_err(|e| MsgError::Json(e.to_string()))
}
