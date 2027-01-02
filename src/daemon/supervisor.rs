//! Background Daemon Supervisor & Singleton/Multi-Daemon Lockfile (`DAEM-05`, `DAEM-06`, `SEC-R01..03`).
//!
//! Spawns supervised Bilterm background daemons and ensures they are ready. Lockfile ownership
//! and stop/kill/abandon primitives live in [`super::lock`] and [`super::lifecycle`] and are
//! re-exported here for backward compatibility.

use std::io::{self, ErrorKind};
#[cfg(unix)]
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

pub use crate::daemon::limits::MemoryLimits;
pub use crate::daemon::liveness::{clear_stale_record, daemon_liveness, lock_liveness, DaemonLiveness};
pub use crate::daemon::restart_policy::RestartMode;
pub use crate::daemon::types::{DaemonError, SignalablePid};
use crate::secure_fs::{ensure_private_dir, validate_safe_name};

pub use super::lifecycle::*;
pub use super::lock::*;

/// Result of ensuring a daemon is running.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DaemonStartResult {
    /// Fresh daemon was spawned and is ready.
    Started { pid: u32, socket_path: PathBuf },
    /// Daemon was already running and ready.
    AlreadyRunning { pid: u32, socket_path: PathBuf },
}

/// Resolves the daemon runtime dir: `BILTERM_RUNTIME_DIR` (absolute) if set, else the
/// process-wide private runtime dir. Lets a spawned child share its parent's `runtime_dir`.
pub fn resolve_runtime_dir() -> io::Result<PathBuf> {
    if let Some(v) = std::env::var_os("BILTERM_RUNTIME_DIR") {
        let p = PathBuf::from(v);
        if p.is_absolute() {
            ensure_private_dir(&p)?;
            return Ok(p);
        }
    }
    crate::secure_fs::private_runtime_dir()
}

/// Spawns a background detached daemon process for `name` using the default runtime dir.
pub fn spawn_daemon(name: &str) -> io::Result<PathBuf> {
    let dir = resolve_runtime_dir()?;
    spawn_daemon_in(&dir, name).map(|(_, p)| p)
}

/// Convenience wrapper returning the child PID and socket path (default runtime dir).
pub fn spawn_daemon_with_pid(name: &str) -> io::Result<(u32, PathBuf)> {
    let dir = resolve_runtime_dir()?;
    spawn_daemon_in(&dir, name)
}

/// Spawns a detached supervisor (which owns the daemon `Child`) for `name`, restart policy
/// `never`. Returns `(supervisor_pid, socket_path)`: the pid is the SUPERVISOR's, display-only;
/// never signal it. The daemon pid comes from the lock/registry once the socket is up.
pub fn spawn_daemon_in(runtime_dir: &Path, name: &str) -> io::Result<(u32, PathBuf)> {
    spawn_daemon_with(&crate::daemon::process::running_exe()?, runtime_dir, name, RestartMode::Never)
}

/// [`spawn_daemon_in`] with an explicit executable and restart policy.
pub fn spawn_daemon_with(exe: &Path, runtime_dir: &Path, name: &str, mode: RestartMode) -> io::Result<(u32, PathBuf)> {
    spawn_daemon_limited(exe, runtime_dir, name, mode, MemoryLimits::default())
}

/// [`spawn_daemon_with`] with memory limits handed to the supervisor (P4 / C2).
pub fn spawn_daemon_limited(exe: &Path, runtime_dir: &Path, name: &str, mode: RestartMode, mem: MemoryLimits) -> io::Result<(u32, PathBuf)> {
    spawn_daemon_opts(exe, runtime_dir, name, mode, mem, false)
}

/// [`spawn_daemon_limited`] plus `host_ptys`: the daemon owns real PTYs (`--headless --host-ptys`).
pub fn spawn_daemon_opts(exe: &Path, runtime_dir: &Path, name: &str, mode: RestartMode, mem: MemoryLimits, host_ptys: bool) -> io::Result<(u32, PathBuf)> {
    spawn_daemon_full(exe, runtime_dir, name, mode, mem, host_ptys, false)
}

/// [`spawn_daemon_opts`] plus `attach`: the host also serves the attach protocol (`--host-ptys --attach`).
pub fn spawn_daemon_full(exe: &Path, runtime_dir: &Path, name: &str, mode: RestartMode, mem: MemoryLimits, host_ptys: bool, attach: bool) -> io::Result<(u32, PathBuf)> {
    spawn_daemon_soft(exe, runtime_dir, name, mode, mem, host_ptys, attach, None)
}

/// Optional settings for a newly spawned daemon or session host.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SpawnOptions {
    pub host_ptys: bool,
    pub attach: bool,
    pub soft_limit: Option<u64>,
    pub session_owner: Option<String>,
    pub generation: Option<u64>,
}

