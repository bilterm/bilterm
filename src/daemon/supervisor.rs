//! Background Daemon Supervisor & Singleton/Multi-Daemon Lockfile (`DAEM-05`, `DAEM-06`, `SEC-R01..03`).
//!
//! Provides flock-based mutual exclusion with stale PID recovery (`libc::kill(pid, 0)`),
//! graceful stop, and auto-spawn capabilities for Bilterm background daemons.

use std::collections::BTreeMap;
use std::fs::File;
#[cfg_attr(not(unix), allow(unused_imports))] // only the Unix paths use it
use std::io::{self, ErrorKind, Read, Write};
#[cfg(unix)]
use std::io::{Seek, SeekFrom};
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
#[cfg(unix)]
use std::os::unix::io::AsRawFd;
#[cfg(unix)]
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::api::json::JsonValue;
pub use crate::daemon::limits::MemoryLimits;
pub use crate::daemon::restart_policy::RestartMode;
pub use crate::daemon::liveness::{clear_stale_record, daemon_liveness, lock_liveness, DaemonLiveness};
pub use crate::daemon::types::{DaemonError, SignalablePid};
use crate::secure_fs::{ensure_private_dir, validate_safe_name};
#[cfg(unix)]
use crate::secure_fs::private_open_options;

/// Lockfile record written to `<runtime_dir>/daemons/daemon-<name>.lock` or `daemon-singleton.lock`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DaemonLockRecord {
    pub pid: u32,
    pub name: String,
    pub version: String,
    pub started_at_ms: u64,
    pub socket_path: PathBuf,
}

impl DaemonLockRecord {
    /// Serializes this record to compact JSON.
    pub fn to_json(&self) -> String {
        let mut map = BTreeMap::new();
        map.insert("pid".to_string(), JsonValue::Number(self.pid as i64));
        map.insert("name".to_string(), JsonValue::String(self.name.clone()));
        map.insert(
            "version".to_string(),
            JsonValue::String(self.version.clone()),
        );
        map.insert(
            "started_at_ms".to_string(),
            JsonValue::Number(self.started_at_ms as i64),
        );
        map.insert(
            "socket_path".to_string(),
            JsonValue::String(self.socket_path.to_string_lossy().into_owned()),
        );
        JsonValue::Object(map).to_json_string()
    }

    /// Deserializes a record from JSON text.
    pub fn from_json(s: &str) -> Result<Self, String> {
        let val = JsonValue::parse(s).ok_or_else(|| "invalid json in lock record".to_string())?;
        let pid = val
            .get("pid")
            .and_then(|v| v.as_i64())
            .and_then(parse_daemon_pid)
            .ok_or("missing or invalid pid")?;
        let name = val
            .get("name")
            .and_then(|v| v.as_str())
            .ok_or("missing name")?
            .to_string();
        let version = val
            .get("version")
            .and_then(|v| v.as_str())
            .ok_or("missing version")?
            .to_string();
        let started_at_ms = val
            .get("started_at_ms")
            .and_then(|v| v.as_i64())
            .unwrap_or(0) as u64;
        let socket_path = val
            .get("socket_path")
            .and_then(|v| v.as_str())
            .map(PathBuf::from)
            .ok_or("missing socket_path")?;

        Ok(Self {
            pid,
            name,
            version,
            started_at_ms,
            socket_path,
        })
    }

    /// Returns the verified [`SignalablePid`] for this lock record.
    pub fn signalable_pid(&self) -> Result<SignalablePid, DaemonError> {
        SignalablePid::try_from(i64::from(self.pid))
    }
}

/// Result of attempting to acquire a daemon lock.
#[derive(Debug)]
pub enum DaemonLockResult {
    /// Lock was successfully acquired; the caller owns the daemon lifecycle.
    Acquired(DaemonLock),
    /// Lock is already held by a living daemon process.
    AlreadyHeld(DaemonLockRecord),
}

/// RAII handle guarding the open lockfile and its active `flock`.
#[derive(Debug)]
pub struct DaemonLock {
    file: Option<File>,
    record: DaemonLockRecord,
    lock_path: PathBuf,
}

impl DaemonLock {
    /// Returns the active lock record.
    pub fn record(&self) -> &DaemonLockRecord {
        &self.record
    }

    /// Returns the filesystem path to the lockfile.
    pub fn lock_path(&self) -> &Path {
        &self.lock_path
    }

    /// Clears the record while the lock is still held (a clean exit leaves an empty file).
    /// The lockfile is never unlinked: another process may already have it open.
    fn clear_record(&mut self) {
        if let Some(f) = self.file.as_mut() {
            let _ = f.set_len(0);
            let _ = f.sync_all();
        }
    }

