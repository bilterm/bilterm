//! Live Background OS Process Daemon Spawner & Socket Discovery (`DAEM-03`, `DAEM-04`, `SEC-R01..03`).
//!
//! Manages per-session background OS daemon processes (`bilterm --daemon --session <name>`)
//! listening on private `0700`/`0600` Unix domain sockets (`<runtime_dir>/daemons/daemon-<session>.sock`).

use std::fs;
use std::io;
#[cfg(unix)]
use std::io::ErrorKind;
#[cfg(unix)]
use std::os::unix::net::UnixStream;
#[cfg(unix)]
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Pure helper: on a replaced binary Linux reports `/path/bilterm (deleted)`; strip that suffix
/// when the stripped path exists (the reinstalled binary), else return `p` unchanged.
pub(crate) fn strip_deleted_suffix(p: PathBuf, exists: impl Fn(&Path) -> bool) -> PathBuf {
    let stripped = p.to_str().and_then(|s| s.strip_suffix(" (deleted)")).map(PathBuf::from);
    if let Some(cand) = stripped
        && exists(&cand)
    {
        return cand;
    }
    p
}

/// `std::env::current_exe()` that survives the running binary being replaced on disk (Linux
/// appends ` (deleted)`), so daemon/GUI/terminal spawns use the reinstalled binary.
pub fn running_exe() -> io::Result<PathBuf> {
    let p = std::env::current_exe()?;
    if cfg!(target_os = "linux") {
        Ok(strip_deleted_suffix(p, |c| c.exists()))
    } else {
        Ok(p)
    }
}

/// Puts the command's child in a new session (`setsid`) so it has no controlling terminal and a
/// closing terminal or login shell never signals it. Unix only; a no-op elsewhere.
pub fn detach_session(cmd: &mut std::process::Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: `setsid` is async-signal-safe and touches no Rust state between fork and exec.
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
    }
    #[cfg(not(unix))]
    let _ = cmd;
}

/// Sanitizes an arbitrary session name into a safe `[A-Za-z0-9_-]+` identifier,
/// defaulting to `"default"` if empty (`SEC-R01`).
pub fn sanitize_session_name(session: &str) -> String {
    let clean: String = session
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .collect();
    if clean.is_empty() {
        "default".to_string()
    } else {
        clean
    }
}

/// Resolves `<base_dir>/daemons/daemon-<safe_session>.sock` inside a verified `0700` private directory (`SEC-R03`).
pub fn session_daemon_socket_path_in(base_dir: &Path, session: &str) -> io::Result<PathBuf> {
    let dir = crate::secure_fs::private_dir_in(base_dir, "daemons")?;
    let safe = sanitize_session_name(session);
    Ok(dir.join(format!("daemon-{safe}.sock")))
}

/// Resolves the private Unix domain socket path for a named background session daemon (`DAEM-03`).
pub fn session_daemon_socket_path(session: &str) -> io::Result<PathBuf> {
    crate::secure_fs::private_runtime_dir()
        .and_then(|d| session_daemon_socket_path_in(&d, session))
}

/// Default listen socket for daemon `name` when no `-l/--listen` is given: `default` keeps the
/// legacy `<runtime>/bilterm.sock` (`legacy_default`), every other name gets its own
/// `daemons/daemon-<name>.sock` so any number of named daemons coexist.
pub fn default_listen_socket_in(
    base_dir: &Path,
    name: &str,
    legacy_default: Option<PathBuf>,
) -> Option<PathBuf> {
    if name == "default" {
        return legacy_default;
    }
    session_daemon_socket_path_in(base_dir, name).ok().or(legacy_default)
}

/// Socket of the running daemon `name`: its held lock record (covers explicit `-l unix:PATH`
/// and hand-started daemons), else a live registry entry, else `None` when it is not running.
pub fn running_daemon_socket_in(base_dir: &Path, name: &str) -> Option<PathBuf> {
    crate::secure_fs::validate_safe_name(name).ok()?;
    if let super::liveness::DaemonLiveness::Running(rec) = super::liveness::daemon_liveness(base_dir, name) {
        return Some(rec.socket_path);
    }
    super::registry::DaemonRegistry::list_active(base_dir)
        .into_iter()
        .find(|e| e.name == name)
        .map(|e| e.socket_path)
}

/// PID of the process serving the Unix socket `sock_path`, from the kernel's peer credentials.
/// `None` when nobody of our user answers there, or the platform cannot say (only Linux and
/// macOS can). Connecting sends nothing.
pub fn socket_owner_pid(sock_path: &Path) -> Option<u32> {
    #[cfg(any(target_os = "linux", target_os = "android", target_os = "macos"))]
    {
        use std::os::fd::AsRawFd;
        let stream = UnixStream::connect(sock_path).ok()?;
        #[cfg(not(target_os = "macos"))]
        let (uid, pid) = {
            let mut cred = libc::ucred { pid: 0, uid: 0, gid: 0 };
            let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
            // SAFETY: valid out pointers of the stated size.
            let rc = unsafe { libc::getsockopt(stream.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, (&raw mut cred).cast(), &raw mut len) };
            if rc != 0 {
                return None;
            }
            (cred.uid, cred.pid)
        };
        #[cfg(target_os = "macos")]
        let (uid, pid) = {
            let (mut uid, mut gid): (libc::uid_t, libc::gid_t) = (0, 0);
            let mut pid: libc::pid_t = 0;
            let mut len = std::mem::size_of::<libc::pid_t>() as libc::socklen_t;
            // SAFETY: valid out pointers of the stated sizes.
            let ok = unsafe {
                libc::getpeereid(stream.as_raw_fd(), &raw mut uid, &raw mut gid) == 0
                    && libc::getsockopt(stream.as_raw_fd(), libc::SOL_LOCAL, libc::LOCAL_PEERPID, (&raw mut pid).cast(), &raw mut len) == 0
            };
            if !ok {
                return None;
            }
            (uid, pid)
        };
        crate::secure_fs::check_peer_uid(uid, crate::secure_fs::current_euid()).ok()?;
        super::supervisor::parse_daemon_pid(i64::from(pid))
    }
    #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos")))]
    {
        let _ = sock_path;
        None
    }
}