/// [`spawn_daemon_full`] plus a `soft` memory limit in bytes (host-ptys hosts only; throttles or
/// warns, never kills).
#[allow(clippy::too_many_arguments)]
pub fn spawn_daemon_soft(exe: &Path, runtime_dir: &Path, name: &str, mode: RestartMode, mem: MemoryLimits, host_ptys: bool, attach: bool, soft: Option<u64>) -> io::Result<(u32, PathBuf)> {
    spawn_daemon_configured(
        exe,
        runtime_dir,
        name,
        mode,
        mem,
        &SpawnOptions { host_ptys, attach, soft_limit: soft, ..Default::default() },
    )
}

/// Spawns a supervised daemon with full [`SpawnOptions`] (including optional session owner and
/// generation metadata).
pub fn spawn_daemon_configured(
    exe: &Path,
    runtime_dir: &Path,
    name: &str,
    mode: RestartMode,
    mem: MemoryLimits,
    opts: &SpawnOptions,
) -> io::Result<(u32, PathBuf)> {
    let mem = mem.validate().map_err(|e| io::Error::new(ErrorKind::InvalidInput, e))?;
    validate_safe_name(name)
        .map_err(|e| io::Error::new(ErrorKind::InvalidInput, format!("invalid daemon name: {e}")))?;
    let gen_str = opts.generation.map(|g| g.to_string());
    let owner = crate::daemon::session_registry::parse_session_owner_args(
        opts.session_owner.as_deref(),
        gen_str.as_deref(),
    )
    .map_err(|e| io::Error::new(ErrorKind::InvalidInput, e))?;
    if opts.host_ptys && owner.is_some() {
        crate::daemon::session_registry::validate_host_socket_paths(runtime_dir, name)
            .map_err(|e| io::Error::new(ErrorKind::InvalidInput, e))?;
    }

    let sock_path = crate::daemon::process::session_daemon_socket_path_in(runtime_dir, name)?;
    // A new start supersedes any earlier deliberate stop and acknowledges a tripped breaker.
    crate::daemon::supervise::clear_stop_request(runtime_dir, name);
    crate::daemon::supervise::clear_supervisor_record(runtime_dir, name);

    let mut cmd = Command::new(exe);
    cmd.args(["supervisor", "--name", name, "--restart", mode.as_str()]);
    if let Some(max) = mem.max_bytes {
        cmd.args(["--memory-max", &max.to_string()]);
    }
    if let Some(high) = mem.high_bytes {
        cmd.args(["--memory-high", &high.to_string()]);
    }
    if opts.host_ptys {
        cmd.arg("--host-ptys");
        if opts.attach {
            cmd.arg("--attach");
        }
        if let Some(soft) = opts.soft_limit {
            cmd.args(["--memory-soft", &soft.to_string()]);
        }
    }
    if let Some((sess, gen_opt)) = owner {
        cmd.arg(format!("--session-owner={sess}"));
        if let Some(g) = gen_opt {
            cmd.arg(format!("--generation={g}"));
        }
    }
    cmd.arg("--runtime-dir")
        .arg(runtime_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    #[cfg(unix)]
    {
        if opts.host_ptys {
            // A host outlives every terminal and login shell: its own session, no controlling tty.
            crate::daemon::process::detach_session(&mut cmd);
        } else {
            cmd.process_group(0);
        }
    }

    let mut child = cmd.spawn()?;
    let pid = child.id();
    // Reap the supervisor if it exits while this process lives (the daemon's own exit status is
    // captured by the supervisor, which owns that Child and publishes it for `daemon list`).
    std::thread::Builder::new()
        .name("supervisor-reaper".to_string())
        .spawn(move || {
            let _ = child.wait();
        })?;
    Ok((pid, sock_path))
}

/// How long a start waits for a new daemon's socket. A host start (supervisor, then the host,
/// config, first shell) took over 3 s, the old fixed limit, on a loaded machine (debug build,
/// parallel tests); a dead supervisor ends the wait early, so this only bounds a slow start.
const STARTUP_READY_WAIT: Duration = Duration::from_secs(20);

/// Ensures the daemon for `name` is running. Returns `AlreadyRunning` or `Started`.
/// The returned PID is always a real signalable PID (`> 1`), never `0`.
pub fn ensure_started(runtime_dir: &Path, name: &str) -> io::Result<DaemonStartResult> {
    ensure_started_with(runtime_dir, name, RestartMode::Never)
}

/// [`ensure_started`] with an explicit restart policy for a newly spawned supervisor. The policy
/// of an already-running daemon is not changed.
pub fn ensure_started_with(runtime_dir: &Path, name: &str, mode: RestartMode) -> io::Result<DaemonStartResult> {
    ensure_started_limited(runtime_dir, name, mode, MemoryLimits::default())
}

/// [`ensure_started_with`] plus memory limits for a newly spawned supervisor (P4 / C2). Limits of
/// an already-running daemon is not changed.
pub fn ensure_started_limited(runtime_dir: &Path, name: &str, mode: RestartMode, mem: MemoryLimits) -> io::Result<DaemonStartResult> {
    ensure_started_exe_limited(&crate::daemon::process::running_exe()?, runtime_dir, name, mode, mem)
}

/// [`ensure_started_with`] for an explicit executable (tests point this at the real binary).
pub fn ensure_started_exe(exe: &Path, runtime_dir: &Path, name: &str, mode: RestartMode) -> io::Result<DaemonStartResult> {
    ensure_started_exe_limited(exe, runtime_dir, name, mode, MemoryLimits::default())
}

/// [`ensure_started_exe`] plus memory limits.
pub fn ensure_started_exe_limited(exe: &Path, runtime_dir: &Path, name: &str, mode: RestartMode, mem: MemoryLimits) -> io::Result<DaemonStartResult> {
    ensure_started_exe_opts(exe, runtime_dir, name, mode, mem, false)
}

/// [`ensure_started_limited`] plus `host_ptys` (the host owns real PTYs; applies to a new spawn only).
pub fn ensure_started_opts(runtime_dir: &Path, name: &str, mode: RestartMode, mem: MemoryLimits, host_ptys: bool) -> io::Result<DaemonStartResult> {
    ensure_started_exe_opts(&crate::daemon::process::running_exe()?, runtime_dir, name, mode, mem, host_ptys)
}

/// [`ensure_started_exe_limited`] plus `host_ptys`.
pub fn ensure_started_exe_opts(exe: &Path, runtime_dir: &Path, name: &str, mode: RestartMode, mem: MemoryLimits, host_ptys: bool) -> io::Result<DaemonStartResult> {
    ensure_started_exe_full(exe, runtime_dir, name, mode, mem, host_ptys, false)
}

/// [`ensure_started_exe_opts`] plus `attach` (a new spawn serves the attach protocol).
pub fn ensure_started_exe_full(exe: &Path, runtime_dir: &Path, name: &str, mode: RestartMode, mem: MemoryLimits, host_ptys: bool, attach: bool) -> io::Result<DaemonStartResult> {
    ensure_started_exe_soft(exe, runtime_dir, name, mode, mem, host_ptys, attach, None)
}

/// [`ensure_started_exe_full`] plus a soft memory limit (bytes) for a newly spawned host.
#[allow(clippy::too_many_arguments)]
pub fn ensure_started_exe_soft(exe: &Path, runtime_dir: &Path, name: &str, mode: RestartMode, mem: MemoryLimits, host_ptys: bool, attach: bool, soft: Option<u64>) -> io::Result<DaemonStartResult> {
    ensure_started_exe_configured(
        exe,
        runtime_dir,
        name,
        mode,
        mem,
        &SpawnOptions { host_ptys, attach, soft_limit: soft, ..Default::default() },
    )
}

/// Ensures daemon `name` is running with full [`SpawnOptions`] (including optional session owner
/// and generation metadata).
pub fn ensure_started_exe_configured(
    exe: &Path,
    runtime_dir: &Path,
    name: &str,
    mode: RestartMode,
    mem: MemoryLimits,
    opts: &SpawnOptions,
) -> io::Result<DaemonStartResult> {
    mem.validate().map_err(|e| io::Error::new(ErrorKind::InvalidInput, e))?;
    validate_safe_name(name)
        .map_err(|e| io::Error::new(ErrorKind::InvalidInput, format!("invalid daemon name: {e}")))?;

    let sock_path = crate::daemon::process::session_daemon_socket_path_in(runtime_dir, name)?;
    let lock_path = daemon_lock_path_in(runtime_dir, name)?;

    // An abandoned host still holds its lock (e.g. kernel D-state after SIGKILL): never report it
    // as AlreadyRunning or block waiting on its dead socket.
    if let Some(e) = crate::daemon::registry::DaemonRegistry::list_active(runtime_dir)
        .into_iter()
        .find(|e| e.name == name && e.abandoned)
    {
        return Err(io::Error::new(
            ErrorKind::WouldBlock,
            format!(
                "daemon '{name}' is abandoned (PID {} still holds its lock after SIGKILL); start a replacement under a new name with `bilterm daemon new --host-ptys` until it exits",
                e.pid
            ),
        ));
    }

    // Already running per lockfile?
    if let DaemonLiveness::Running(record) = lock_liveness(&lock_path)
        && crate::daemon::process::probe_or_cleanup_stale_socket(&sock_path)
    {
        return Ok(DaemonStartResult::AlreadyRunning {
            pid: record.pid,
            socket_path: sock_path,
        });
    }
    // Already running per registry (json or synthesized)?
    if let Some(e) = crate::daemon::registry::DaemonRegistry::list_active(runtime_dir)
        .into_iter()
        .find(|e| e.name == name && parse_daemon_pid(i64::from(e.pid)).is_some())
        && crate::daemon::process::probe_or_cleanup_stale_socket(&e.socket_path)
    {
        return Ok(DaemonStartResult::AlreadyRunning {
            pid: e.pid,
            socket_path: e.socket_path,
        });
    }

    // A supervisor that is between crash and respawn already owns this name: do not race it.
    if let Some(rec) = crate::daemon::supervise::read_supervisor_record(runtime_dir, name)
        && rec.state == crate::daemon::supervise::SupState::Backoff
        && check_pid_alive(rec.supervisor_pid)
    {
        return Err(io::Error::new(
            ErrorKind::WouldBlock,
            format!("daemon '{name}' is restarting after a crash (supervisor PID {}); `daemon stop {name}` cancels it", rec.supervisor_pid),
        ));
    }
    let (supervisor_pid, _) = spawn_daemon_configured(exe, runtime_dir, name, mode, mem, opts)?;
    let start = Instant::now();
    let mut supervisor_gone = false;
    while start.elapsed() < STARTUP_READY_WAIT {
        std::thread::sleep(Duration::from_millis(25));
        if !crate::daemon::process::probe_or_cleanup_stale_socket(&sock_path) {
            // Fail fast once the supervisor is gone (one last probe after it went): nothing
            // will bind the socket any more.
            if supervisor_gone {
                return Err(io::Error::other(format!("daemon '{name}' exited before its socket was ready (supervisor PID {supervisor_pid})")));
            }
            supervisor_gone = !check_pid_alive(supervisor_pid);
            continue;
        }
        let pid = match lock_liveness(&lock_path) {
            DaemonLiveness::Running(r) => Some(r.pid),
            _ => None,
        }
            .or_else(|| {
                crate::daemon::registry::DaemonRegistry::list_active(runtime_dir)
                    .into_iter()
                    .find(|e| e.name == name && parse_daemon_pid(i64::from(e.pid)).is_some())
                    .map(|e| e.pid)
            })
            .or_else(|| {
                crate::daemon::supervise::read_supervisor_record(runtime_dir, name)
                    .and_then(|r| r.daemon_pid)
                    .filter(|p| parse_daemon_pid(i64::from(*p)).is_some())
            });
        // Socket answered but no verified daemon pid yet: keep waiting rather than guess one.
        let Some(pid) = pid else { continue };
        // Make sure the registry holds a real record for this daemon.
        let registered = crate::daemon::registry::DaemonRegistry::list_active(runtime_dir)
            .iter()
            .any(|e| e.name == name && e.pid == pid);
        if !registered {
            let _ = crate::daemon::registry::DaemonRegistry::register(
                runtime_dir,
                &crate::daemon::registry::DaemonRegistryEntry {
                    id: format!("daemon-{name}-{pid}"),
                    name: name.to_string(),
                    pid,
                    version: env!("CARGO_PKG_VERSION").to_string(),
                    started_at_ms: now_ms(),
                    socket_path: sock_path.clone(),
                    sessions_count: 1,
                    panes_count: 0,
                    agents_count: 0,
                    last_heartbeat_ms: now_ms(),
                    host_ptys: Some(opts.host_ptys),
                    session_name: opts.session_owner.clone(),
                    generation: opts.generation,
                    ..Default::default()
                },
            );
        }
        return Ok(DaemonStartResult::Started {
            pid,
            socket_path: sock_path,
        });
    }

    Err(io::Error::new(
        ErrorKind::TimedOut,
        format!("timed out after {}s waiting for daemon '{name}' socket to become ready", STARTUP_READY_WAIT.as_secs()),
    ))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn ensure_started_refuses_abandoned_entry_instead_of_already_running() {
        let tmp = crate::secure_fs::short_tempdir();
        let runtime_dir = tmp.path();
        let sock = runtime_dir.join("stuck.sock");
        let DaemonLockResult::Acquired(lock) = acquire_lock(runtime_dir, "stuck", sock).unwrap() else {
            panic!("expected to acquire lock");
        };
        crate::daemon::registry::DaemonRegistry::mark_abandoned_entry(runtime_dir, lock.record()).unwrap();
        let err = ensure_started_exe(Path::new("/nonexistent"), runtime_dir, "stuck", RestartMode::Never).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::WouldBlock);
        assert!(err.to_string().contains("abandoned"), "{err}");
    }
}