    /// Explicitly releases the lock: clears the record, then drops the `flock`.
    pub fn release(mut self) -> io::Result<()> {
        self.clear_record();
        #[cfg(unix)]
        {
            if let Some(ref f) = self.file {
                unsafe {
                    libc::flock(f.as_raw_fd(), libc::LOCK_UN);
                }
            }
        }
        if let Some(mut f) = self.file.take() {
            f.flush()?;
        }
        Ok(())
    }
}

impl Drop for DaemonLock {
    fn drop(&mut self) {
        self.clear_record();
        #[cfg(unix)]
        {
            if let Some(ref f) = self.file {
                unsafe {
                    libc::flock(f.as_raw_fd(), libc::LOCK_UN);
                }
            }
        }
    }
}

/// Result of ensuring a daemon is running.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DaemonStartResult {
    /// Fresh daemon was spawned and is ready.
    Started { pid: u32, socket_path: PathBuf },
    /// Daemon was already running and ready.
    AlreadyRunning { pid: u32, socket_path: PathBuf },
}

/// Resolves the lockfile path for `name` inside `<runtime_dir>/daemons/`.
pub fn daemon_lock_path_in(runtime_dir: &Path, name: &str) -> io::Result<PathBuf> {
    validate_safe_name(name)
        .map_err(|e| io::Error::new(ErrorKind::InvalidInput, format!("invalid daemon name: {e}")))?;

    let daemons_dir = runtime_dir.join("daemons");
    ensure_private_dir(&daemons_dir)?;

    let filename = if name == "default" {
        "daemon-singleton.lock".to_string()
    } else {
        format!("daemon-{name}.lock")
    };

    Ok(daemons_dir.join(filename))
}

/// Validates a lockfile PID as a signalable process id: `1 < pid <= i32::MAX`.
///
/// Rejects `0`/negative values (which `kill(2)` interprets as process groups or "all
/// processes") and `1` (init), plus anything that would overflow `pid_t`.
pub fn parse_daemon_pid(raw: i64) -> Option<u32> {
    SignalablePid::try_from(raw).ok().map(|p| p.as_raw())
}

/// Probes whether `pid` is currently alive (`libc::kill(pid, 0)`).
pub fn check_pid_alive(pid: u32) -> bool {
    let Ok(sig_pid) = SignalablePid::try_from(i64::from(pid)) else {
        return false;
    };
    check_signalable_pid_alive(sig_pid)
}

/// Probes whether `pid` is currently alive (`libc::kill(pid, 0)`).
///
/// Guaranteed at compile time to never pass `0`, `-1`, or `1` to `libc::kill`.
pub fn check_signalable_pid_alive(pid: SignalablePid) -> bool {
    #[cfg(unix)]
    {
        let ret = unsafe { libc::kill(pid.as_raw() as libc::pid_t, 0) };
        if ret == 0 {
            !crate::daemon::liveness::pid_is_zombie(pid.as_raw())
        } else {
            let err = io::Error::last_os_error();
            err.raw_os_error() != Some(libc::ESRCH)
        }
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        false
    }
}

