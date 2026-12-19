//! Framed async connection to an attach host: handshake plus bounded send/receive.

use std::collections::VecDeque;
use std::io;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::time::timeout;

use crate::attach::compose::{ClientInfo, CAP_COMPOSE, SCREEN_SESSION};
use crate::attach::frame::{Direction, Frame, FrameError, FrameReader, ATTACH_PROTO_V1, ATTACH_PROTO_VERSION};
use crate::attach::limits::HANDSHAKE_TIMEOUT;
use crate::attach::msg::{ClientKind, ClientMsg, ErrorCode, HostMsg, MsgError, Role};
use crate::attach::scope::{AttachScope, SCOPE_SESSION_PREFIX};

const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
const READ_CHUNK: usize = 16 * 1024;

/// Why the link failed.
#[derive(Debug)]
pub enum LinkError {
    Io(io::Error),
    /// Peer closed the stream.
    Eof,
    Frame(FrameError),
    Msg(MsgError),
    /// Host answered `Refuse`.
    Refused(String),
    /// Host answered the handshake with `Error`.
    Host(ErrorCode, String),
    /// Anything else unexpected during the handshake.
    Handshake(String),
    /// The host does not serve composed mode (`compose`, proto 2): too old for a thin client.
    HostTooOld { proto: u16, version: String },
}

impl std::fmt::Display for LinkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "i/o error: {e}"),
            Self::Eof => write!(f, "host closed the connection"),
            Self::Frame(e) => write!(f, "{e}"),
            Self::Msg(e) => write!(f, "{e}"),
            Self::Refused(r) => write!(f, "host refused the connection: {r}"),
            Self::Host(c, m) => write!(f, "host error ({c:?}): {m}"),
            Self::Handshake(m) => write!(f, "handshake failed: {m}"),
            Self::HostTooOld { proto, version } => {
                write!(f, "host (version {version}, attach protocol {proto}) does not support the thin client; upgrade it with `bilterm daemon restart --live`")
            }
        }
    }
}

impl std::error::Error for LinkError {}

/// Facts from `HelloOk`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostInfo {
    pub proto: u16,
    pub host_name: String,
    pub host_pid: u32,
    pub host_version: String,
    pub client_id: u64,
    /// Capabilities the host granted (`HelloOk.caps`).
    pub caps: Vec<String>,
}

/// v2 composed-screen handshake parameters (the thin client): `Hello` asks for `compose`, then
/// `ClientInfo` and `Env` are sent before `Attach{session:"@screen"}`.
#[derive(Clone, Debug)]
pub struct ComposeOpts {
    pub client_name: String,
    pub info: ClientInfo,
    pub env: Vec<(String, String)>,
    /// Further capabilities to offer beside `compose` (`surfaces`, `image_upload`).
    pub extra_caps: Vec<String>,
    pub scope: Option<AttachScope>,
    pub window: Option<String>,
    pub read_only: bool,
}

pub struct Link<S> {
    stream: S,
    reader: FrameReader,
    ready: VecDeque<Frame>,
    pub info: HostInfo,
}

impl<S: AsyncRead + AsyncWrite + Unpin> Link<S> {
    /// Runs `Hello`/`HelloOk` then `Attach` (role + terminal size), all within `HANDSHAKE_TIMEOUT`.
    pub async fn connect(stream: S, role: Role, cols: u16, rows: u16) -> Result<Self, LinkError> {
        Self::connect_with(stream, role, cols, rows, None).await
    }

    /// As [`Self::connect`], requesting a scoped v1 session/pane/window view.
    pub async fn connect_scoped(
        stream: S,
        role: Role,
        cols: u16,
        rows: u16,
        scope: Option<&AttachScope>,
        window: Option<&str>,
    ) -> Result<Self, LinkError> {
        Self::connect_inner(stream, role, cols, rows, None, scope, window, HANDSHAKE_TIMEOUT).await
    }

    /// As [`Self::connect`]; with `compose` the link speaks protocol 2 and attaches to `@screen`.
    pub async fn connect_with(stream: S, role: Role, cols: u16, rows: u16, compose: Option<&ComposeOpts>) -> Result<Self, LinkError> {
        Self::connect_with_timeout(stream, role, cols, rows, compose, HANDSHAKE_TIMEOUT).await
    }

