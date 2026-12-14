//! Opens thin-client links over the chosen [`Transport`](super::transport::Transport): the local
//! host socket, a named socket, or the stdin/stdout of a spawned remote command (`ssh ... bilterm
//! attach-proxy`). Every link is a boxed byte stream, so the session code is transport-blind.

use std::collections::VecDeque;
use std::io;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, ReadBuf};
use tokio::process::{Child, ChildStdin, ChildStdout};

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
/// Remote stderr lines kept for the error shown when the link fails.
const TAIL_LINES: usize = 6;
const TAIL_LINE_MAX: usize = 240;
/// How long to wait for the child's stderr to be drained before reporting a failure.
const TAIL_SETTLE: Duration = Duration::from_millis(400);

/// The last few lines a remote command wrote to stderr (sanitized, bounded).
#[derive(Default)]
pub struct StderrTail {
    lines: Mutex<VecDeque<String>>,
    done: AtomicBool,
}

impl StderrTail {
    /// Adds one raw line: control characters (terminal escapes from the far side) are dropped.
    pub fn push(&self, raw: &[u8]) {
        let text: String = String::from_utf8_lossy(raw).chars().filter(|c| !c.is_control()).take(TAIL_LINE_MAX).collect();
        let text = text.trim().to_string();
        if text.is_empty() {
            return;
        }
        let mut l = self.lines.lock().unwrap_or_else(|e| e.into_inner());
        if l.len() == TAIL_LINES {
            l.pop_front();
        }
        l.push_back(text);
    }

    /// The kept lines joined with ` | `; `None` when the command said nothing.
    pub fn text(&self) -> Option<String> {
        let l = self.lines.lock().unwrap_or_else(|e| e.into_inner());
        (!l.is_empty()).then(|| l.iter().cloned().collect::<Vec<_>>().join(" | "))
    }

    async fn settled(&self) -> Option<String> {
        let end = Instant::now() + TAIL_SETTLE;
        while !self.done.load(Ordering::Acquire) && Instant::now() < end {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        self.text()
    }
}

async fn drain_stderr(mut err: tokio::process::ChildStderr, tail: Arc<StderrTail>) {
    let mut buf = [0u8; 4096];
    let mut line: Vec<u8> = Vec::new();
    while let Ok(n) = err.read(&mut buf).await {
        if n == 0 {
            break;
        }
        for &b in &buf[..n] {
            if b == b'\n' {
                tail.push(&line);
                line.clear();
            } else if line.len() < TAIL_LINE_MAX * 4 {
                line.push(b);
            }
        }
    }
    tail.push(&line);
    tail.done.store(true, Ordering::Release);
}

/// A spawned command's stdout (read) and stdin (write) as one stream. Dropping it kills the
/// child (our own `ssh`), which ends the remote proxy; the remote host keeps running.
pub struct ChildStream {
    out: ChildStdout,
    inp: ChildStdin,
    _child: Child,
}

impl AsyncRead for ChildStream {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.out).poll_read(cx, buf)
    }
}

impl AsyncWrite for ChildStream {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inp).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inp).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inp).poll_shutdown(cx)
    }
}

/// Spawns `argv` (no shell) with piped stdio; stderr is drained into the returned tail.
pub fn spawn_relay(argv: &[String]) -> io::Result<(ChildStream, Arc<StderrTail>)> {
    let (prog, rest) = argv.split_first().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "empty remote command"))?;
    let mut child = tokio::process::Command::new(prog)
        .args(rest)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| io::Error::new(e.kind(), format!("cannot run `{prog}`: {e}")))?;
    let (Some(out), Some(inp), Some(err)) = (child.stdout.take(), child.stdin.take(), child.stderr.take()) else {
        return Err(io::Error::other("remote command has no stdio pipes"));
    };
    let tail = Arc::new(StderrTail::default());
    tokio::spawn(drain_stderr(err, tail.clone()));
    Ok((ChildStream { out, inp, _child: child }, tail))
}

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

    /// Opens one link (`first`: the launch's initial connect, made before raw mode, so `ssh` may prompt).
    pub async fn connect(&self, cols: u16, rows: u16, opts: &ComposeOpts, first: bool) -> Result<ThinLink, LinkError> {
        match &self.kind {
            Kind::Local { sock, .. } | Kind::Socket(sock) => {
                let s: BoxStream = Box::new(connect_unix_stream(sock).await?);
                Link::connect_with_timeout(s, Role::Rw, cols, rows, Some(opts), HANDSHAKE_TIMEOUT).await
            }
            Kind::Remote { dest, template, opts: ropts, tail } => {
                let argv = remote_argv(dest, template.as_deref(), !first, ropts).map_err(|e| LinkError::Io(io::Error::new(io::ErrorKind::InvalidInput, e)))?;
                let (stream, t) = spawn_relay(&argv).map_err(LinkError::Io)?;
                *tail.lock().unwrap_or_else(|e| e.into_inner()) = Some(t);
                let limit = if first { REMOTE_FIRST_HANDSHAKE } else { REMOTE_HANDSHAKE };
                Link::connect_with_timeout(Box::new(stream) as BoxStream, Role::Rw, cols, rows, Some(opts), limit).await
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
    fn stderr_tail_is_bounded_and_sanitized() {
        let t = StderrTail::default();
        assert_eq!(t.text(), None);
        t.push(b"\x1b]0;pwned\x07ssh: Could not resolve hostname nope\r");
        assert_eq!(t.text().unwrap(), "]0;pwnedssh: Could not resolve hostname nope");
        for i in 0..20 {
            t.push(format!("line {i}").as_bytes());
        }
        let s = t.text().unwrap();
        assert_eq!(s.matches(" | ").count(), TAIL_LINES - 1);
        assert!(s.ends_with("line 19") && !s.contains("line 13"));
        t.push(&[b'x'; 5000]);
        assert!(t.text().unwrap().rsplit(" | ").next().unwrap().len() <= TAIL_LINE_MAX);
    }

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

    #[tokio::test]
    async fn a_failing_remote_command_reports_its_stderr() {
        let argv: Vec<String> = ["sh", "-c", "echo 'ssh: connect to host nope port 22: Connection refused' >&2; exit 255"].map(String::from).to_vec();
        let (mut s, tail) = spawn_relay(&argv).unwrap();
        let mut b = [0u8; 16];
        assert_eq!(s.read(&mut b).await.unwrap(), 0, "stdout closes");
        assert_eq!(tail.settled().await.unwrap(), "ssh: connect to host nope port 22: Connection refused");
        assert!(spawn_relay(&["/nonexistent/ssh-xyz".to_string()]).err().unwrap().to_string().contains("cannot run"));
    }
}
