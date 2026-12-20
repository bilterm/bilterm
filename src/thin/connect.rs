//! Opens thin-client links over the chosen [`Transport`](super::transport::Transport): the local
//! host socket, a named socket, or the stdin/stdout of a spawned remote command (`ssh ... bilterm
//! attach-proxy`). Every link is a boxed byte stream, so the session code is transport-blind.

use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite};

pub use super::relay::{spawn_relay, ChildStream, StderrTail};
use super::transport::{remote_argv, RemoteOpts, Transport, REMOTE_COMMAND_ENV};
use crate::attach::client::link::{connect_unix_stream, ComposeOpts, Link, LinkError};
use crate::attach::limits::HANDSHAKE_TIMEOUT;
use crate::attach::msg::Role;

/// Any duplex byte stream a [`Link`] can run over.
pub trait Duplex: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send + ?Sized> Duplex for T {}

pub type BoxStream = Box<dyn Duplex>;
pub type ThinLink = Link<BoxStream>;

/// First remote handshake: ssh may still be asking for a passphrase or a host-key confirmation.
const REMOTE_FIRST_HANDSHAKE: Duration = Duration::from_secs(120);
/// Reconnects run in `BatchMode`: no prompts, so connection setup is all that can take time.
const REMOTE_HANDSHAKE: Duration = Duration::from_secs(30);
enum Kind {
    Local { runtime_dir: PathBuf, name: String, sock: PathBuf },
    Socket(PathBuf),
    Remote { dest: String, template: Option<String>, opts: RemoteOpts, tail: Mutex<Option<Arc<StderrTail>>> },
}

/// How to (re)open the link for one launch.
pub struct Connector {
    kind: Kind,
}

impl Connector {
    pub fn local(runtime_dir: PathBuf, name: String, sock: PathBuf) -> Self {
        Self { kind: Kind::Local { runtime_dir, name, sock } }
    }

    /// For [`Transport::Socket`] / [`Transport::Remote`]; `None` for `Local` (see [`Self::local`]).
    pub fn for_transport(t: &Transport, opts: RemoteOpts) -> Option<Self> {
        let kind = match t {
            Transport::Local => return None,
            Transport::Socket(p) => Kind::Socket(p.clone()),
            Transport::Remote(d) => Kind::Remote { dest: d.clone(), template: std::env::var(REMOTE_COMMAND_ENV).ok(), opts, tail: Mutex::new(None) },
        };
        Some(Self { kind })
    }

    /// Runtime dir and name of a local host (the only kind this client may upgrade live).
    pub fn local_host(&self) -> Option<(&std::path::Path, &str)> {
        match &self.kind {
            Kind::Local { runtime_dir, name, .. } => Some((runtime_dir.as_path(), name.as_str())),
            _ => None,
        }
    }

    pub fn is_remote(&self) -> bool {
        matches!(self.kind, Kind::Remote { .. })
    }

    /// Role requested from the attach host based on [`ComposeOpts::read_only`].
    pub fn role_for(opts: &ComposeOpts) -> Role {
        if opts.read_only { Role::Ro } else { Role::Rw }
    }

    /// Opens one link (`first`: the launch's initial connect, made before raw mode, so `ssh` may prompt).
    pub async fn connect(&self, cols: u16, rows: u16, opts: &ComposeOpts, first: bool) -> Result<ThinLink, LinkError> {
        let role = Self::role_for(opts);
        match &self.kind {
            Kind::Local { sock, .. } | Kind::Socket(sock) => {
                let s: BoxStream = Box::new(connect_unix_stream(sock).await?);
                Link::connect_with_timeout(s, role, cols, rows, Some(opts), HANDSHAKE_TIMEOUT).await
            }
            Kind::Remote { dest, template, opts: ropts, tail } => {
                let argv = remote_argv(dest, template.as_deref(), !first, ropts).map_err(|e| LinkError::Io(io::Error::new(io::ErrorKind::InvalidInput, e)))?;
                let (stream, t) = spawn_relay(&argv).map_err(LinkError::Io)?;
                *tail.lock().unwrap_or_else(|e| e.into_inner()) = Some(t);
                let limit = if first { REMOTE_FIRST_HANDSHAKE } else { REMOTE_HANDSHAKE };
                Link::connect_with_timeout(Box::new(stream) as BoxStream, role, cols, rows, Some(opts), limit).await
            }
        }
    }

