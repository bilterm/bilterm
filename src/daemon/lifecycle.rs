//! Daemon registration, stop, kill, and abandon lifecycle management (`DAEM-05`, `DAEM-06`).

use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::daemon::liveness::{clear_stale_record, lock_liveness, DaemonLiveness};
#[cfg(unix)]
use crate::daemon::lock::check_signalable_pid_alive;
use crate::daemon::lock::{check_pid_alive, daemon_lock_path_in, now_ms};
use crate::daemon::types::SignalablePid;
use crate::secure_fs::validate_safe_name;

/// Registers the running daemon in the registry, returning a guard that unregisters on drop.
pub struct RegistrationGuard {
    runtime_dir: PathBuf,
    name: String,
}

impl Drop for RegistrationGuard {
    fn drop(&mut self) {
        let _ = crate::daemon::registry::DaemonRegistry::unregister(&self.runtime_dir, &self.name);
    }
}

/// Registers the current process as daemon `name` (called by the headless daemon before serving).
pub fn register_current_daemon(
    runtime_dir: &Path,
    name: &str,
    socket_path: PathBuf,
    sessions: usize,
    panes: usize,
    host_ptys: bool,
) -> io::Result<RegistrationGuard> {
    register_current_daemon_owned(runtime_dir, name, socket_path, sessions, panes, host_ptys, None, None)
}

/// Registers the current process as daemon `name` with optional session-isolation ownership
/// metadata (`session_name` and monotonic `generation`).
#[allow(clippy::too_many_arguments)]
pub fn register_current_daemon_owned(
    runtime_dir: &Path,
    name: &str,
    socket_path: PathBuf,
    sessions: usize,
    panes: usize,
    host_ptys: bool,
    session_name: Option<String>,
    generation: Option<u64>,
) -> io::Result<RegistrationGuard> {
    let gen_str = generation.map(|g| g.to_string());
    let owner = crate::daemon::session_registry::parse_session_owner_args(
        session_name.as_deref(),
        gen_str.as_deref(),
    )
    .map_err(|e| io::Error::new(ErrorKind::InvalidInput, e))?;
    let (session_name, generation) = match owner {
        Some((s, g)) => (Some(s), g),
        None => (None, None),
    };
    let pid = std::process::id();
    crate::daemon::registry::DaemonRegistry::register(
        runtime_dir,
        &crate::daemon::registry::DaemonRegistryEntry {
            id: format!("daemon-{name}-{pid}"),
            name: name.to_string(),
            pid,
            version: env!("CARGO_PKG_VERSION").to_string(),
            started_at_ms: now_ms(),
            socket_path,
            sessions_count: sessions.max(1),
            panes_count: panes,
            agents_count: 0,
            last_heartbeat_ms: now_ms(),
            rss_bytes: crate::daemon::rss::current_rss_bytes(),
            host_ptys: Some(host_ptys),
            session_name,
            generation,
            ..Default::default()
        },
    )?;
    Ok(RegistrationGuard {
        runtime_dir: runtime_dir.to_path_buf(),
        name: name.to_string(),
    })
}

