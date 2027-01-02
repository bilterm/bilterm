//! `bilterm daemon restart --live` (unix): replace a running session host with a fresh process of
//! the current binary without killing or resetting any terminal.
//!
//! - Start a new daemon with `--takeover`: it listens on `host-<name>.takeover.sock` but takes
//!   neither the lock nor the public sockets yet.
//! - The old host transfers every session to it (`session.transfer {all, takeover, retire}`;
//!   in-process when we ARE the old host, else over its control socket).
//! - The old host exits (releasing the lock and sockets); the new one then acquires them, binds,
//!   registers and serves. Clients reconnect to the same socket path.
//!
//! Any failure before the commit leaves the old host serving and the new process is killed.
//!
//! A supervised host (started by `ensure_host` / `daemon start`, a live `bilterm supervisor`
//! owns it) is replaced by a supervised one: the new host is started by a fresh
//! `bilterm supervisor ... --takeover` with the old supervisor's restart policy and limits, so crash
//! restarts and the host log carry on after the upgrade. That supervisor stays silent until the
//! commit (see `supervise::TakeoverGate`); on rollback both it and its host are killed.
//!
//! The new process always runs THIS binary (`running_exe`): a newer client upgrading an older host
//! (thin client live upgrade, `src/thin/upgrade.rs`) is just this function called by the client.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use super::transfer::{self, SocketKind, TransferOpts};
use crate::wm::WindowManager;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestartReport {
    pub name: String,
    pub old_pid: u32,
    pub new_pid: u32,
    pub sessions: Vec<String>,
    pub panes: usize,
    pub pids: Vec<u32>,
    /// The new daemon answered on the public socket (false when the caller is the old host and
    /// exits right after replying).
    pub new_is_serving: bool,
    /// As [`super::transfer::TransferReport::pause_kept`]; an older binary cannot confirm it.
    pub pause_kept: Option<bool>,
}

/// Debug builds only: the attach version a host advertises (tests fake an older host with it).
/// Never passed on to a host started by a live restart, which must report its real version.
pub const FAKE_HOST_VERSION_ENV: &str = "BILTERM_FAKE_HOST_VERSION";

/// The process that will become the new host: a bare `--takeover` daemon, or a `--takeover`
/// supervisor and the host it started (pid read from its stdout).
struct Takeover {
    child: Child,
    host_pid: u32,
    supervised: bool,
}

impl Takeover {
    /// Rollback: the new process (and its supervisor first, so it cannot restart it) goes away.
    fn kill(mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if self.supervised
            && let Ok(valid_pid) = crate::daemon::types::SignalablePid::try_from(i64::from(self.host_pid))
            && crate::daemon::supervisor::check_pid_alive(valid_pid.as_u32())
        {
            // SAFETY: `SignalablePid` guarantees `2..=i32::MAX` (never 0, -1, or PID 1).
            unsafe { libc::kill(valid_pid.as_pid_t(), libc::SIGKILL) };
        }
    }
}

/// The old host's live supervisor record, when it is supervising exactly `old_pid`.
fn live_supervisor(runtime_dir: &Path, name: &str, old_pid: u32) -> Option<crate::daemon::supervise::SupervisorRecord> {
    let rec = crate::daemon::supervise::read_supervisor_record(runtime_dir, name)?;
    (rec.daemon_pid == Some(old_pid) && crate::daemon::supervisor::check_pid_alive(rec.supervisor_pid)).then_some(rec)
}

/// Starts `bilterm supervisor --takeover` with `rec`'s policy and limits; returns once it reported
/// the pid of the takeover host it spawned.
fn spawn_supervised_takeover(runtime_dir: &Path, name: &str, rec: &crate::daemon::supervise::SupervisorRecord, attach: bool, owner: Option<(&str, Option<u64>)>) -> Result<Takeover, String> {
    let exe = crate::daemon::process::running_exe().map_err(|e| e.to_string())?;
    spawn_supervised_takeover_opts(&exe, runtime_dir, name, rec.mode, rec.limit_max_bytes, rec.limit_high_bytes, attach, owner)
}

