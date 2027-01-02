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
        if self.supervised && crate::daemon::supervisor::check_pid_alive(self.host_pid) {
            // SAFETY: plain kill(2) of the host pid our own supervisor child reported.
            unsafe { libc::kill(self.host_pid as libc::pid_t, libc::SIGKILL) };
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
    let mut cmd = Command::new(exe);
    cmd.args(["supervisor", "--name", name, "--restart", rec.mode.as_str(), "--host-ptys", "--takeover"]);
    if attach {
        cmd.arg("--attach");
    }
    if let Some((sess, gen_opt)) = owner {
        cmd.arg(format!("--session-owner={sess}"));
        if let Some(g) = gen_opt {
            cmd.arg(format!("--generation={g}"));
        }
    }
    if let Some(max) = rec.limit_max_bytes {
        cmd.args(["--memory-max", &max.to_string()]);
    }
    if let Some(high) = rec.limit_high_bytes {
        cmd.args(["--memory-high", &high.to_string()]);
    } else if let Some(soft) = crate::thin::ensure::soft_limit_from(std::env::var(crate::thin::ensure::SOFT_ENV).ok().as_deref()).filter(|_| rec.limit_max_bytes.is_none()) {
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
        let _ = tx.send(r.read_line(&mut line).ok().and_then(|_| line.trim().strip_prefix("host-pid ")?.parse::<u32>().ok()));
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
    let end = Instant::now() + Duration::from_secs(15);
    while Instant::now() < end {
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
