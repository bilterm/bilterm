//! End-to-end integration tests for Session Isolation I2 (main-loop heartbeat, `not-responding` /
//! `abandoned` states, `kill_or_abandon_daemon`, and surface parity across CLI, `:daemon`, RPC,
//! and the floating daemon window).
//!
//! Isolation: every test uses a private short tempdir via `BILTERM_RUNTIME_DIR` (under a
//! process-wide env lock) and only ever signals its own spawned child PIDs.

#![cfg(unix)]

mod common;

use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use bilterm::api::json::JsonValue;
use bilterm::cli::daemon_cmd::{self, DaemonCmd};
use bilterm::colon_command::{execute_wm_colon_command, parse_colon_command};
use bilterm::daemon::heartbeat::NOT_RESPONDING_AFTER_MS;
use bilterm::daemon::list_view::{collect_rows, row_for};
use bilterm::daemon::process::session_daemon_socket_path_in;
use bilterm::daemon::registry::{DaemonRegistry, DaemonRegistryEntry};
use bilterm::daemon::restart_live::{restart_live, rpc_call};
use bilterm::daemon::supervisor::{
    acquire_lock, ensure_started_exe, kill_or_abandon_daemon, AbandonResult, DaemonLockResult,
    RestartMode, FORCE_STOP_WAIT,
};
use bilterm::wm::WindowManager;

static ENV_LOCK: Mutex<()> = Mutex::new(());

struct IsolatedDir {
    _lock: MutexGuard<'static, ()>,
    dir: tempfile::TempDir,
    prev: Vec<(&'static str, Option<OsString>)>,
}

impl IsolatedDir {
    fn new() -> Self {
        let lock = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let dir = common::short_tempdir();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let keys = ["BILTERM_RUNTIME_DIR", "XDG_RUNTIME_DIR", "TMPDIR"];
        let prev = keys.iter().map(|k| (*k, std::env::var_os(k))).collect();
        // SAFETY: serialized by ENV_LOCK; restored in Drop.
        unsafe {
            for k in keys {
                std::env::set_var(k, dir.path());
            }
        }
        Self { _lock: lock, dir, prev }
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }
}

impl Drop for IsolatedDir {
    fn drop(&mut self) {
        // SAFETY: serialized by ENV_LOCK still held in `_lock`.
        unsafe {
            for (k, v) in &self.prev {
                match v {
                    Some(v) => std::env::set_var(k, v),
                    None => std::env::remove_var(k),
                }
            }
        }
    }
}

/// Ensures a spawned child is resumed (in case of SIGSTOP), killed, and reaped on drop.
struct ChildGuard {
    child: Child,
    reaped: bool,
}

impl ChildGuard {
    fn new(child: Child) -> Self {
        Self { child, reaped: false }
    }

    fn pid(&self) -> u32 {
        self.child.id()
    }

    fn signal(&self, sig: libc::c_int) {
        let pid = self.child.id();
        assert!(pid > 1 && pid <= i32::MAX as u32);
        // SAFETY: plain kill(2) of our own spawned child PID.
        unsafe {
            libc::kill(pid as libc::pid_t, sig);
        }
    }