/// Probes `sock_path` to check if a live daemon is listening (`true`), or unlinks a stale
/// socket file when connection fails with `ConnectionRefused` or `NotFound` (`false`).
///
/// **Security Invariant (`SEC-R03`):** Never unlinks `sock_path` on `PermissionDenied`.
pub fn probe_or_cleanup_stale_socket(sock_path: &Path) -> bool {
    if fs::symlink_metadata(sock_path).is_err() {
        return false;
    }

    #[cfg(unix)]
    {
        match UnixStream::connect(sock_path) {
            Ok(_stream) => true,
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::ConnectionRefused | ErrorKind::NotFound
                )
                    // macOS reports a leftover non-socket file at the path as ENOTSOCK, Linux as ECONNREFUSED.
                    || e.raw_os_error() == Some(libc::ENOTSOCK) =>
            {
                let _ = fs::remove_file(sock_path);
                false
            }
            Err(_) => false,
        }
    }
    #[cfg(not(unix))]
    {
        sock_path.exists()
    }
}

/// Spawns a detached background OS daemon process (`bilterm --daemon --session <name> -l unix:<sock>`)
/// if one is not already listening on the session's private socket (`DAEM-03`).
pub fn spawn_background_daemon_for_session(session: &str) -> io::Result<PathBuf> {
    let sock_path = session_daemon_socket_path(session)?;
    if probe_or_cleanup_stale_socket(&sock_path) {
        return Ok(sock_path);
    }

    let safe = sanitize_session_name(session);
    let exe = crate::daemon::process::running_exe()?;
    let listen_arg = format!("unix:{}", sock_path.display());

    let mut cmd = Command::new(exe);
    cmd.args(["--daemon", "--session", &safe, "-l", &listen_arg])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    #[cfg(unix)]
    {
        cmd.process_group(0);
    }

    let mut child = cmd.spawn()?;
    std::thread::Builder::new()
        .name("daemon-reaper".to_string())
        .spawn(move || {
            let _ = child.wait();
        })?;
    Ok(sock_path)
}

/// Scans `<base_dir>/daemons` for live `daemon-<session>.sock` endpoints, cleaning up stale sockets
/// and returning sorted `(session_name, socket_path)` pairs (`DAEM-03`).
pub fn list_active_daemon_sessions_in(base_dir: &Path) -> Vec<(String, PathBuf)> {
    let dir = base_dir.join("daemons");
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut active = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(fname) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if let Some(rest) = fname.strip_prefix("daemon-")
            && let Some(session_name) = rest.strip_suffix(".sock")
            && !session_name.is_empty()
            && probe_or_cleanup_stale_socket(&path)
        {
            active.push((session_name.to_string(), path));
        }
    }
    // Daemons started with the default listener hold a lock record but no
    // `daemon-<name>.sock`; list those that are genuinely running too.
    if let Ok(entries) = fs::read_dir(base_dir.join("daemons")) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("lock") {
                continue;
            }
            if let super::liveness::DaemonLiveness::Running(rec) = super::liveness::lock_liveness(&path)
                && !active.iter().any(|(n, _)| *n == rec.name)
            {
                active.push((rec.name, rec.socket_path));
            }
        }
    }
    active.sort_by(|a, b| a.0.cmp(&b.0));
    active
}

/// Returns all live background daemon `(session_name, socket_path)` pairs in the private runtime directory.
pub fn list_active_daemon_sessions() -> Vec<(String, PathBuf)> {
    crate::secure_fs::private_runtime_dir()
        .map(|d| list_active_daemon_sessions_in(&d))
        .unwrap_or_default()
}

#[cfg(test)]
mod running_exe_tests {
    use super::*;

    #[test]
    fn strips_suffix_when_target_exists() {
        let p = PathBuf::from("/opt/bin/bilterm (deleted)");
        assert_eq!(strip_deleted_suffix(p, |c| c == Path::new("/opt/bin/bilterm")), PathBuf::from("/opt/bin/bilterm"));
    }

    #[test]
    fn keeps_suffix_when_target_missing() {
        let p = PathBuf::from("/opt/bin/bilterm (deleted)");
        assert_eq!(strip_deleted_suffix(p.clone(), |_| false), p);
    }

    #[test]
    fn leaves_normal_path_alone() {
        let p = PathBuf::from("/opt/bin/bilterm");
        assert_eq!(strip_deleted_suffix(p.clone(), |_| true), p);
    }
}