    /// As [`Self::connect_with`] with an explicit handshake deadline: a stream relayed over `ssh`
    /// (thin client `--remote`) carries connection setup and authentication inside the handshake.
    pub async fn connect_with_timeout(stream: S, role: Role, cols: u16, rows: u16, compose: Option<&ComposeOpts>, limit: Duration) -> Result<Self, LinkError> {
        Self::connect_inner(stream, role, cols, rows, compose, None, None, limit).await
    }

    #[allow(clippy::too_many_arguments)]
    async fn connect_inner(
        stream: S,
        role: Role,
        cols: u16,
        rows: u16,
        compose: Option<&ComposeOpts>,
        scope: Option<&AttachScope>,
        window: Option<&str>,
        limit: Duration,
    ) -> Result<Self, LinkError> {
        let mut raw = Self {
            stream,
            reader: FrameReader::new(Direction::HostToClient),
            ready: VecDeque::new(),
            info: HostInfo { proto: 0, host_name: String::new(), host_pid: 0, host_version: String::new(), client_id: 0, caps: Vec::new() },
        };
        match timeout(limit, raw.handshake(role, cols, rows, compose, scope, window)).await {
            Ok(Ok(())) => Ok(raw),
            Ok(Err(e)) => Err(e),
            Err(_) => Err(LinkError::Handshake("timed out".into())),
        }
    }

    async fn handshake(
        &mut self,
        role: Role,
        cols: u16,
        rows: u16,
        compose: Option<&ComposeOpts>,
        scope: Option<&AttachScope>,
        window: Option<&str>,
    ) -> Result<(), LinkError> {
        // `bilterm attach` is a v1 client; the thin client asks for v2 and the `compose` capability.
        let (proto_max, client_name, caps) = match compose {
            Some(c) => (ATTACH_PROTO_VERSION, c.client_name.clone(), std::iter::once(CAP_COMPOSE.to_string()).chain(c.extra_caps.iter().cloned()).collect()),
            None => (ATTACH_PROTO_V1, "bilterm-attach".to_string(), Vec::new()),
        };
        // A GUI thin client (PR 11 spike) says so; everything else is a terminal client.
        let client_kind = if compose.is_some_and(|c| c.info.surface == crate::attach::compose::InfoSurface::Gui) { ClientKind::Gui } else { ClientKind::Tui };
        self.send(&ClientMsg::Hello { proto_min: 1, proto_max, client_kind, client_name, caps }).await?;
        match self.recv().await? {
            HostMsg::HelloOk { proto, host_version, host_name, host_pid, client_id, caps, .. } => {
                self.info = HostInfo { proto, host_name, host_pid, host_version, client_id, caps };
            }
            HostMsg::Refuse { reason, .. } => return Err(LinkError::Refused(reason)),
            HostMsg::Error { code, message } => return Err(LinkError::Host(code, message)),
            other => return Err(LinkError::Handshake(format!("unexpected {:?}", other.msg_type()))),
        }
        let Some(c) = compose else {
            let mut session = self.info.host_name.clone();
            if let Some(s) = scope {
                match s {
                    AttachScope::Full => {}
                    AttachScope::Session(name) | AttachScope::Panes { session: Some(name), .. } => {
                        session = format!("{SCOPE_SESSION_PREFIX}{name}");
                    }
                    AttachScope::Panes { session: None, .. } => {}
                }
            }
            return self.send(&ClientMsg::Attach {
                session,
                role,
                cols,
                rows,
                pane_filter: None,
                scope: scope.cloned(),
                window: window.map(str::to_string),
            }).await;
        };
        if self.info.proto < 2 || !self.info.caps.iter().any(|x| x == CAP_COMPOSE) {
            return Err(LinkError::HostTooOld { proto: self.info.proto, version: self.info.host_version.clone() });
        }
        // `gui_pixels` (asked for and granted) carries full-size pane scenes: widen the frame cap.
        let gui = crate::attach::gui_layer::CAP_GUI_PIXELS;
        if c.extra_caps.iter().any(|x| x == gui) && self.info.caps.iter().any(|x| x == gui) {
            self.reader.set_max_payload(crate::attach::limits::SurfaceLimits::GUI.frame_bytes);
        }
        self.send(&ClientMsg::ClientInfo { info: c.info.clone() }).await?;
        if !c.env.is_empty() {
            self.send(&ClientMsg::Env { vars: c.env.clone() }).await?;
        }
        let role = if c.read_only { Role::Ro } else { role };
        self.send(&ClientMsg::Attach {
            session: SCREEN_SESSION.to_string(),
            role,
            cols,
            rows,
            pane_filter: None,
            scope: c.scope.clone(),
            window: c.window.clone(),
        }).await
    }