    fn wait_exit(&mut self, timeout: Duration) -> bool {
        let ok = common::wait_until(timeout, || self.child.try_wait().ok().flatten().is_some());
        if ok {
            self.reaped = true;
        }
        ok
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if !self.reaped {
            // Resume first in case the test stopped the child, then kill and reap.
            self.signal(libc::SIGCONT);
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

fn spawn_daemon(runtime_dir: &Path, name: &str) -> (ChildGuard, std::path::PathBuf) {
    let sock = session_daemon_socket_path_in(runtime_dir, name).unwrap();
    let child = Command::new(env!("CARGO_BIN_EXE_bilterm"))
        .args(["--daemon", "--name", name, "-l", &format!("unix:{}", sock.display())])
        .env("BILTERM_RUNTIME_DIR", runtime_dir)
        .env("XDG_RUNTIME_DIR", runtime_dir)
        .env("TMPDIR", runtime_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn bilterm --daemon");
    (ChildGuard::new(child), sock)
}

fn wait_daemon_running(runtime_dir: &Path, name: &str, sock: &Path, expected_pid: u32) {
    let ok = common::wait_until(Duration::from_secs(15), || {
        let r = row_for(runtime_dir, name);
        r.status == "running"
            && r.pid == Some(expected_pid)
            && r.last_heartbeat_ms.is_some()
            && rpc_call(sock, "daemon.status", &format!(r#"{{"name":"{name}"}}"#), Duration::from_secs(1)).is_ok()
    });
    assert!(ok, "daemon '{name}' (pid {expected_pid}) did not start with heartbeat in time: {:?}", row_for(runtime_dir, name));
}

#[test]
fn sigstop_transitions_only_stopped_daemon_to_not_responding_and_recovers() {
    let rt = IsolatedDir::new();
    let dir = rt.path();
    let (mut hb_daemon, hb_sock) = spawn_daemon(dir, "i2-hb");
    let (mut ok_daemon, ok_sock) = spawn_daemon(dir, "i2-ok");
    let hb_pid = hb_daemon.pid();
    let ok_pid = ok_daemon.pid();
    wait_daemon_running(dir, "i2-hb", &hb_sock, hb_pid);
    wait_daemon_running(dir, "i2-ok", &ok_sock, ok_pid);

    // Freeze only i2-hb with SIGSTOP; its main-loop heartbeat stops advancing.
    hb_daemon.signal(libc::SIGSTOP);

    let went_stale = common::wait_until(Duration::from_secs(10), || {
        let r = row_for(dir, "i2-hb");
        r.status == "not-responding" && r.heartbeat_age_ms.is_some_and(|a| a >= NOT_RESPONDING_AFTER_MS)
    });
    assert!(went_stale, "i2-hb did not turn not-responding after SIGSTOP: {:?}", row_for(dir, "i2-hb"));

    // i2-ok stays healthy and responsive while i2-hb is frozen.
    let ok_start = Instant::now();
    let ok_rpc = rpc_call(&ok_sock, "daemon.status", r#"{"name":"i2-ok"}"#, Duration::from_secs(2)).expect("i2-ok answers");
    assert!(ok_start.elapsed() < Duration::from_millis(500), "i2-ok latency too high: {:?}", ok_start.elapsed());
    assert_eq!(ok_rpc.get("status").and_then(JsonValue::as_str), Some("running"));
    assert_eq!(ok_rpc.get("pid").and_then(JsonValue::as_i64), Some(i64::from(ok_pid)));

    // Cross-surface check: RPC (on i2-ok querying i2-hb), CLI status/list, :daemon status, daemon window.
    let hb_rpc = rpc_call(&ok_sock, "daemon.status", r#"{"name":"i2-hb"}"#, Duration::from_secs(2)).expect("rpc status for i2-hb");
    assert_eq!(hb_rpc.get("status").and_then(JsonValue::as_str), Some("not-responding"));
    assert_eq!(hb_rpc.get("abandoned").and_then(JsonValue::as_bool), Some(false));
    assert!(hb_rpc.get("heartbeat_age_ms").and_then(JsonValue::as_i64).is_some_and(|a| a >= NOT_RESPONDING_AFTER_MS as i64));

    let (cli_txt, cli_code) = daemon_cmd::run(&DaemonCmd::Status { name: "i2-hb".into(), json: false }, dir);
    assert_eq!(cli_code, 3);
    assert!(cli_txt.contains("not responding"), "{cli_txt}");

    let (cli_json, cli_jcode) = daemon_cmd::run(&DaemonCmd::List { json: true }, dir);
    assert_eq!(cli_jcode, 0);
    assert!(cli_json.contains(r#""status":"not-responding""#), "{cli_json}");

    let mut wm = WindowManager::new_headless(30, 100);
    let cmd = parse_colon_command(":daemon status i2-hb").unwrap().unwrap();
    execute_wm_colon_command(&mut wm, cmd);
    let cdata = wm.take_command_data().expect("colon data");
    assert!(cdata.contains(r#""status":"not-responding""#), "{cdata}");
    assert!(wm.daemon_window().status_line.contains("1 not responding"), "{}", wm.daemon_window().status_line);
    let win_entry = wm.daemon_window().entries.iter().find(|e| e.name == "i2-hb").unwrap();
    assert_eq!(win_entry.supervisor_state, Some("not-responding"));
    assert!(!win_entry.running);

    // Resume i2-hb: main loop beats again, flusher persists it, status returns to running.
    hb_daemon.signal(libc::SIGCONT);
    let recovered = common::wait_until(Duration::from_secs(8), || {
        row_for(dir, "i2-hb").status == "running"
            && rpc_call(&hb_sock, "daemon.status", r#"{"name":"i2-hb"}"#, Duration::from_secs(1)).is_ok()
    });
    assert!(recovered, "i2-hb did not recover after SIGCONT: {:?}", row_for(dir, "i2-hb"));

    // Force stop via kill_or_abandon_daemon works even on a SIGSTOP'd daemon and leaves i2-ok untouched.
    hb_daemon.signal(libc::SIGSTOP);
    let killed = kill_or_abandon_daemon(dir, "i2-hb", true, FORCE_STOP_WAIT).expect("kill_or_abandon");
    assert_eq!(killed, AbandonResult::Killed { pid: hb_pid });
    assert!(hb_daemon.wait_exit(Duration::from_secs(5)));

    assert_eq!(row_for(dir, "i2-ok").pid, Some(ok_pid));
    assert_eq!(row_for(dir, "i2-ok").status, "running");

    assert_eq!(kill_or_abandon_daemon(dir, "i2-ok", true, FORCE_STOP_WAIT).unwrap(), AbandonResult::Killed { pid: ok_pid });
    assert!(ok_daemon.wait_exit(Duration::from_secs(5)));
}

#[test]
fn abandoned_state_propagates_across_surfaces_and_blocks_restart_or_already_running() {
    let rt = IsolatedDir::new();
    let dir = rt.path();
    let sock = session_daemon_socket_path_in(dir, "i2-ab").unwrap();
    let DaemonLockResult::Acquired(lock) = acquire_lock(dir, "i2-ab", sock.clone()).unwrap() else {
        panic!("lock");
    };
    DaemonRegistry::register(
        dir,
        &DaemonRegistryEntry {
            id: "ab-1".into(),
            name: "i2-ab".into(),
            pid: std::process::id(),
            version: env!("CARGO_PKG_VERSION").into(),
            started_at_ms: 1_000,
            socket_path: sock,
            host_ptys: Some(true),
            last_heartbeat_ms: 1_000,
            ..Default::default()
        },
    )
    .unwrap();
    DaemonRegistry::mark_abandoned_entry(dir, lock.record()).unwrap();

    // list_view / CLI / :daemon / daemon window all agree it is abandoned.
    let rows = collect_rows(dir, true);
    let r = rows.iter().find(|r| r.name == "i2-ab").unwrap();
    assert_eq!(r.status, "abandoned");
    assert!(r.abandoned);

    let (txt, code) = daemon_cmd::run(&DaemonCmd::Status { name: "i2-ab".into(), json: false }, dir);
    assert_eq!(code, 3);
    assert!(txt.contains("abandoned"), "{txt}");

    let mut wm = WindowManager::new_headless(30, 100);
    execute_wm_colon_command(&mut wm, parse_colon_command(":daemon status i2-ab").unwrap().unwrap());
    let cdata = wm.take_command_data().unwrap();
    assert!(cdata.contains(r#""status":"abandoned""#) && cdata.contains(r#""abandoned":true"#), "{cdata}");
    assert!(wm.daemon_window().status_line.contains("1 abandoned"), "{}", wm.daemon_window().status_line);

    // restart_live refuses immediately without spawning anything.
    let err = restart_live(None, dir, "i2-ab").unwrap_err();
    assert!(err.contains("abandoned"), "{err}");

    // ensure_started refuses instead of falsely claiming AlreadyRunning.
    let err = ensure_started_exe(Path::new("/nonexistent"), dir, "i2-ab", RestartMode::Never).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::WouldBlock);
    assert!(err.to_string().contains("abandoned"), "{err}");

    // Releasing the lock with record intact (exact kernel behavior when a SIGKILL'd D-state
    // process finally exits) auto-prunes the abandoned entry even if the PID were reused.
    let rec = lock.record().clone();
    let lock_path = lock.lock_path().to_path_buf();
    drop(lock);
    std::fs::write(&lock_path, rec.to_json()).unwrap();
    assert!(DaemonRegistry::list_active(dir).iter().all(|e| e.name != "i2-ab"));
}

#[test]
fn cli_force_stop_kills_sigstopped_daemon_cleanly() {
    let rt = IsolatedDir::new();
    let dir = rt.path();
    let (mut d, sock) = spawn_daemon(dir, "i2-force");
    let pid = d.pid();
    wait_daemon_running(dir, "i2-force", &sock, pid);

    d.signal(libc::SIGSTOP);
    let (msg, code) = daemon_cmd::run(&DaemonCmd::Stop { name: "i2-force".into(), force: true }, dir);
    assert_eq!(code, 0, "{msg}");
    assert!(msg.contains("stopped"), "{msg}");
    assert!(d.wait_exit(Duration::from_secs(5)));
    assert_eq!(row_for(dir, "i2-force").status, "stopped");
}
