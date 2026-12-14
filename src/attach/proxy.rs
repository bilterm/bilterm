//! `bilterm attach-proxy [--host NAME] [--no-start]`: a byte relay between this process's
//! stdin/stdout and a host's attach unix socket, so a thin client on another machine can run
//! `ssh -T DEST bilterm attach-proxy` and speak the attach protocol over the ssh channel.
//!
//! Contract: stdout carries ONLY socket bytes (diagnostics go to stderr); no TTY is required;
//! the proxy never signals or stops the host or anything else. Exit 0 when either side reaches
//! EOF cleanly (stdin EOF half-closes the socket's write side, then the host's remaining bytes
//! are drained), `EXIT_IO` on connect/IO errors, `EXIT_USAGE` on bad arguments.

use crate::attach::client::EXIT_USAGE;

/// Parsed `attach-proxy` arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyOpts {
    pub host: String,
    pub no_start: bool,
    /// `rpc-proxy`: relay to the host's JSON-RPC control socket (line-delimited JSON) instead of
    /// its attach socket. Same contract, same safety checks.
    pub rpc: bool,
}

/// Parses the arguments after `attach-proxy`.
pub fn parse_args(rest: &[String]) -> Result<ProxyOpts, String> {
    let mut opts = ProxyOpts { host: "main".to_string(), no_start: false, rpc: false };
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--no-start" => opts.no_start = true,
            "--host" => opts.host = it.next().ok_or("--host needs a NAME")?.clone(),
            s if s.starts_with("--host=") => opts.host = s["--host=".len()..].to_string(),
            other => return Err(format!("unknown argument '{other}' (usage: bilterm attach-proxy [--host NAME] [--no-start])")),
        }
    }
    crate::secure_fs::validate_safe_name(&opts.host).map_err(|e| format!("invalid host name: {e}"))?;
    Ok(opts)
}

/// Entry point; returns the process exit code. Must be called outside any tokio runtime.
pub fn run_cli(rest: &[String]) -> i32 {
    run_cli_as(rest, false)
}

/// `bilterm rpc-proxy [--host NAME] [--no-start]`: like `attach-proxy`, for the JSON-RPC socket.
pub fn run_cli_rpc(rest: &[String]) -> i32 {
    run_cli_as(rest, true)
}

fn run_cli_as(rest: &[String], rpc: bool) -> i32 {
    let opts = match parse_args(rest).map(|o| ProxyOpts { rpc, ..o }) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("bilterm attach-proxy: {e}");
            return EXIT_USAGE;
        }
    };
    imp::run(&opts)
}

#[cfg(unix)]
mod imp {
    use std::io::{self, Read, Write};
    use std::net::Shutdown;
    use std::os::unix::net::UnixStream;
    use std::path::{Path, PathBuf};
    use std::sync::mpsc;
    use std::time::Duration;

    use super::ProxyOpts;
    use crate::attach::client::{EXIT_DETACHED, EXIT_IO};

    /// After stdin EOF, how long the host gets to finish sending before the proxy exits anyway.
    const DRAIN_GRACE: Duration = Duration::from_secs(10);
    const CHUNK: usize = 16 * 1024;