/// Starts `bilterm supervisor --takeover` with explicit executable, restart mode, limits, attach
/// flag, and optional `(session_owner, generation)`; returns once the supervisor reports `host-pid <pid>`.
#[allow(clippy::too_many_arguments)]
fn spawn_supervised_takeover_opts(
    exe: &Path,
    runtime_dir: &Path,
    name: &str,
    mode: crate::daemon::restart_policy::RestartMode,
    limit_max_bytes: Option<u64>,
    limit_high_bytes: Option<u64>,
    attach: bool,
    owner: Option<(&str, Option<u64>)>,
) -> Result<Takeover, String> {
    let mut cmd = Command::new(exe);
    cmd.args(["supervisor", "--name", name, "--restart", mode.as_str(), "--host-ptys", "--takeover"]);
    if attach {
        cmd.arg("--attach");
    }
    if let Some((sess, gen_opt)) = owner {
        cmd.arg(format!("--session-owner={sess}"));
        if let Some(g) = gen_opt {
            cmd.arg(format!("--generation={g}"));
        }
    }
    if let Some(max) = limit_max_bytes {
        cmd.args(["--memory-max", &max.to_string()]);
    }
    if let Some(high) = limit_high_bytes {
        cmd.args(["--memory-high", &high.to_string()]);
    } else if let Some(soft) = crate::thin::ensure::soft_limit_from(std::env::var(crate::thin::ensure::SOFT_ENV).ok().as_deref()).filter(|_| limit_max_bytes.is_none()) {
        cmd.args(["--memory-soft", &soft.to_string()]);
    }
    let log = crate::secure_fs::create_private_file(&runtime_dir.join(format!("host-{name}.takeover.log"))).map_err(|e| e.to_string())?;
    cmd.arg("--runtime-dir").arg(runtime_dir).env("BILTERM_RUNTIME_DIR", runtime_dir).env_remove(FAKE_HOST_VERSION_ENV);
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::from(log));
    // The supervisor (and through it the host) outlives the process that asked for the upgrade.
    super::process::detach_session(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| format!("cannot start the new supervisor: {e}"))?;
    let out = child.stdout.take().ok_or("supervisor stdout")?;
    let (tx, rx) = std::sync::mpsc::channel();
    let _ = std::thread::Builder::new().name("takeover-pid".into()).spawn(move || {
        let mut r = BufReader::new(out);
        let mut line = String::new();
        let parsed = r
            .read_line(&mut line)
            .ok()
            .and_then(|_| line.trim().strip_prefix("host-pid ")?.parse::<i64>().ok())
            .and_then(|raw| crate::daemon::types::SignalablePid::try_from(raw).ok())
            .map(|p| p.as_u32());
        let _ = tx.send(parsed);
        // Keep draining so a late write never hits a closed pipe.
        let _ = std::io::copy(&mut r, &mut std::io::sink());
    });
    match rx.recv_timeout(Duration::from_secs(15)) {
        Ok(Some(host_pid)) => Ok(Takeover { child, host_pid, supervised: true }),
        _ => {
            let _ = child.kill();
            let _ = child.wait();
            Err("the new supervisor did not start a takeover host".into())
        }
    }
}

/// `force_attach`: also serve the attach socket (a keeper started at quit must be attachable).
pub(super) fn spawn_takeover_opts(runtime_dir: &Path, name: &str, force_attach: bool) -> Result<Child, String> {
    let owner = super::registry::DaemonRegistry::list_active(runtime_dir)
        .into_iter()
        .find(|e| e.name == name)
        .and_then(|e| e.session_name.map(|s| (s, e.generation)));
    spawn_takeover_opts_owned(runtime_dir, name, force_attach, owner.as_ref().map(|(s, g)| (s.as_str(), *g)))
}

fn spawn_takeover_opts_owned(runtime_dir: &Path, name: &str, force_attach: bool, owner: Option<(&str, Option<u64>)>) -> Result<Child, String> {
    let sock = super::process::session_daemon_socket_path_in(runtime_dir, name).map_err(|e| e.to_string())?;
    let exe = crate::daemon::process::running_exe().map_err(|e| e.to_string())?;
    let mut args = vec!["--daemon".to_string(), "--name".into(), name.into(), "-l".into(), format!("unix:{}", sock.display()), "--host-ptys".into(), "--takeover".into()];
    if force_attach || crate::attach::listener::attach_socket_path_in(runtime_dir, name).is_ok_and(|p| p.exists()) {
        args.push("--attach".into());
    }
    if let Some((sess, gen_opt)) = owner {
        args.push(format!("--session-owner={sess}"));
        if let Some(g) = gen_opt {
            args.push(format!("--generation={g}"));
        }
    }
    let mut cmd = Command::new(exe);
    // The new daemon's stderr goes to a private log so a failed takeover can be diagnosed.
    let log = crate::secure_fs::create_private_file(&runtime_dir.join(format!("host-{name}.takeover.log"))).map_err(|e| e.to_string())?;
    cmd.args(&args).env("BILTERM_RUNTIME_DIR", runtime_dir).env_remove(FAKE_HOST_VERSION_ENV).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::from(log));
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    cmd.spawn().map_err(|e| format!("cannot start the new daemon: {e}"))
}

