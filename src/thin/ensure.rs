//! `ensure_host`: start (or find) the per-user supervised, detached host `main` that a thin
//! client attaches to. Race-safe: concurrent launches serialize on an advisory lock, the first
//! one spawns, the rest find it running and share it.

use std::io;
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::daemon::supervisor::{
    ensure_started_exe_configured, ensure_started_exe_soft, now_ms, parse_daemon_pid,
    DaemonStartResult, MemoryLimits, RestartMode, SpawnOptions,
};
use crate::daemon::registry::DaemonRegistry;
use crate::daemon::session_registry::{
    session_file_key, session_host_name, validate_host_socket_paths, validate_session_name,
    SessionHostRecord, SessionRegistry,
};

/// Name of the per-user host every thin client shares.
pub const HOST_NAME: &str = "main";
const LOCK_WAIT: Duration = Duration::from_secs(20);
/// Default soft memory limit for the host (`MemoryHigh`: throttle/warn, never kill); the hard
/// limit stays off. Override with `BILTERM_HOST_MEMORY_SOFT=<size>`, disable with `off`/`0`.
pub const DEFAULT_SOFT_BYTES: u64 = 8 << 30;
pub const SOFT_ENV: &str = "BILTERM_HOST_MEMORY_SOFT";

/// The soft limit for a newly started host given the env value (`None` = unset).
pub fn soft_limit_from(env: Option<&str>) -> Option<u64> {
    match env.map(str::trim) {
        None | Some("") => Some(DEFAULT_SOFT_BYTES),
        Some(v) if matches!(v.to_ascii_lowercase().as_str(), "0" | "off" | "none" | "no") => None,
        Some(v) => Some(crate::daemon::limits::parse_bytes(v).unwrap_or(DEFAULT_SOFT_BYTES)),
    }
}
const SOCKET_WAIT: Duration = Duration::from_secs(8);
const BACKOFF_WAIT: Duration = Duration::from_secs(10);

/// Held while a launcher decides whether to spawn the host; released on drop.
struct EnsureLock(std::fs::File);

impl EnsureLock {
    fn acquire(runtime_dir: &Path, name: &str) -> io::Result<Self> {
        Self::acquire_within(runtime_dir, name, LOCK_WAIT)
    }

    /// As [`Self::acquire`] with an explicit wait bound. The lock is an advisory `flock`, so a
    /// launcher that dies (even SIGKILL) while holding it releases it with its descriptors.
    fn acquire_within(runtime_dir: &Path, name: &str, wait: Duration) -> io::Result<Self> {
        let dir = runtime_dir.join("daemons");
        crate::secure_fs::ensure_private_dir(&dir)?;
        crate::secure_fs::validate_safe_name(name).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
        let mut opts = crate::secure_fs::private_open_options();
        opts.read(true).write(true).create(true);
        let file = opts.open(dir.join(format!("ensure-{name}.lock")))?;
        let start = Instant::now();
        loop {
            // SAFETY: plain flock(2) on a descriptor this function owns.
            if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
                return Ok(Self(file));
            }
            let err = io::Error::last_os_error();
            if err.raw_os_error() != Some(libc::EWOULDBLOCK) {
                return Err(err);
            }
            if start.elapsed() > wait {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!("timed out waiting for another bilterm to start host '{name}' (lock {}); if no other bilterm is starting, `bilterm daemon stop {name}` and retry", runtime_dir.join("daemons").join(format!("ensure-{name}.lock")).display()),
                ));
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }
}

impl Drop for EnsureLock {
    fn drop(&mut self) {
        // SAFETY: unlocking the descriptor we hold (also released when the file closes).
        unsafe { libc::flock(self.0.as_raw_fd(), libc::LOCK_UN) };
    }
}

/// Starts host `name` if it is not running (supervised, `OnCrash`, own session, serving attach)
/// and returns its attach socket once it is accepting connections. Blocking.
pub fn ensure_host_named(runtime_dir: &Path, name: &str) -> io::Result<PathBuf> {
    let exe = crate::daemon::process::running_exe()?;
    let sock = {
        let _lock = EnsureLock::acquire(runtime_dir, name)?;
        let start = Instant::now();
        loop {
            let soft = soft_limit_from(std::env::var(SOFT_ENV).ok().as_deref());
            match ensure_started_exe_soft(&exe, runtime_dir, name, RestartMode::OnCrash, MemoryLimits::default(), true, true, soft) {
                Ok(_) => break,
                // A supervisor between crash and respawn already owns the name: wait it out.
                Err(e) if e.kind() == io::ErrorKind::WouldBlock && start.elapsed() < BACKOFF_WAIT => {
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(e) => return Err(e),
            }
        }
        let sock = wait_for_attach_socket(runtime_dir, name)?;
        // Keepers left by an in-process quit while `main` was already running: push them in
        // (a freshly started host adopted them itself). Failures leave the keeper running.
        if name == HOST_NAME {
            for (keeper, r) in crate::daemon::host_adopt::adopt_into_running_host(runtime_dir, name) {
                if let Err(e) = r {
                    tracing::warn!(keeper = %keeper, error = %e, "kept host not adopted");
                }
            }
        }
        sock
    };
    Ok(sock)
}

/// Runs `f` holding host `name`'s ensure lock (the live upgrade: no launcher may start a
/// competing host while the old one hands over and exits).
pub fn with_ensure_lock<T>(runtime_dir: &Path, name: &str, f: impl FnOnce() -> T) -> io::Result<T> {
    let _lock = EnsureLock::acquire(runtime_dir, name)?;
    Ok(f())
}

/// Result of ensuring a dedicated per-session host is running.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionHostHandle {
    pub session: String,
    pub host: String,
    pub generation: u64,
    pub socket_path: PathBuf,
    /// `true` when this call spawned a new host, `false` when reusing an existing healthy host.
    pub started: bool,
}