/// Signals and terminates a daemon process identified by `pid`.
///
/// Takes a [`SignalablePid`] to guarantee at compile-time that `pid` is non-zero,
/// non-init, non-negative (`2 <= pid <= i32::MAX`), making it impossible to pass
/// `0`, `-1`, or `1` to `libc::kill`.
pub fn kill_daemon_process(pid: SignalablePid, force: bool) -> io::Result<()> {
    #[cfg(unix)]
    {
        let sig = if force { libc::SIGKILL } else { libc::SIGTERM };
        unsafe {
            libc::kill(pid.as_raw() as libc::pid_t, sig);
        }
        for _ in 0..10 {
            std::thread::sleep(Duration::from_millis(20));
            if !check_signalable_pid_alive(pid) {
                return Ok(());
            }
        }
        if !force {
            unsafe {
                libc::kill(pid.as_raw() as libc::pid_t, libc::SIGKILL);
            }
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        let _ = (pid, force);
        Ok(())
    }
}

/// Stops daemon `name`. Returns `Ok(true)` when a live daemon was stopped, `Ok(false)` when
/// none was running (a crashed daemon's leftovers are cleared). `Err` when `daemon list` shows it
/// running but it could not be stopped. The lockfile is never unlinked.
pub fn stop_daemon(runtime_dir: &Path, name: &str, force: bool) -> io::Result<bool> {
    validate_safe_name(name)
        .map_err(|e| io::Error::new(ErrorKind::InvalidInput, format!("invalid daemon name: {e}")))?;
    let lock_path = daemon_lock_path_in(runtime_dir, name)?;
    // Tell the supervisor (if any) this exit is deliberate, even for --force/SIGKILL.
    let _ = crate::daemon::supervise::request_stop(runtime_dir, name);
    let unregister = || {
        let _ = crate::daemon::registry::DaemonRegistry::unregister(runtime_dir, name);
        // An operator stop acknowledges a tripped crash-loop breaker.
        if crate::daemon::supervise::read_supervisor_record(runtime_dir, name)
            .is_some_and(|r| r.state == crate::daemon::supervise::SupState::Failed)
        {
            crate::daemon::supervise::clear_supervisor_record(runtime_dir, name);
        }
        // A stopped/crashed session host leaves no valid state behind (killed hosts cannot clean up).
        if let Ok(p) = crate::daemon::host::host_state_path_in(runtime_dir, name) {
            crate::daemon::host::remove_host_state(&p);
        }
    };

    let crashed = match lock_liveness(&lock_path) {
        DaemonLiveness::Running(rec) => {
            if rec.pid == std::process::id() {
                return Err(is_this_process(name, rec.pid));
            }
            // The lock is held, so the recorded PID is the daemon and not a reused PID.
            if let Ok(sig_pid) = SignalablePid::try_from(i64::from(rec.pid)) {
                kill_daemon_process(sig_pid, force)?;
            }
            if clear_stale_record(&lock_path, Duration::from_millis(1000)) {
                let _ = crate::daemon::process::probe_or_cleanup_stale_socket(&rec.socket_path);
                unregister();
            } else if matches!(lock_liveness(&lock_path), DaemonLiveness::Running(r) if r.pid == rec.pid) {
                crate::daemon::supervise::clear_stop_request(runtime_dir, name);
                return Err(io::Error::other(format!(
                    "daemon '{name}' (PID {}, socket {}) is still running",
                    rec.pid,
                    rec.socket_path.display()
                )));
            }
            return Ok(true);
        }
        DaemonLiveness::Crashed(rec) => {
            clear_stale_record(&lock_path, Duration::ZERO);
            let _ = crate::daemon::process::probe_or_cleanup_stale_socket(&rec.socket_path);
            Some(rec)
        }
        DaemonLiveness::Stopped => None,
    };

    // No held lock, but `daemon list` may still show it (registry record or answering socket).
    let stopped = match stop_unlocked(runtime_dir, name, force, crashed.map(|r| r.pid)) {
        Ok(stopped) => stopped,
        Err(e) => {
            crate::daemon::supervise::clear_stop_request(runtime_dir, name);
            return Err(e);
        }
    };
    clear_stale_record(&lock_path, Duration::ZERO);
    unregister();
    Ok(stopped)
}

fn is_this_process(name: &str, pid: u32) -> io::Error {
    io::Error::new(
        ErrorKind::InvalidInput,
        format!("daemon '{name}' is this process (PID {pid}); stop it from another instance"),
    )
}

/// Stops a listed daemon that holds no lock. A PID is signalled only when the kernel says it
/// serves the daemon's socket, and that socket is the daemon's own path or the PID is the recorded
/// one. `crashed_pid` is the PID of a lock record nobody holds (its registry record is stale).
fn stop_unlocked(runtime_dir: &Path, name: &str, force: bool, crashed_pid: Option<u32>) -> io::Result<bool> {
    use crate::daemon::process::{probe_or_cleanup_stale_socket, session_daemon_socket_path_in, socket_owner_pid};
    let own_sock = session_daemon_socket_path_in(runtime_dir, name)?;
    let entry = crate::daemon::registry::DaemonRegistry::list_active(runtime_dir)
        .into_iter()
        .find(|e| e.name == name);
    let recorded = entry.as_ref().map(|e| e.socket_path.clone());
    let live = recorded.iter().chain([&own_sock]).find(|p| probe_or_cleanup_stale_socket(p));
    let Some(sock) = live else {
        return match entry {
            // With --force the record alone is cleared: its PID may be another program's by now.
            Some(e) if !force && Some(e.pid) != crashed_pid && check_pid_alive(e.pid) => Err(io::Error::other(format!(
                "daemon '{name}' is listed as running (PID {}) but nothing answers on its socket {}; \
                 the PID is unproven, so it was not signalled (--force clears the record)",
                e.pid,
                e.socket_path.display()
            ))),
            _ => Ok(false),
        };
    };
    let owner = socket_owner_pid(sock)
        .filter(|p| *sock == own_sock || entry.as_ref().is_some_and(|e| e.pid == *p));
    let Some(pid) = owner.and_then(|p| SignalablePid::try_from(i64::from(p)).ok()) else {
        return Err(io::Error::other(format!(
            "daemon '{name}' is running (socket {}) but its process cannot be identified, so nothing \
             was signalled; end it by hand",
            sock.display()
        )));
    };
    if pid.as_raw() == std::process::id() {
        return Err(is_this_process(name, pid.as_raw()));
    }
    kill_daemon_process(pid, force)?;
    for _ in 0..50 {
        if !probe_or_cleanup_stale_socket(sock) {
            return Ok(true);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Err(io::Error::other(format!("daemon '{name}' (PID {}) still answers on {}", pid.as_raw(), sock.display())))
}

/// Default wait for `SIGKILL` to release a daemon's flock before marking it `abandoned`.
pub const FORCE_STOP_WAIT: Duration = Duration::from_millis(1_000);

/// Outcome of [`kill_or_abandon_daemon`] (I2 of `docs/plans/session-isolation.md`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AbandonResult {
    /// No live daemon was found (crashed leftovers cleared).
    NotRunning,
    /// The daemon exited and its lock record was cleared.
    Killed { pid: u32 },
    /// Process survived SIGKILL (e.g. kernel D-state on a dead mount); marked abandoned in registry.
    Abandoned { pid: u32 },
}

/// Stops/kills daemon `name`, waiting up to `wait` for it to exit. If a lock-verified process
/// survives `SIGKILL` (kernel D-state), marks it abandoned in the registry instead of blocking.
pub fn kill_or_abandon_daemon(
    runtime_dir: &Path,
    name: &str,
    force: bool,
    wait: Duration,
) -> io::Result<AbandonResult> {
    validate_safe_name(name)
        .map_err(|e| io::Error::new(ErrorKind::InvalidInput, format!("invalid daemon name: {e}")))?;
    let lock_path = daemon_lock_path_in(runtime_dir, name)?;
    let _ = crate::daemon::supervise::request_stop(runtime_dir, name);
    let clear_failed = || {
        if crate::daemon::supervise::read_supervisor_record(runtime_dir, name)
            .is_some_and(|r| r.state == crate::daemon::supervise::SupState::Failed)
        {
            crate::daemon::supervise::clear_supervisor_record(runtime_dir, name);
        }
    };
    match lock_liveness(&lock_path) {
        DaemonLiveness::Running(rec) => {
            if rec.pid == std::process::id() {
                return Err(is_this_process(name, rec.pid));
            }
            if let Ok(sig_pid) = SignalablePid::try_from(i64::from(rec.pid)) {
                kill_daemon_process(sig_pid, force)?;
            }
            if clear_stale_record(&lock_path, wait) {
                let _ = crate::daemon::process::probe_or_cleanup_stale_socket(&rec.socket_path);
                let _ = crate::daemon::registry::DaemonRegistry::unregister(runtime_dir, name);
                clear_failed();
                if let Ok(p) = crate::daemon::host::host_state_path_in(runtime_dir, name) {
                    crate::daemon::host::remove_host_state(&p);
                }
                Ok(AbandonResult::Killed { pid: rec.pid })
            } else if matches!(lock_liveness(&lock_path), DaemonLiveness::Running(r) if r.pid == rec.pid) {
                // Still holding the lock after SIGKILL (e.g. uninterruptible kernel sleep on a dead mount).
                let _ = crate::daemon::registry::DaemonRegistry::mark_abandoned_entry(runtime_dir, &rec);
                let _ = crate::daemon::session_registry::SessionRegistry::mark_host_abandoned(runtime_dir, name);
                if let Ok(p) = crate::daemon::host::host_state_path_in(runtime_dir, name) {
                    crate::daemon::host::remove_host_state(&p);
                }
                Ok(AbandonResult::Abandoned { pid: rec.pid })
            } else {
                Ok(AbandonResult::Killed { pid: rec.pid })
            }
        }
        _ => {
            let known_pid = crate::daemon::process::session_daemon_socket_path_in(runtime_dir, name)
                .ok()
                .and_then(|s| crate::daemon::process::socket_owner_pid(&s))
                .unwrap_or(0);
            match stop_daemon(runtime_dir, name, force) {
                Ok(true) => Ok(AbandonResult::Killed { pid: known_pid }),
                Ok(false) => Ok(AbandonResult::NotRunning),
                Err(e) => Err(e),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::fs;
    #[cfg(unix)]
    use std::process::Command;
    #[cfg(unix)]
    use crate::daemon::liveness::daemon_liveness;
    #[cfg(unix)]
    use crate::daemon::lock::{acquire_lock, DaemonLockRecord, DaemonLockResult};

    #[cfg(unix)]
    #[test]
    fn stop_daemon_does_not_signal_pid_from_stale_lock() {
        let tmp = crate::secure_fs::short_tempdir();
        let runtime_dir = tmp.path();
        // An unrelated live process whose PID ended up in a lockfile no daemon holds.
        let mut victim = Command::new("sleep").arg("30").spawn().unwrap();
        let lock_path = daemon_lock_path_in(runtime_dir, "stale").unwrap();
        let rec = DaemonLockRecord {
            pid: victim.id(),
            name: "stale".to_string(),
            version: "0".to_string(),
            started_at_ms: 0,
            socket_path: runtime_dir.join("stale.sock"),
        };
        fs::write(&lock_path, rec.to_json()).unwrap();

        let stopped = stop_daemon(runtime_dir, "stale", true).unwrap();
        let survived = victim.try_wait().unwrap().is_none();
        let _ = victim.kill();
        let _ = victim.wait();
        assert!(!stopped, "stale lock must report not_running");
        assert!(survived, "unrelated process must not be signaled");
        assert_eq!(fs::read_to_string(&lock_path).unwrap(), "", "stale record is cleared, file kept");
    }

    #[cfg(unix)]
    #[test]
    fn stop_daemon_treats_flocked_lock_as_live() {
        let tmp = crate::secure_fs::short_tempdir();
        let runtime_dir = tmp.path();
        let sock = runtime_dir.join("live.sock");
        let DaemonLockResult::Acquired(_lock) = acquire_lock(runtime_dir, "live", sock).unwrap() else {
            panic!("expected to acquire fresh lock");
        };
        // Held by this process: recognized as live, never self-signaled, and left intact.
        assert!(stop_daemon(runtime_dir, "live", false).is_err());
        assert!(matches!(daemon_liveness(runtime_dir, "live"), DaemonLiveness::Running(_)));
    }

    #[test]
    fn kill_or_abandon_reports_not_running_and_refuses_self() {
        let tmp = crate::secure_fs::short_tempdir();
        let runtime_dir = tmp.path();
        assert_eq!(
            kill_or_abandon_daemon(runtime_dir, "missing", true, Duration::from_millis(50)).unwrap(),
            AbandonResult::NotRunning
        );
        #[cfg(unix)]
        {
            let sock = runtime_dir.join("self.sock");
            let DaemonLockResult::Acquired(_lock) = acquire_lock(runtime_dir, "self", sock).unwrap() else {
                panic!("expected to acquire lock");
            };
            assert!(kill_or_abandon_daemon(runtime_dir, "self", true, Duration::from_millis(50)).is_err());
        }
    }
}