    /// Sends one message (bounded by a write timeout). Not cancel-safe: do not use in `select!`.
    pub async fn send(&mut self, msg: &ClientMsg) -> Result<(), LinkError> {
        let bytes = msg.encode().map_err(LinkError::Msg)?;
        match timeout(WRITE_TIMEOUT, async {
            self.stream.write_all(&bytes).await?;
            self.stream.flush().await
        })
        .await
        {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err(LinkError::Io(e)),
            Err(_) => Err(LinkError::Io(io::Error::new(io::ErrorKind::TimedOut, "write timed out"))),
        }
    }

    /// Next host message. Cancel-safe (no await between a read completing and its bytes being
    /// buffered), so it may be a `select!` branch.
    pub async fn recv(&mut self) -> Result<HostMsg, LinkError> {
        let mut buf = vec![0u8; READ_CHUNK];
        loop {
            while let Some(f) = self.ready.pop_front() {
                match HostMsg::decode(&f) {
                    Ok(m) => return Ok(m),
                    // Unknown/newer message types are skipped (forward compatibility).
                    Err(MsgError::UnknownType(_)) => continue,
                    Err(e) => return Err(LinkError::Msg(e)),
                }
            }
            let n = self.stream.read(&mut buf).await.map_err(LinkError::Io)?;
            if n == 0 {
                return Err(LinkError::Eof);
            }
            let frames = self.reader.push_all(&buf[..n]).map_err(LinkError::Frame)?;
            self.ready.extend(frames);
        }
    }
}

/// Connects to a unix attach socket and verifies the server is the same user.
#[cfg(unix)]
pub async fn connect_unix(path: &std::path::Path, role: Role, cols: u16, rows: u16) -> Result<Link<tokio::net::UnixStream>, LinkError> {
    connect_unix_with(path, role, cols, rows, None).await
}

/// [`connect_unix`] with an optional scoped session/pane/window view.
#[cfg(unix)]
pub async fn connect_unix_scoped(
    path: &std::path::Path,
    role: Role,
    cols: u16,
    rows: u16,
    scope: Option<&AttachScope>,
    window: Option<&str>,
) -> Result<Link<tokio::net::UnixStream>, LinkError> {
    let stream = connect_unix_stream(path).await?;
    Link::connect_scoped(stream, role, cols, rows, scope, window).await
}

/// [`connect_unix`] with an optional v2 composed-screen handshake.
#[cfg(unix)]
pub async fn connect_unix_with(
    path: &std::path::Path,
    role: Role,
    cols: u16,
    rows: u16,
    compose: Option<&ComposeOpts>,
) -> Result<Link<tokio::net::UnixStream>, LinkError> {
    let stream = connect_unix_stream(path).await?;
    Link::connect_with(stream, role, cols, rows, compose).await
}

/// Connects to a unix attach socket and checks the listener runs as this user (no handshake yet).
#[cfg(unix)]
pub async fn connect_unix_stream(path: &std::path::Path) -> Result<tokio::net::UnixStream, LinkError> {
    let stream = tokio::net::UnixStream::connect(path).await.map_err(LinkError::Io)?;
    let peer = stream.peer_cred().map_err(LinkError::Io)?;
    crate::secure_fs::check_peer_uid(peer.uid(), crate::secure_fs::current_euid()).map_err(LinkError::Io)?;
    Ok(stream)
}