/// Returns the current unix time in milliseconds.
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// Attempts to acquire the exclusive lock for daemon `name` in `runtime_dir`.
///
/// If the lock is held by a live PID, returns [`DaemonLockResult::AlreadyHeld`].
/// If the lockfile exists but the recorded PID is dead (`ESRCH`), performs stale-PID
/// lock recovery: cleans up any stale socket and re-acquires the lock (`DAEM-05`).
pub fn acquire_lock(
    runtime_dir: &Path,
    name: &str,
    socket_path: PathBuf,
) -> io::Result<DaemonLockResult> {
    let lock_path = daemon_lock_path_in(runtime_dir, name)?;

    #[cfg(unix)]
    {
        let mut open_opts = private_open_options();
        open_opts.read(true).write(true).create(true);
        open_opts.custom_flags(libc::O_NOFOLLOW);

        let mut file = open_opts.open(&lock_path)?;
        let fd = file.as_raw_fd();
        // A liveness probe holds a shared lock for microseconds: retry before giving up.
        let mut flock_res = unsafe { libc::flock(fd, libc::LOCK_EX | libc::LOCK_NB) };
        for _ in 0..5 {
            if flock_res == 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
            flock_res = unsafe { libc::flock(fd, libc::LOCK_EX | libc::LOCK_NB) };
        }
        if flock_res == 0 {
            // Flock acquired. Check if prior dead daemon left a stale socket.
            let mut old_content = String::new();
            let _ = file.read_to_string(&mut old_content);
            // We own the lock now; only sockets nobody answers on are removed.
            if let Ok(old_rec) = DaemonLockRecord::from_json(&old_content) {
                let _ = crate::daemon::process::probe_or_cleanup_stale_socket(&old_rec.socket_path);
            }
            let _ = crate::daemon::process::probe_or_cleanup_stale_socket(&socket_path);

            // Truncate and write fresh record.
            let record = DaemonLockRecord {
                pid: std::process::id(),
                name: name.to_string(),
                version: env!("CARGO_PKG_VERSION").to_string(),
                started_at_ms: now_ms(),
                socket_path,
            };
            file.set_len(0)?;
            file.seek(SeekFrom::Start(0))?;
            file.write_all(record.to_json().as_bytes())?;
            file.sync_all()?;
            return Ok(DaemonLockResult::Acquired(DaemonLock {
                file: Some(file),
                record,
                lock_path,
            }));
        }

        // The lock is held, and a held lock is a live daemon (PIDs are not consulted).
        let mut content = String::new();
        let _ = file.read_to_string(&mut content);
        if let Ok(rec) = DaemonLockRecord::from_json(&content) {
            return Ok(DaemonLockResult::AlreadyHeld(rec));
        }
    }

    #[cfg(windows)]
    {
        // A liveness probe holds the file for microseconds: retry before giving up.
        let mut opened = crate::daemon::liveness::open_exclusive_writer(&lock_path, true)?;
        for _ in 0..5 {
            if opened.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
            opened = crate::daemon::liveness::open_exclusive_writer(&lock_path, true)?;
        }
        if let Some(mut file) = opened {
            let record = DaemonLockRecord {
                pid: std::process::id(),
                name: name.to_string(),
                version: env!("CARGO_PKG_VERSION").to_string(),
                started_at_ms: now_ms(),
                socket_path,
            };
            file.set_len(0)?;
            file.write_all(record.to_json().as_bytes())?;
            file.sync_all()?;
            return Ok(DaemonLockResult::Acquired(DaemonLock { file: Some(file), record, lock_path }));
        }
        // Another process holds the write handle, and a held lock is a live daemon.
        let mut content = String::new();
        let _ = File::open(&lock_path).and_then(|mut f| f.read_to_string(&mut content));
        if let Ok(rec) = DaemonLockRecord::from_json(&content) {
            return Ok(DaemonLockResult::AlreadyHeld(rec));
        }
    }

    #[cfg(not(any(unix, windows)))]
    {
        let _ = &socket_path;
    }

    Err(io::Error::new(
        ErrorKind::WouldBlock,
        format!("unable to acquire daemon lock on {:?}", lock_path),
    ))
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

/// [`spawn_daemon_full`] plus a `soft` memory limit in bytes (host-ptys hosts only; throttles or
/// warns, never kills).
#[allow(clippy::too_many_arguments)]
pub fn spawn_daemon_soft(exe: &Path, runtime_dir: &Path, name: &str, mode: RestartMode, mem: MemoryLimits, host_ptys: bool, attach: bool, soft: Option<u64>) -> io::Result<(u32, PathBuf)> {
    let mem = mem.validate().map_err(|e| io::Error::new(ErrorKind::InvalidInput, e))?;
    validate_safe_name(name)
        .map_err(|e| io::Error::new(ErrorKind::InvalidInput, format!("invalid daemon name: {e}")))?;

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
    if host_ptys {
        cmd.arg("--host-ptys");
        if attach {
            cmd.arg("--attach");
        }
        if let Some(soft) = soft {
            cmd.args(["--memory-soft", &soft.to_string()]);
        }
    }
    cmd.arg("--runtime-dir")
        .arg(runtime_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    #[cfg(unix)]
    {
        if host_ptys {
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
/// an already-running daemon are not changed.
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
    let (supervisor_pid, _) = spawn_daemon_soft(exe, runtime_dir, name, mode, mem, host_ptys, attach, soft)?;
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
    #[cfg_attr(not(unix), allow(unused_imports))] // only the Unix paths use it
    use std::fs;

    fn record_json(pid: &str) -> String {
        format!(r#"{{"pid":{pid},"name":"t","version":"0","started_at_ms":0,"socket_path":"/x.sock"}}"#)
    }

    #[test]
    fn parse_daemon_pid_rejects_unsafe_values() {
        assert_eq!(parse_daemon_pid(0), None);
        assert_eq!(parse_daemon_pid(-1), None);
        assert_eq!(parse_daemon_pid(1), None);
        assert_eq!(parse_daemon_pid(i64::from(i32::MAX) + 1), None);
        assert_eq!(parse_daemon_pid(i64::MAX), None);
        assert_eq!(parse_daemon_pid(4242), Some(4242));
        assert_eq!(parse_daemon_pid(i64::from(i32::MAX)), Some(i32::MAX as u32));
        assert!(!check_pid_alive(u32::MAX));
    }

    #[test]
    fn lock_record_rejects_invalid_pids() {
        for bad in ["0", "-1", "1", "4294967295", "99999999999", "\"garbage\"", "null"] {
            assert!(DaemonLockRecord::from_json(&record_json(bad)).is_err(), "pid {bad}");
        }
        assert_eq!(DaemonLockRecord::from_json(&record_json("4242")).unwrap().pid, 4242);
    }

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

    #[cfg(unix)]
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