    /// What the remote command last said on stderr (waits briefly for it to finish writing).
    pub async fn diagnostics(&self) -> Option<String> {
        let Kind::Remote { tail, .. } = &self.kind else { return None };
        let t = tail.lock().unwrap_or_else(|e| e.into_inner()).clone()?;
        t.settled().await
    }

    /// `why` plus the remote command's stderr, when there is any.
    pub async fn explain(&self, why: &str) -> String {
        match self.diagnostics().await {
            Some(d) => format!("{why}: {d}"),
            None => why.to_string(),
        }
    }

    /// Who we talk to, for messages: `the host 'main'`, `the host at PATH`, `host main on HOST`.
    pub fn label(&self) -> String {
        match &self.kind {
            Kind::Local { name, .. } => format!("the host '{name}'"),
            Kind::Socket(p) => format!("the host at {}", p.display()),
            Kind::Remote { dest, .. } => format!("host {} on {dest}", super::ensure::HOST_NAME),
        }
    }

    /// The line shown over the last frame while reconnecting.
    pub fn reconnect_text(&self, why: &str) -> String {
        match &self.kind {
            Kind::Local { .. } => format!("host unavailable ({why}); reconnecting... Ctrl-C to quit"),
            Kind::Socket(p) => format!("host at {} unavailable ({why}); reconnecting... Ctrl-C to quit", p.display()),
            Kind::Remote { dest, .. } => format!("connection to {dest} lost ({why}); reconnecting... Ctrl-C to quit"),
        }
    }

    /// A notice for the first frame: remote sessions say where the workspace lives.
    pub fn attached_notice(&self) -> Option<String> {
        self.is_remote().then(|| format!("attached to {}", self.label()))
    }

    /// Whether the host may still come back. Only a local host can be checked (its supervisor
    /// state is in our runtime dir); a socket or remote host gets the whole reconnect window.
    pub fn host_may_return(&self) -> bool {
        match &self.kind {
            Kind::Local { runtime_dir, name, .. } => super::ensure::host_may_return(runtime_dir, name),
            _ => true,
        }
    }

    /// Whether [`Self::host_may_return`] really knows (a local host's supervisor state).
    pub fn checks_host(&self) -> bool {
        matches!(self.kind, Kind::Local { .. })
    }

    /// The message for a local host that will not come back.
    pub fn gone_message(&self) -> String {
        match &self.kind {
            Kind::Local { runtime_dir, name, .. } if super::ensure::host_crash_looped(runtime_dir, name) => {
                format!("the host crashed repeatedly and was NOT restarted (crash-loop breaker); run `bilterm daemon start {name}` to try again")
            }
            _ => "the host is no longer running".to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_and_reconnect_text_name_the_remote() {
        let r = Connector::for_transport(&Transport::Remote("u@box".into()), RemoteOpts::default()).unwrap();
        assert_eq!(r.label(), "host main on u@box");
        assert!(r.reconnect_text("eof").starts_with("connection to u@box lost (eof); reconnecting"));
        assert_eq!(r.attached_notice().as_deref(), Some("attached to host main on u@box"));
        assert!(r.host_may_return());
        let s = Connector::for_transport(&Transport::Socket("/s.sock".into()), RemoteOpts::default()).unwrap();
        assert!(s.attached_notice().is_none() && s.label().contains("/s.sock"));
        assert!(Connector::for_transport(&Transport::Local, RemoteOpts::default()).is_none());
        let l = Connector::local("/nonexistent-rt".into(), "main".into(), "/x".into());
        assert_eq!(l.reconnect_text("x"), "host unavailable (x); reconnecting... Ctrl-C to quit");
    }

    #[test]
    fn connector_role_for_respects_read_only() {
        let mut opts = ComposeOpts {
            client_name: "bilterm-thin".into(),
            info: crate::thin::term::client_info(),
            env: vec![],
            extra_caps: vec![],
            scope: None,
            window: None,
            read_only: false,
        };
        assert_eq!(Connector::role_for(&opts), Role::Rw);
        opts.read_only = true;
        assert_eq!(Connector::role_for(&opts), Role::Ro);
    }
}
