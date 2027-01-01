//! Daemon lockfile ownership, PID validation, and flock-based mutual exclusion (`DAEM-05`, `SEC-R01..03`).

use std::collections::BTreeMap;
use std::fs::File;
#[cfg_attr(not(any(unix, windows)), allow(unused_imports))]
use std::io::Read;
use std::io::{self, ErrorKind, Write};
#[cfg(unix)]
use std::io::{Seek, SeekFrom};
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
#[cfg(unix)]
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
#[cfg(any(unix, windows))]
use std::time::Duration;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::api::json::JsonValue;
use crate::daemon::types::{DaemonError, SignalablePid};
#[cfg(unix)]
use crate::secure_fs::private_open_options;
use crate::secure_fs::{ensure_private_dir, validate_safe_name};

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

#[cfg(test)]
mod tests {
    use super::*;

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
}