impl EnsureLock {
    fn acquire_session(runtime_dir: &Path, session: &str) -> io::Result<Self> {
        let key = session_file_key(session)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, format!("invalid session name: {e}")))?;
        let dir = runtime_dir.join("sessions");
        crate::secure_fs::ensure_private_dir(&dir)?;
        let path = dir.join(format!("{key}.ensure.lock"));
        let mut opts = crate::secure_fs::private_open_options();
        opts.read(true).write(true).create(true);
        let file = opts.open(&path)?;
        let start = Instant::now();
        loop {
            // SAFETY: plain flock(2) on a descriptor this function owns.
            if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
                return Ok(Self(file));
            }
            let err = io::Error::last_os_error();
            if err.raw_os_error() != Some(libc::EWOULDBLOCK) {
                return Err(err);
            }
            if start.elapsed() > LOCK_WAIT {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!("timed out waiting for another bilterm to start host for session '{session}' (lock {})", path.display()),
                ));
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }
}

/// Ensures a dedicated supervised session host (`s-<slug>-<gen>`) is running for `session`
/// and returns its handle (including attach socket path). Serializes concurrent callers per
/// session; when the current host is `abandoned`, immediately allocates `next_generation` and
/// starts the replacement without blocking on the abandoned host's kernel `flock`.
pub fn ensure_session_host(runtime_dir: &Path, session: &str) -> io::Result<SessionHostHandle> {
    let exe = crate::daemon::process::running_exe()?;
    ensure_session_host_exe(&exe, runtime_dir, session)
}