impl<S: AsyncRead + AsyncWrite + Unpin> Link<S> {
    /// Sends raw bytes for `pane` (caller keeps each chunk within `MAX_INPUT_BYTES`).
    pub async fn send_input(&mut self, pane: crate::attach::msg::PaneId, bytes: &[u8]) -> Result<(), LinkError> {
        self.send(&ClientMsg::Input { pane, data_b64: crate::vt::codec::base64_encode(bytes) }).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::attach::frame::{encode_frame, MsgType};

    async fn host_reply(mut s: tokio::io::DuplexStream, replies: Vec<HostMsg>) {
        let mut r = FrameReader::new(Direction::ClientToHost);
        let mut b = [0u8; 1024];
        let n = s.read(&mut b).await.unwrap();
        let f = r.push_all(&b[..n]).unwrap().remove(0);
        assert_eq!(f.type_code, MsgType::Hello as u8);
        for m in replies {
            s.write_all(&m.encode().unwrap()).await.unwrap();
        }
        // Keep open until the client has read.
        let _ = s.read(&mut b).await;
    }

    fn hello_ok() -> HostMsg {
        HostMsg::HelloOk {
            proto: 1,
            host_version: "t".into(),
            host_name: "h".into(),
            host_pid: 7,
            caps: vec![],
            sessions: vec![],
            client_id: 3,
        }
    }

    #[tokio::test]
    async fn handshake_ok_then_attach_is_sent() {
        let (a, mut b) = tokio::io::duplex(8192);
        let host = tokio::spawn(async move {
            let mut r = FrameReader::new(Direction::ClientToHost);
            let mut buf = [0u8; 1024];
            let mut got = Vec::new();
            loop {
                let n = b.read(&mut buf).await.unwrap();
                got.extend(r.push_all(&buf[..n]).unwrap());
                if got.len() == 1 {
                    b.write_all(&hello_ok().encode().unwrap()).await.unwrap();
                }
                if got.len() == 2 {
                    return got;
                }
            }
        });
        let link = Link::connect(a, Role::Ro, 80, 23).await.unwrap();
        assert_eq!(link.info.client_id, 3);
        let frames = host.await.unwrap();
        match ClientMsg::decode(&frames[1]).unwrap() {
            ClientMsg::Attach { role, cols, rows, session, .. } => assert_eq!((role, cols, rows, session.as_str()), (Role::Ro, 80, 23, "h")),
            m => panic!("{m:?}"),
        }
    }

    #[tokio::test]
    async fn refuse_and_error_are_surfaced() {
        let (a, b) = tokio::io::duplex(8192);
        tokio::spawn(host_reply(
            b,
            vec![HostMsg::Refuse { reason: "full".into(), host_proto_min: 1, host_proto_max: 1 }],
        ));
        assert!(matches!(Link::connect(a, Role::Rw, 80, 24).await, Err(LinkError::Refused(r)) if r == "full"));
        let (a, b) = tokio::io::duplex(8192);
        tokio::spawn(host_reply(b, vec![HostMsg::Error { code: ErrorCode::BadRequest, message: "x".into() }]));
        assert!(matches!(Link::connect(a, Role::Rw, 80, 24).await, Err(LinkError::Host(ErrorCode::BadRequest, _))));
    }

    #[tokio::test]
    async fn eof_and_garbage_and_unknown_types() {
        let (a, b) = tokio::io::duplex(8192);
        drop(b);
        assert!(Link::connect(a, Role::Rw, 80, 24).await.is_err());

        let (a, mut b) = tokio::io::duplex(8192);
        // Unknown host->client type 0xfe is skipped, then a Pong arrives.
        let mut bytes = encode_frame(0xfe, 0, b"{}", Direction::HostToClient).unwrap();
        bytes.extend(HostMsg::Pong { n: 9 }.encode().unwrap());
        b.write_all(&bytes).await.unwrap();
        let mut l = Link { stream: a, reader: FrameReader::new(Direction::HostToClient), ready: VecDeque::new(), info: HostInfo { proto: 1, host_name: String::new(), host_pid: 0, host_version: String::new(), client_id: 1, caps: Vec::new() } };
        assert_eq!(l.recv().await.unwrap(), HostMsg::Pong { n: 9 });
        b.write_all(b"GARBAGEGARBAGE").await.unwrap();
        assert!(matches!(l.recv().await, Err(LinkError::Frame(_))));
    }

    fn compose_opts() -> ComposeOpts {
        ComposeOpts {
            client_name: "bilterm-thin".into(),
            info: crate::attach::compose::ClientInfo {
                os: crate::attach::compose::InfoOs::Linux,
                surface: crate::attach::compose::InfoSurface::Tui,
                kitty_kb: false,
                inside_tmux: false,
                cell_px_w: 8,
                cell_px_h: 16,
                color_depth: crate::attach::compose::ColorDepth::Truecolor,
                graphics: vec![], browsers: vec![],
            },
            env: vec![("DISPLAY".into(), ":0".into())],
            extra_caps: vec![],
            scope: None,
            window: None,
            read_only: false,
        }
    }

    fn v2_hello_ok(proto: u16, caps: &[&str]) -> HostMsg {
        HostMsg::HelloOk { proto, host_version: "t".into(), host_name: "main".into(), host_pid: 7, caps: caps.iter().map(|c| c.to_string()).collect(), sessions: vec![], client_id: 3 }
    }

    #[tokio::test]
    async fn v2_handshake_sends_info_env_then_attaches_to_the_screen() {
        let (a, mut b) = tokio::io::duplex(8192);
        let host = tokio::spawn(async move {
            let mut r = FrameReader::new(Direction::ClientToHost);
            let mut buf = [0u8; 4096];
            let mut got = Vec::new();
            loop {
                let n = b.read(&mut buf).await.unwrap();
                got.extend(r.push_all(&buf[..n]).unwrap());
                if got.len() == 1 {
                    b.write_all(&v2_hello_ok(2, &["compose"]).encode().unwrap()).await.unwrap();
                }
                if got.len() == 4 {
                    return got;
                }
            }
        });
        let opts = compose_opts();
        let link = Link::connect_with(a, Role::Rw, 100, 30, Some(&opts)).await.unwrap();
        assert_eq!((link.info.proto, link.info.caps.clone()), (2, vec!["compose".to_string()]));
        let frames = host.await.unwrap();
        match ClientMsg::decode(&frames[0]).unwrap() {
            ClientMsg::Hello { proto_min, proto_max, caps, client_name, .. } => {
                assert_eq!((proto_min, proto_max, client_name.as_str()), (1, 2, "bilterm-thin"));
                assert_eq!(caps, vec!["compose".to_string()]);
            }
            m => panic!("{m:?}"),
        }
        assert!(matches!(ClientMsg::decode(&frames[1]).unwrap(), ClientMsg::ClientInfo { .. }));
        assert!(matches!(ClientMsg::decode(&frames[2]).unwrap(), ClientMsg::Env { vars } if vars == vec![("DISPLAY".to_string(), ":0".to_string())]));
        match ClientMsg::decode(&frames[3]).unwrap() {
            ClientMsg::Attach { session, role, cols, rows, .. } => assert_eq!((session.as_str(), role, cols, rows), ("@screen", Role::Rw, 100, 30)),
            m => panic!("{m:?}"),
        }
    }

    #[tokio::test]
    async fn an_old_host_is_reported_as_too_old_and_nothing_is_attached() {
        for reply in [v2_hello_ok(1, &[]), v2_hello_ok(2, &[])] {
            let (a, b) = tokio::io::duplex(8192);
            tokio::spawn(host_reply(b, vec![reply]));
            let opts = compose_opts();
            match Link::connect_with(a, Role::Rw, 80, 24, Some(&opts)).await {
                Err(LinkError::HostTooOld { version, .. }) => assert_eq!(version, "t"),
                other => panic!("{:?}", other.err()),
            }
        }
    }

    #[tokio::test]
    async fn v1_and_v2_handshake_forward_scope_and_window() {
        use crate::attach::scope::AttachScope;
        let (a, mut b) = tokio::io::duplex(8192);
        let host = tokio::spawn(async move {
            let mut r = FrameReader::new(Direction::ClientToHost);
            let mut buf = [0u8; 4096];
            let mut got = Vec::new();
            loop {
                let n = b.read(&mut buf).await.unwrap();
                got.extend(r.push_all(&buf[..n]).unwrap());
                if got.len() == 1 {
                    b.write_all(&v2_hello_ok(2, &["compose"]).encode().unwrap()).await.unwrap();
                }
                if got.len() == 4 {
                    return got;
                }
            }
        });
        let mut opts = compose_opts();
        opts.scope = Some(AttachScope::Panes { session: Some("parked-s".into()), panes: vec![2] });
        let _ = Link::connect_with(a, Role::Rw, 100, 30, Some(&opts)).await.unwrap();
        let frames = host.await.unwrap();
        match ClientMsg::decode(&frames[3]).unwrap() {
            ClientMsg::Attach { session, scope, window, .. } => {
                assert_eq!(session, "@screen");
                assert_eq!(scope, Some(AttachScope::Panes { session: Some("parked-s".into()), panes: vec![2] }));
                assert_eq!(window, None);
            }
            m => panic!("{m:?}"),
        }

        let (a, mut b) = tokio::io::duplex(8192);
        let host = tokio::spawn(async move {
            let mut r = FrameReader::new(Direction::ClientToHost);
            let mut buf = [0u8; 4096];
            let mut got = Vec::new();
            loop {
                let n = b.read(&mut buf).await.unwrap();
                got.extend(r.push_all(&buf[..n]).unwrap());
                if got.len() == 1 {
                    b.write_all(&hello_ok().encode().unwrap()).await.unwrap();
                }
                if got.len() == 2 {
                    return got;
                }
            }
        });
        let sc = AttachScope::Panes { session: Some("ops".into()), panes: vec![2, 5] };
        let _ = Link::connect_scoped(a, Role::Ro, 80, 24, Some(&sc), None).await.unwrap();
        let frames = host.await.unwrap();
        match ClientMsg::decode(&frames[1]).unwrap() {
            ClientMsg::Attach { session, role, pane_filter, scope, window, .. } => {
                assert_eq!(session, "@scope:ops");
                assert_eq!(role, Role::Ro);
                assert_eq!(pane_filter, None);
                assert_eq!(scope, Some(sc.clone()));
                assert_eq!(window, None);

                let mut sessions = std::collections::BTreeMap::new();
                sessions.insert(
                    "ops".into(),
                    crate::attach::scope::SessionCatalog {
                        name: "ops".into(),
                        active: false,
                        panes: vec![2, 5, 9],
                        window_order: vec![2, 5, 9],
                    },
                );
                let cat = crate::attach::scope::ScopeCatalog { active_session: "ops".into(), sessions };
                let resolved = crate::attach::scope::resolve_attach_scope(
                    &session,
                    pane_filter.as_deref(),
                    scope.as_ref(),
                    window.as_deref(),
                    "h",
                    &cat,
                )
                .unwrap()
                .unwrap();
                assert_eq!(resolved.session, "ops");
                assert_eq!(resolved.pane_filter_vec(), Some(vec![2, 5]));
            }
            m => panic!("{m:?}"),
        }
    }

    #[tokio::test]
    async fn v2_compose_opts_read_only_sends_role_ro() {
        let (a, mut b) = tokio::io::duplex(8192);
        let host = tokio::spawn(async move {
            let mut r = FrameReader::new(Direction::ClientToHost);
            let mut buf = [0u8; 4096];
            let mut got = Vec::new();
            loop {
                let n = b.read(&mut buf).await.unwrap();
                got.extend(r.push_all(&buf[..n]).unwrap());
                if got.len() == 1 {
                    b.write_all(&v2_hello_ok(2, &["compose"]).encode().unwrap()).await.unwrap();
                }
                if got.len() == 4 {
                    return got;
                }
            }
        });
        let mut opts = compose_opts();
        opts.read_only = true;
        let _ = Link::connect_with(a, Role::Rw, 100, 30, Some(&opts)).await.unwrap();
        let frames = host.await.unwrap();
        match ClientMsg::decode(&frames[3]).unwrap() {
            ClientMsg::Attach { role, .. } => assert_eq!(role, Role::Ro),
            m => panic!("{m:?}"),
        }
    }
}