    pub fn run(opts: &ProxyOpts) -> i32 {
        let sock = match locate(opts) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("bilterm attach-proxy: {e}");
                return EXIT_IO;
            }
        };
        let stream = match connect(&sock) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("bilterm attach-proxy: cannot connect to {}: {e}", sock.display());
                return EXIT_IO;
            }
        };
        match relay(stream) {
            Ok(()) => EXIT_DETACHED,
            Err(e) => {
                eprintln!("bilterm attach-proxy: {e}");
                EXIT_IO
            }
        }
    }

    /// The host's attach socket: found (or, unless `--no-start`, started) like the thin client.
    fn locate(opts: &ProxyOpts) -> io::Result<PathBuf> {
        let runtime_dir = crate::daemon::supervisor::resolve_runtime_dir()?;
        if opts.rpc {
            if !opts.no_start {
                crate::thin::ensure::ensure_host_named(&runtime_dir, &opts.host)?;
            }
            return crate::daemon::process::running_daemon_socket_in(&runtime_dir, &opts.host)
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("host '{}' is not running; not starting it (--no-start)", opts.host)));
        }
        if opts.no_start {
            let path = crate::attach::listener::attach_socket_path_in(&runtime_dir, &opts.host).map_err(io::Error::other)?;
            crate::attach::client::check_socket_file(&path)
                .map_err(|m| io::Error::new(io::ErrorKind::NotFound, format!("host '{}' is not serving attach ({m}); not starting it (--no-start)", opts.host)))?;
            return Ok(path);
        }
        crate::thin::ensure::ensure_host_named(&runtime_dir, &opts.host)
    }

    /// Connects and checks the server runs as this user (peer credentials), then hands back a
    /// blocking std stream.
    fn connect(path: &Path) -> io::Result<UnixStream> {
        let rt = tokio::runtime::Builder::new_current_thread().enable_io().build()?;
        let stream = rt.block_on(async {
            let s = tokio::net::UnixStream::connect(path).await?;
            let peer = s.peer_cred()?;
            crate::secure_fs::check_peer_uid(peer.uid(), crate::secure_fs::current_euid())?;
            s.into_std()
        })?;
        stream.set_nonblocking(false)?;
        Ok(stream)
    }

    enum Done {
        /// stdin reached EOF; the socket's write side is shut down.
        StdinEof,
        /// The socket reached EOF; everything it sent is flushed to stdout.
        SocketEof,
        Failed(io::Error),
    }

    /// Two blocking copy threads; the first terminal event decides the exit.
    fn relay(stream: UnixStream) -> io::Result<()> {
        let (tx, rx) = mpsc::channel::<Done>();
        let mut up_sock = stream.try_clone()?;
        let mut down_sock = stream;
        let tx_up = tx.clone();
        std::thread::spawn(move || {
            let r = copy_up(&mut up_sock);
            let _ = tx_up.send(match r {
                Ok(()) => Done::StdinEof,
                Err(e) => Done::Failed(io::Error::new(e.kind(), format!("stdin -> host: {e}"))),
            });
        });
        std::thread::spawn(move || {
            let r = copy_down(&mut down_sock);
            let _ = tx.send(match r {
                Ok(()) => Done::SocketEof,
                Err(e) => Done::Failed(io::Error::new(e.kind(), format!("host -> stdout: {e}"))),
            });
        });
        match rx.recv().map_err(io::Error::other)? {
            Done::SocketEof => Ok(()),
            Done::Failed(e) => Err(e),
            // Half-close sent: let the host finish (it closes on our EOF), bounded.
            Done::StdinEof => match rx.recv_timeout(DRAIN_GRACE) {
                Ok(Done::Failed(e)) => Err(e),
                _ => Ok(()),
            },
        }
    }

    fn copy_up(sock: &mut UnixStream) -> io::Result<()> {
        let mut stdin = io::stdin().lock();
        let mut buf = vec![0u8; CHUNK];
        loop {
            let n = match stdin.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            };
            sock.write_all(&buf[..n])?;
        }
        match sock.shutdown(Shutdown::Write) {
            Ok(()) => Ok(()),
            // The host already closed: nothing left to half-close.
            Err(e) if e.kind() == io::ErrorKind::NotConnected => Ok(()),
            Err(e) => Err(e),
        }
    }

    fn copy_down(sock: &mut UnixStream) -> io::Result<()> {
        let mut stdout = io::stdout().lock();
        let mut buf = vec![0u8; CHUNK];
        loop {
            let n = match sock.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            };
            stdout.write_all(&buf[..n])?;
            stdout.flush()?;
        }
        stdout.flush()
    }
}

#[cfg(not(unix))]
mod imp {
    use super::ProxyOpts;
    use crate::attach::client::EXIT_IO;

    pub fn run(_: &ProxyOpts) -> i32 {
        eprintln!("bilterm attach-proxy: unsupported on this platform (unix only)");
        EXIT_IO
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn defaults_to_host_main_and_starting_it() {
        assert_eq!(parse_args(&[]).unwrap(), ProxyOpts { host: "main".into(), no_start: false, rpc: false });
    }

    #[test]
    fn parses_host_and_no_start() {
        assert_eq!(parse_args(&v(&["--host", "work", "--no-start"])).unwrap(), ProxyOpts { host: "work".into(), no_start: true, rpc: false });
        assert_eq!(parse_args(&v(&["--host=x"])).unwrap().host, "x");
    }

    #[test]
    fn rejects_unsafe_names_and_unknown_args() {
        assert!(parse_args(&v(&["--host", "../evil"])).is_err());
        assert!(parse_args(&v(&["--host"])).is_err());
        assert!(parse_args(&v(&["--bogus"])).is_err());
    }
}
