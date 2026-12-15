//! Spawns a remote command and exposes its stdio as one byte stream, keeping the last stderr lines.
//! Portable: host links use it on every platform, the thin client (`connect`) on Unix.

use std::collections::VecDeque;
use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
#[cfg(unix)]
use std::time::{Duration, Instant};

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, ReadBuf};
use tokio::process::{Child, ChildStdin, ChildStdout};

/// Remote stderr lines kept for the error shown when the link fails.
const TAIL_LINES: usize = 6;
const TAIL_LINE_MAX: usize = 240;
/// How long to wait for the child's stderr to be drained before reporting a failure.
#[cfg(unix)]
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

    #[cfg(unix)]
    pub(super) async fn settled(&self) -> Option<String> {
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

    #[cfg(unix)]
    #[tokio::test]
    async fn a_failing_remote_command_reports_its_stderr() {
        use tokio::io::AsyncReadExt;
        let argv: Vec<String> = ["sh", "-c", "echo 'ssh: connect to host nope port 22: Connection refused' >&2; exit 255"].map(String::from).to_vec();
        let (mut s, tail) = spawn_relay(&argv).unwrap();
        let mut b = [0u8; 16];
        assert_eq!(s.read(&mut b).await.unwrap(), 0, "stdout closes");
        assert_eq!(tail.settled().await.unwrap(), "ssh: connect to host nope port 22: Connection refused");
        assert!(spawn_relay(&["/nonexistent/ssh-xyz".to_string()]).err().unwrap().to_string().contains("cannot run"));
    }
}