pub(super) fn wait_takeover_socket(child: &mut Child, path: &Path) -> Result<(), String> {
    let end = Instant::now() + Duration::from_secs(15);
    while Instant::now() < end {
        if let Ok(Some(st)) = child.try_wait() {
            return Err(format!("the new daemon exited early ({st})"));
        }
        if UnixStream::connect(path).is_ok() {
            // The probe connection is closed at once; the receiver ignores it (no offer made).
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    Err("the new daemon did not open its takeover socket in time".into())
}

/// As [`wait_takeover_socket`] for a host we did not spawn ourselves (its supervisor did).
fn wait_takeover_socket_pid(pid: u32, path: &Path) -> Result<(), String> {
    wait_takeover_socket_pid_with_heartbeat(pid, path, None)
}

fn wait_takeover_socket_pid_with_heartbeat(
    pid: u32,
    path: &Path,
    mut beat: Option<&mut dyn FnMut()>,
) -> Result<(), String> {
    let end = Instant::now() + Duration::from_secs(15);
    let mut last_beat = Instant::now();
    while Instant::now() < end {
        if last_beat.elapsed() >= Duration::from_millis(500) {
            if let Some(f) = beat.as_deref_mut() {
                f();
            }
            last_beat = Instant::now();
        }
        if !crate::daemon::supervisor::check_pid_alive(pid) {
            return Err("the new daemon exited early".into());
        }
        if UnixStream::connect(path).is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    Err("the new daemon did not open its takeover socket in time".into())
}

/// Short RPC timeout when attempting a live transfer from a `not-responding` host.
pub const NOT_RESPONDING_RPC_TIMEOUT: Duration = Duration::from_secs(5);

/// One JSON-RPC call over a unix socket (`session.transfer` to the old host).
pub fn rpc_call(sock: &Path, method: &str, params: &str, wait: Duration) -> Result<crate::api::json::JsonValue, String> {
    let mut s = UnixStream::connect(sock).map_err(|e| format!("cannot reach {}: {e}", sock.display()))?;
    s.set_read_timeout(Some(wait)).map_err(|e| e.to_string())?;
    s.set_write_timeout(Some(wait)).map_err(|e| e.to_string())?;
    let line = format!("{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"{method}\",\"params\":{params}}}\n");
    s.write_all(line.as_bytes()).map_err(|e| e.to_string())?;
    let mut reply = String::new();
    BufReader::new(s).read_line(&mut reply).map_err(|e| format!("no reply to {method}: {e}"))?;
    let v = crate::api::json::JsonValue::parse(reply.trim()).ok_or("unparseable reply")?;
    if let Some(err) = v.get("error") {
        let msg = err.get("message").and_then(crate::api::json::JsonValue::as_str).unwrap_or("error");
        return Err(msg.to_string());
    }
    v.get("result").cloned().ok_or_else(|| "reply without result".to_string())
}

/// Runs the live restart of daemon `name`. `wm` is the workspace of the calling process when it
/// is a session host (then `name` may be that host itself); a plain CLI passes `None`.
pub fn restart_live(wm: Option<&mut WindowManager>, runtime_dir: &Path, name: &str) -> Result<RestartReport, String> {
    crate::secure_fs::validate_safe_name(name)?;
    let row = super::list_view::row_for(runtime_dir, name);
    if row.status == "abandoned" {
        return Err(format!("daemon '{name}' is abandoned (stuck in kernel after SIGKILL); start a replacement instead"));
    }
    let (old_pid, true) = (row.pid.filter(|_| matches!(row.status, "running" | "not-responding")).ok_or_else(|| format!("daemon '{name}' is not running"))?, row.host_ptys == Some(true)) else {
        return Err(format!("daemon '{name}' is not a session host (--host-ptys); there are no PTYs to carry over"));
    };
    let owner = super::registry::DaemonRegistry::list_active(runtime_dir)
        .into_iter()
        .find(|e| e.name == name)
        .and_then(|e| e.session_name.map(|s| (s, e.generation)));
    let owner_ref = owner.as_ref().map(|(s, g)| (s.as_str(), *g));
    let in_process = wm.as_ref().is_some_and(|w| w.host_name() == Some(name));
    let supervisor = if in_process { None } else { live_supervisor(runtime_dir, name, old_pid) };
    let mut take = match &supervisor {
        Some(rec) => {
            let attach = crate::attach::listener::attach_socket_path_in(runtime_dir, name).is_ok_and(|p| p.exists());
            spawn_supervised_takeover(runtime_dir, name, rec, attach, owner_ref)?
        }
        None => {
            let child = spawn_takeover_opts_owned(runtime_dir, name, false, owner_ref)?;
            Takeover { host_pid: child.id(), child, supervised: false }
        }
    };
    let new_pid = take.host_pid;
    let take_sock = transfer::socket_path_in(runtime_dir, name, SocketKind::Takeover)?;
    let abort = |take: Takeover, why: String| -> Result<RestartReport, String> {
        take.kill();
        Err(why)
    };
    let ready = if take.supervised { wait_takeover_socket_pid(new_pid, &take_sock) } else { wait_takeover_socket(&mut take.child, &take_sock) };
    if let Err(e) = ready {
        return abort(take, e);
    }
    let (sessions, panes, pids, pause_kept) = if let (true, Some(wm)) = (in_process, wm) {
        let names = wm.live_session_names();
        match transfer::transfer_sessions(wm, &names, &take_sock, true, TransferOpts::default()) {
            Ok(r) => {
                wm.request_retire();
                (r.sessions, r.panes, r.pids, r.pause_kept)
            }
            Err(e) => return abort(take, e),
        }
    } else {
        let old_sock = super::process::running_daemon_socket_in(runtime_dir, name).ok_or_else(|| format!("daemon '{name}' has no control socket"))?;
        let params = format!("{{\"all\":true,\"to\":\"{name}\",\"takeover\":true,\"retire\":true}}");
        let not_responding = row.status == "not-responding";
        let wait = if not_responding { NOT_RESPONDING_RPC_TIMEOUT } else { Duration::from_secs(60) };
        match rpc_call(&old_sock, "session.transfer", &params, wait) {
            Ok(v) => {
                let list = |k: &str| v.get(k).and_then(|a| a.as_array().map(<[_]>::to_vec)).unwrap_or_default();
                (
                    list("sessions").iter().filter_map(|x| x.as_str().map(str::to_string)).collect(),
                    v.get("panes").and_then(crate::api::json::JsonValue::as_i64).unwrap_or(0) as usize,
                    list("pids").iter().filter_map(|x| x.as_i64().map(|n| n as u32)).collect(),
                    v.get("director_paused").and_then(crate::api::json::JsonValue::as_bool),
                )
            }
            Err(e) => {
                let msg = if not_responding {
                    format!("{e} (host '{name}' is not responding; force-stop or abandon it with `bilterm daemon stop {name} --force`)")
                } else {
                    e
                };
                return abort(take, msg);
            }
        }
    };
    // Reap the new daemon if it ends while we live; it is detached otherwise.
    let mut reaper_child = take.child;
    let _ = std::thread::Builder::new().name("takeover-reaper".into()).spawn(move || {
        let _ = reaper_child.wait();
    });
    let new_is_serving = if in_process {
        false
    } else {
        let end = Instant::now() + Duration::from_secs(40);
        loop {
            let r = super::list_view::row_for(runtime_dir, name);
            if r.status == "running" && r.pid == Some(new_pid) {
                break true;
            }
            if Instant::now() >= end {
                break false;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    Ok(RestartReport { name: name.to_string(), old_pid, new_pid, sessions, panes, pids, new_is_serving, pause_kept })
}

/// One session successfully migrated onto its dedicated per-session host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MigratedSession {
    pub session: String,
    pub host: String,
    pub generation: u64,
    pub pid: u32,
    pub panes: usize,
    pub pids: Vec<u32>,
    pub pause_kept: Option<bool>,
}

/// One session whose migration failed.
///
/// When `post_commit` is `false`, the session was never committed and remains intact on `source`.
/// When `post_commit` is `true`, the transfer already committed (`Msg::Adopted`) to
/// `(target_host, target_pid)` before verification or registry update failed — callers must NEVER
/// claim the session is still on `source`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MigrationFailure {
    pub session: String,
    pub error: String,
    pub post_commit: bool,
    pub target_host: Option<String>,
    pub target_pid: Option<u32>,
}

impl MigrationFailure {
    fn pre_commit(session: String, error: String) -> Self {
        Self { session, error, post_commit: false, target_host: None, target_pid: None }
    }

    fn post_commit(session: String, host: String, pid: u32, error: String) -> Self {
        Self { session, error, post_commit: true, target_host: Some(host), target_pid: Some(pid) }
    }
}

/// Outcome of [`migrate_sessions_to_per_session_hosts`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MigrationReport {
    pub source: String,
    pub migrated: Vec<MigratedSession>,
    pub skipped: Vec<String>,
    pub failed: Vec<MigrationFailure>,
    pub source_retired: bool,
}

/// Waits until newly migrated host `host` (expected `pid`) is lock-verified running, exposes its
/// attach socket, and answers `workspace.status` on its control socket. Returns the control socket.
fn wait_per_session_host_serving(
    runtime_dir: &Path,
    host: &str,
    pid: u32,
    mut beat: Option<&mut dyn FnMut()>,
) -> Result<std::path::PathBuf, String> {
    let end = Instant::now() + Duration::from_secs(40);
    let mut last_beat = Instant::now();
    while Instant::now() < end {
        if last_beat.elapsed() >= Duration::from_millis(500) {
            if let Some(f) = beat.as_deref_mut() {
                f();
            }
            last_beat = Instant::now();
        }
        if !crate::daemon::supervisor::check_pid_alive(pid) {
            return Err(format!("per-session host '{host}' (PID {pid}) exited before serving"));
        }
        let r = super::list_view::row_for(runtime_dir, host);
        if r.status == "running"
            && r.pid == Some(pid)
            && let Ok(attach_sock) = crate::attach::listener::attach_socket_path_in(runtime_dir, host)
            && crate::attach::client::check_socket_file(&attach_sock).is_ok()
            && let Some(ctrl_sock) = super::process::running_daemon_socket_in(runtime_dir, host)
            && rpc_call(&ctrl_sock, "workspace.status", "{}", Duration::from_secs(5)).is_ok()
        {
            return Ok(ctrl_sock);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err(format!("per-session host '{host}' (PID {pid}) did not become ready in time"))
}

/// Queries live session names from a remote host via `workspace.list` (active session first).
fn query_live_sessions(sock: &Path, wait: Duration) -> Result<Vec<String>, String> {
    let v = rpc_call(sock, "workspace.list", "{}", wait)?;
    let arr = v
        .get("workspaces")
        .and_then(|a| a.as_array())
        .ok_or_else(|| "workspace.list reply missing 'workspaces' array".to_string())?;
    let mut out = Vec::new();
    for item in arr {
        if item.get("live").and_then(crate::api::json::JsonValue::as_bool) == Some(true)
            && let Some(name) = item.get("name").and_then(crate::api::json::JsonValue::as_str)
            && !out.iter().any(|s| s == name)
        {
            out.push(name.to_string());
        }
    }
    Ok(out)
}

/// Migrates live sessions from a shared session host `source` onto dedicated supervised
/// per-session hosts (`s-<slug>-<gen>`, one per session).
///
/// Safety guarantees (I3c / #350):
/// - Each session is migrated independently under its [`SessionEnsureLock`](super::session_registry::SessionEnsureLock)
///   to a fresh `--takeover --attach --session-owner=<session> --generation=<gen>` host.
/// - Any session that fails validation or transfer stays completely intact on `source` and is
///   recorded in [`MigrationReport::failed`] with a clear error message.
/// - For every verified migrated session, [`SessionRegistry`](super::session_registry::SessionRegistry)
///   and [`stable_socket`](crate::api::stable_socket) (`session-<slug>.sock` and `host-<h>.sock`)
///   are updated atomically.
/// - `source` is retired ONLY when `retire_source` is true, every live session of `source` was
///   included, zero sessions failed or were skipped, and the final per-session host verified
///   serving; `<runtime>/stable/host-<source>.sock` is repointed to the primary migrated host
///   before retiring `source`.
pub fn migrate_sessions_to_per_session_hosts(
    wm: Option<&mut WindowManager>,
    runtime_dir: &Path,
    source: &str,
    sessions: Option<&[String]>,
    retire_source: bool,
) -> Result<MigrationReport, String> {
    let exe = crate::daemon::process::running_exe().map_err(|e| e.to_string())?;
    migrate_sessions_to_per_session_hosts_exe(&exe, wm, runtime_dir, source, sessions, retire_source)
}

/// [`migrate_sessions_to_per_session_hosts`] with an explicit `bilterm` binary path (used by
/// integration tests whose `current_exe()` is the test harness binary).
pub fn migrate_sessions_to_per_session_hosts_exe(
    exe: &Path,
    mut wm: Option<&mut WindowManager>,
    runtime_dir: &Path,
    source: &str,
    sessions: Option<&[String]>,
    retire_source: bool,
) -> Result<MigrationReport, String> {
    use crate::api::json::JsonValue;
    use crate::daemon::session_registry::{
        session_host_name, validate_host_socket_paths, validate_session_name, SessionEnsureLock,
        SessionHostRecord, SessionRegistry,
    };

    crate::secure_fs::validate_safe_name(source)?;
    let row = super::list_view::row_for(runtime_dir, source);
    if row.status == "abandoned" {
        return Err(format!("daemon '{source}' is abandoned (stuck in kernel after SIGKILL); start a replacement instead"));
    }
    let true = row.host_ptys == Some(true) else {
        if row.pid.is_none() || !matches!(row.status, "running" | "not-responding") {
            return Err(format!("daemon '{source}' is not running"));
        }
        return Err(format!("daemon '{source}' is not a session host (--host-ptys); there are no PTYs to migrate"));
    };
    if row.pid.is_none() || !matches!(row.status, "running" | "not-responding") {
        return Err(format!("daemon '{source}' is not running"));
    }

    let in_process = wm.as_ref().is_some_and(|w| w.host_name() == Some(source));
    let not_responding = row.status == "not-responding";
    let rpc_wait = if not_responding { NOT_RESPONDING_RPC_TIMEOUT } else { Duration::from_secs(60) };
    let source_sock = if in_process {
        None
    } else {
        Some(
            super::process::running_daemon_socket_in(runtime_dir, source)
                .ok_or_else(|| format!("daemon '{source}' has no control socket"))?,
        )
    };

    let all_live = if in_process {
        wm.as_ref().unwrap().live_session_names()
    } else {
        query_live_sessions(source_sock.as_ref().unwrap(), rpc_wait)?
    };
    if all_live.is_empty() {
        return Err(format!("daemon '{source}' has no live sessions to migrate"));
    }
    let active_on_source = all_live[0].clone();

    let requested: Vec<String> = match sessions {
        Some(req) if !req.is_empty() => {
            let mut dedup = Vec::new();
            for s in req {
                if !all_live.iter().any(|live| live == s) {
                    return Err(format!("session '{s}' is not live in daemon '{source}'"));
                }
                if !dedup.iter().any(|d| d == s) {
                    dedup.push(s.clone());
                }
            }
            dedup
        }
        _ => all_live.clone(),
    };
    let migrating_all_live = all_live.iter().all(|s| requested.contains(s));

    // Migrate background sessions first and the source's active session last so the source stays
    // undisturbed while non-active sessions move out.
    let mut ordered: Vec<String> = requested.iter().filter(|s| **s != active_on_source).cloned().collect();
    if requested.contains(&active_on_source) {
        ordered.push(active_on_source.clone());
    }

    let mut migrated: Vec<MigratedSession> = Vec::new();
    let mut skipped: Vec<String> = Vec::new();
    let mut failed: Vec<MigrationFailure> = Vec::new();
    let mut host_ctrl_sockets: Vec<(String, std::path::PathBuf)> = Vec::new();
    let mut source_retired = false;
    let total_ordered = ordered.len();

    for (idx, sess) in ordered.into_iter().enumerate() {
        if let Err(e) = validate_session_name(&sess) {
            failed.push(MigrationFailure::pre_commit(sess, format!("invalid session name: {e}")));
            continue;
        }
        let _lock = match SessionEnsureLock::acquire(runtime_dir, &sess, Duration::from_secs(20)) {
            Ok(l) => l,
            Err(e) => {
                failed.push(MigrationFailure::pre_commit(sess, format!("could not acquire session lock: {e}")));
                continue;
            }
        };

        let existing = match SessionRegistry::get(runtime_dir, &sess) {
            Ok(r) => r,
            Err(e) => {
                failed.push(MigrationFailure::pre_commit(sess, format!("session registry read failed: {e}")));
                continue;
            }
        };
        if let Some(rec) = &existing
            && !rec.abandoned
        {
            if rec.host == source {
                skipped.push(sess);
                continue;
            }
            let existing_row = super::list_view::row_for(runtime_dir, &rec.host);
            let live_sup = crate::daemon::supervise::read_supervisor_record(runtime_dir, &rec.host)
                .is_some_and(|s| crate::daemon::supervisor::check_pid_alive(s.supervisor_pid));
            if matches!(existing_row.status, "running" | "not-responding" | "restarting") || live_sup {
                failed.push(MigrationFailure::pre_commit(
                    sess.clone(),
                    format!(
                        "session '{sess}' already has an active/restarting per-session host '{}' (status={}, PID {:?}); refusing to overwrite it",
                        rec.host, existing_row.status, existing_row.pid
                    ),
                ));
                continue;
            }
        }

        // In-process fast-fail before spawning a receiver if any pane in this session is non-transferable.
        if in_process
            && let Some(w) = wm.as_deref()
            && let Err(e) = w.check_transferable_sessions(std::slice::from_ref(&sess))
        {
            failed.push(MigrationFailure::pre_commit(sess, e));
            continue;
        }

        let generation = match SessionRegistry::next_generation(runtime_dir, &sess) {
            Ok(g) => g,
            Err(e) => {
                failed.push(MigrationFailure::pre_commit(sess, format!("cannot allocate generation: {e}")));
                continue;
            }
        };
        let host = match session_host_name(&sess, generation) {
            Ok(h) => h,
            Err(e) => {
                failed.push(MigrationFailure::pre_commit(sess, e));
                continue;
            }
        };
        if let Err(e) = validate_host_socket_paths(runtime_dir, &host) {
            failed.push(MigrationFailure::pre_commit(sess, e));
            continue;
        }

        let take = match spawn_supervised_takeover_opts(
            exe,
            runtime_dir,
            &host,
            crate::daemon::restart_policy::RestartMode::OnCrash,
            None,
            None,
            true,
            Some((sess.as_str(), Some(generation))),
        ) {
            Ok(t) => t,
            Err(e) => {
                failed.push(MigrationFailure::pre_commit(sess, e));
                continue;
            }
        };
        let new_pid = take.host_pid;
        let take_sock = match transfer::socket_path_in(runtime_dir, &host, SocketKind::Takeover) {
            Ok(p) => p,
            Err(e) => {
                take.kill();
                failed.push(MigrationFailure::pre_commit(sess, e));
                continue;
            }
        };

        // Keep source's main-loop heartbeat fresh during synchronous waits when running in-process.
        let mut beat_fn = || {
            if in_process
                && let Some(w) = wm.as_deref()
            {
                let _ = super::registry::DaemonRegistry::update_heartbeat(
                    runtime_dir,
                    source,
                    w.live_session_names().len(),
                    w.window_count(),
                    0,
                );
            }
        };
        if let Err(e) = wait_takeover_socket_pid_with_heartbeat(new_pid, &take_sock, Some(&mut beat_fn)) {
            take.kill();
            failed.push(MigrationFailure::pre_commit(sess, e));
            continue;
        }

        // Re-check `source`'s live sessions right before the final session so a session created
        // mid-migration is never killed by retirement. Passing `retire: true` on the verified last
        // session cleanly discards `source`'s journal via `host_shutdown()` without spawning a
        // throwaway fallback shell.
        let is_last = idx + 1 == total_ordered;
        let mut retire_this = false;
        if is_last && retire_source && migrating_all_live && failed.is_empty() && skipped.is_empty() {
            let current_live = if in_process {
                Ok(wm.as_deref().unwrap().live_session_names())
            } else {
                query_live_sessions(source_sock.as_ref().unwrap(), rpc_wait)
            };
            if let Ok(live_now) = current_live
                && live_now.len() == 1
                && live_now[0] == sess
            {
                retire_this = true;
            }
        }

        let mut send_transfer = |retire_flag: bool| -> Result<(usize, Vec<u32>, Option<bool>), String> {
            if in_process {
                let w = wm.as_deref_mut().unwrap();
                transfer::transfer_sessions(w, std::slice::from_ref(&sess), &take_sock, retire_flag, TransferOpts::default())
                    .map(|r| (r.panes, r.pids, r.pause_kept))
            } else {
                let params = JsonValue::obj([
                    ("sessions", JsonValue::Array(vec![JsonValue::String(sess.clone())])),
                    ("all", JsonValue::Bool(false)),
                    ("to", JsonValue::String(host.clone())),
                    ("takeover", JsonValue::Bool(true)),
                    ("retire", JsonValue::Bool(retire_flag)),
                ])
                .to_json_string();
                rpc_call(source_sock.as_ref().unwrap(), "session.transfer", &params, rpc_wait).map(|v| {
                    let list = |k: &str| v.get(k).and_then(|a| a.as_array().map(<[_]>::to_vec)).unwrap_or_default();
                    (
                        v.get("panes").and_then(JsonValue::as_i64).unwrap_or(0) as usize,
                        list("pids").iter().filter_map(|x| x.as_i64().map(|n| n as u32)).collect::<Vec<u32>>(),
                        v.get("director_paused").and_then(JsonValue::as_bool),
                    )
                })
            }
        };

        let xfer_res = match send_transfer(retire_this) {
            Err(e) if retire_this && e.contains("cannot retire the host unless every live session is transferred") => {
                // Narrow race: another session appeared on `source` between the re-query and RPC.
                // Migrate `sess` without retiring `source` so the new session stays alive.
                retire_this = false;
                send_transfer(false)
            }
            other => other,
        };

        let (panes, pids, pause_kept) = match xfer_res {
            Ok(r) => {
                if retire_this {
                    source_retired = true;
                }
                r
            }
            Err(e) => {
                take.kill();
                let msg = if not_responding {
                    format!("{e} (host '{source}' is not responding; force-stop or abandon it with `bilterm daemon stop {source} --force`)")
                } else {
                    e
                };
                failed.push(MigrationFailure::pre_commit(sess, msg));
                continue;
            }
        };

        let mut reaper_child = take.child;
        let _ = std::thread::Builder::new().name("migrate-takeover-reaper".into()).spawn(move || {
            let _ = reaper_child.wait();
        });

        // Post-commit: the session's live PTYs now belong to `host` (`new_pid`), NOT `source`.
        let mut beat_verify = || {
            if in_process
                && let Some(w) = wm.as_deref()
            {
                let _ = super::registry::DaemonRegistry::update_heartbeat(
                    runtime_dir,
                    source,
                    w.live_session_names().len(),
                    w.window_count(),
                    0,
                );
            }
        };
        let ctrl_sock = match wait_per_session_host_serving(runtime_dir, &host, new_pid, Some(&mut beat_verify)) {
            Ok(p) => p,
            Err(e) => {
                if crate::daemon::supervisor::check_pid_alive(new_pid) {
                    let _ = SessionRegistry::upsert(
                        runtime_dir,
                        &SessionHostRecord {
                            session: sess.clone(),
                            host: host.clone(),
                            generation,
                            updated_at_ms: crate::daemon::supervisor::now_ms(),
                            abandoned: false,
                        },
                    );
                }
                failed.push(MigrationFailure::post_commit(
                    sess,
                    host.clone(),
                    new_pid,
                    format!("transferred to per-session host '{host}' (PID {new_pid}), but host verification failed: {e}"),
                ));
                continue;
            }
        };

        if let Err(e) = SessionRegistry::upsert(
            runtime_dir,
            &SessionHostRecord {
                session: sess.clone(),
                host: host.clone(),
                generation,
                updated_at_ms: crate::daemon::supervisor::now_ms(),
                abandoned: false,
            },
        ) {
            failed.push(MigrationFailure::post_commit(
                sess,
                host.clone(),
                new_pid,
                format!("transferred to '{host}' (PID {new_pid}), but failed to update SessionRegistry: {e}"),
            ));
            continue;
        }

        if let Err(e) = crate::api::stable_socket::publish_session_socket(runtime_dir, &sess, &ctrl_sock) {
            tracing::warn!(session = %sess, host = %host, error = %e, "could not publish session stable socket");
        }
        if let Err(e) = crate::api::stable_socket::publish_host_alias(runtime_dir, &host, &ctrl_sock) {
            tracing::warn!(host = %host, error = %e, "could not publish host stable socket alias");
        }
        host_ctrl_sockets.push((sess.clone(), ctrl_sock));
        migrated.push(MigratedSession { session: sess, host, generation, pid: new_pid, panes, pids, pause_kept });
    }

    // Repoint `<runtime>/stable/host-<source>.sock` only after `source` retired with zero failures.
    // Note: pre-migration shells in non-active sessions still hold `host-<source>.sock` as
    // `BILTERM_SOCKET`, while per-session `session-<slug>.sock` and newly spawned shells target
    // each session's own host directly.
    if source_retired && failed.is_empty() && !migrated.is_empty() {
        let primary_sock = host_ctrl_sockets
            .iter()
            .find(|(s, _)| *s == active_on_source)
            .or_else(|| host_ctrl_sockets.last())
            .map(|(_, p)| p.clone());
        if let Some(ref sock) = primary_sock
            && let Err(e) = crate::api::stable_socket::publish_host_alias(runtime_dir, source, sock)
        {
            tracing::warn!(source = %source, error = %e, "could not repoint retired source stable socket alias");
        }
    }

    // Defer starting the 400ms in-process retire grace timer until after verification and registry
    // updates complete, so the JSON-RPC server always flushes the migrate reply before exiting.
    if in_process
        && source_retired
        && let Some(w) = wm
    {
        w.request_retire();
    }

    Ok(MigrationReport { source: source.to_string(), migrated, skipped, failed, source_retired })
}