/// [`ensure_session_host`] with an explicit executable path.
pub fn ensure_session_host_exe(exe: &Path, runtime_dir: &Path, session: &str) -> io::Result<SessionHostHandle> {
    validate_session_name(session)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, format!("invalid session name: {e}")))?;
    let _lock = EnsureLock::acquire_session(runtime_dir, session)?;
    let mut attempts = 0u32;
    loop {
        let existing = SessionRegistry::get(runtime_dir, session)?;
        let active = DaemonRegistry::list_active(runtime_dir);
        let (host, generation) = match existing {
            Some(rec) if !rec.abandoned => {
                if let Some(entry) = active.iter().find(|e| e.name == rec.host) {
                    if entry.abandoned {
                        let _ = SessionRegistry::mark_host_abandoned(runtime_dir, &rec.host);
                        let g = SessionRegistry::next_generation(runtime_dir, session)?;
                        let h = session_host_name(session, g)
                            .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
                        (h, g)
                    } else {
                        if parse_daemon_pid(i64::from(entry.pid)).is_some()
                            && let Ok(attach_sock) = crate::attach::listener::attach_socket_path_in(runtime_dir, &rec.host)
                            && crate::attach::client::check_socket_file(&attach_sock).is_ok()
                        {
                            return Ok(SessionHostHandle {
                                session: session.to_string(),
                                host: rec.host,
                                generation: rec.generation,
                                socket_path: attach_sock,
                                started: false,
                            });
                        }
                        (rec.host, rec.generation)
                    }
                } else {
                    (rec.host, rec.generation)
                }
            }
            _ => {
                let g = SessionRegistry::next_generation(runtime_dir, session)?;
                let h = session_host_name(session, g)
                    .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
                (h, g)
            }
        };

        validate_host_socket_paths(runtime_dir, &host)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;

        let soft = soft_limit_from(std::env::var(SOFT_ENV).ok().as_deref());
        let opts = SpawnOptions {
            host_ptys: true,
            attach: true,
            soft_limit: soft,
            session_owner: Some(session.to_string()),
            generation: Some(generation),
        };
        let backoff_start = Instant::now();
        let start_res = loop {
            match ensure_started_exe_configured(exe, runtime_dir, &host, RestartMode::OnCrash, MemoryLimits::default(), &opts) {
                Ok(res) => break Ok(res),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock && e.to_string().contains("abandoned") => {
                    let _ = SessionRegistry::mark_host_abandoned(runtime_dir, &host);
                    break Err(e);
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock && backoff_start.elapsed() < BACKOFF_WAIT => {
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(e) => return Err(e),
            }
        };
        let start_res = match start_res {
            Ok(res) => res,
            Err(_) if attempts < 4 => {
                attempts += 1;
                continue;
            }
            Err(e) => return Err(e),
        };

        let sock = wait_for_attach_socket(runtime_dir, &host)?;
        SessionRegistry::upsert(
            runtime_dir,
            &SessionHostRecord {
                session: session.to_string(),
                host: host.clone(),
                generation,
                updated_at_ms: now_ms(),
                abandoned: false,
            },
        )?;
        return Ok(SessionHostHandle {
            session: session.to_string(),
            host,
            generation,
            socket_path: sock,
            started: matches!(start_res, DaemonStartResult::Started { .. }),
        });
    }
}

/// [`ensure_host_named`] for the per-user host `main`.
pub fn ensure_host(runtime_dir: &Path) -> io::Result<PathBuf> {
    ensure_host_named(runtime_dir, HOST_NAME)
}

/// Waits for `host-<name>.attach.sock` to exist with safe ownership and mode.
pub fn wait_for_attach_socket(runtime_dir: &Path, name: &str) -> io::Result<PathBuf> {
    let path = crate::attach::listener::attach_socket_path_in(runtime_dir, name).map_err(io::Error::other)?;
    let start = Instant::now();
    let mut last = String::new();
    while start.elapsed() < SOCKET_WAIT {
        match crate::attach::client::check_socket_file(&path) {
            Ok(()) => return Ok(path),
            Err(m) => last = m,
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    Err(io::Error::new(
        io::ErrorKind::TimedOut,
        format!("host '{name}' is running but not serving attach ({last}); it was probably started without --attach: end it with `bilterm daemon stop {name}` and relaunch"),
    ))
}

/// True while a supervisor (or host) for `name` could still bring the host back: used by the
/// reconnect loop to tell "restarting" from "deliberately stopped".
pub fn host_may_return(runtime_dir: &Path, name: &str) -> bool {
    use crate::daemon::supervise::{read_supervisor_record, SupState};
    if let crate::daemon::supervisor::DaemonLiveness::Running(_) = crate::daemon::supervisor::daemon_liveness(runtime_dir, name) {
        return true;
    }
    match read_supervisor_record(runtime_dir, name) {
        Some(rec) => {
            matches!(rec.state, SupState::Running | SupState::Backoff) && crate::daemon::supervisor::check_pid_alive(rec.supervisor_pid)
        }
        None => false,
    }
}

/// True when the supervisor gave up on the host after a crash loop (state `failed`).
pub fn host_crash_looped(runtime_dir: &Path, name: &str) -> bool {
    use crate::daemon::supervise::{read_supervisor_record, SupState};
    read_supervisor_record(runtime_dir, name).is_some_and(|r| r.state == SupState::Failed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    #[test]
    fn soft_limit_defaults_to_8_gib_and_can_be_overridden_or_disabled() {
        assert_eq!(soft_limit_from(None), Some(8 << 30));
        assert_eq!(soft_limit_from(Some("")), Some(8 << 30));
        assert_eq!(soft_limit_from(Some("2G")), Some(2 << 30));
        assert_eq!(soft_limit_from(Some("garbage")), Some(8 << 30));
        for off in ["0", "off", "OFF", "none", " no "] {
            assert_eq!(soft_limit_from(Some(off)), None, "{off}");
        }
    }

    #[test]
    fn the_lock_serializes_concurrent_launchers() {
        let t = crate::secure_fs::short_tempdir();
        let rt = t.path().to_path_buf();
        let inside = Arc::new(AtomicUsize::new(0));
        let max_inside = Arc::new(AtomicUsize::new(0));
        let entered = Arc::new(AtomicUsize::new(0));
        let hs: Vec<_> = (0..8)
            .map(|_| {
                let (rt, inside, max_inside, entered) = (rt.clone(), inside.clone(), max_inside.clone(), entered.clone());
                std::thread::spawn(move || {
                    let _l = EnsureLock::acquire(&rt, "main").unwrap();
                    let n = inside.fetch_add(1, Ordering::SeqCst) + 1;
                    max_inside.fetch_max(n, Ordering::SeqCst);
                    entered.fetch_add(1, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(20));
                    inside.fetch_sub(1, Ordering::SeqCst);
                })
            })
            .collect();
        hs.into_iter().for_each(|h| h.join().unwrap());
        assert_eq!(entered.load(Ordering::SeqCst), 8, "everyone got a turn");
        assert_eq!(max_inside.load(Ordering::SeqCst), 1, "never two launchers deciding at once");
    }

    #[test]
    fn a_wedged_holder_times_out_with_a_recovery_hint_and_other_names_are_independent() {
        let t = crate::secure_fs::short_tempdir();
        let held = EnsureLock::acquire(t.path(), "main").unwrap();
        let e = EnsureLock::acquire_within(t.path(), "main", Duration::from_millis(150)).err().unwrap();
        assert_eq!(e.kind(), io::ErrorKind::TimedOut);
        assert!(e.to_string().contains("daemon stop main"), "{e}");
        assert!(EnsureLock::acquire_within(t.path(), "other", Duration::from_millis(150)).is_ok(), "another host name does not contend");
        drop(held);
        assert!(EnsureLock::acquire_within(t.path(), "main", Duration::from_millis(150)).is_ok(), "released on drop");
    }
}
