//! JSON-RPC 2.0 Handlers for `daemon.*` Methods (`DAEM-05..08`, Phase 55).

use crate::api::json::JsonValue;
use crate::daemon::list_view::{collect_rows, rows_json};
use crate::daemon::registry::DaemonRegistry;
use crate::daemon::limits::MemoryLimits;
use crate::daemon::restart_policy::RestartMode;
use crate::daemon::supervise::last_exit_to_json;
use crate::daemon::supervisor::{
    daemon_lock_path_in, ensure_started_opts, kill_or_abandon_daemon, resolve_runtime_dir,
    stop_daemon, AbandonResult, DaemonLockRecord, DaemonStartResult, FORCE_STOP_WAIT,
};

/// Handles `daemon.list`. Rows come from the same view model as the CLI, `:daemon list` and the
/// daemon window (RSS, restarts, last exit, limits, `restarting`/`failed` hosts).
pub fn handle_daemon_list() -> Result<JsonValue, String> {
    let runtime_dir = resolve_runtime_dir().map_err(|e| format!("runtime directory error: {e}"))?;
    Ok(rows_json(&collect_rows(&runtime_dir, false)))
}

/// Handles `daemon.status`.
pub fn handle_daemon_status(params: &JsonValue) -> Result<JsonValue, String> {
    let runtime_dir = resolve_runtime_dir().map_err(|e| format!("runtime directory error: {e}"))?;
    let active = DaemonRegistry::list_active(&runtime_dir);
    // No `name`: report the daemon answering this request (else `default`), so a client that
    // targeted a named daemon sees that daemon.
    let own = active.iter().find(|d| d.is_current()).map(|d| d.name.clone());
    let name = params
        .get("name")
        .and_then(JsonValue::as_str)
        .map(str::to_string)
        .or(own)
        .unwrap_or_else(|| "default".to_string());
    let name = name.as_str();

    if let Some(d) = active.into_iter().find(|item| item.name == name) {
        let is_cur = d.is_current();
        let now = crate::daemon::supervisor::now_ms();
        let status = crate::daemon::heartbeat::live_entry_status(d.last_heartbeat_ms, d.abandoned, now);
        let age_ms = crate::daemon::heartbeat::heartbeat_age_ms(d.last_heartbeat_ms, now);
        let backend = crate::daemon::list_view::row_for(&runtime_dir, &d.name).limit_backend.map_or(JsonValue::Null, |b| JsonValue::String(b.to_string()));
        return Ok(JsonValue::obj([
            ("name", JsonValue::String(d.name)),
            ("pid", JsonValue::Number(d.pid as i64)),
            ("version", JsonValue::String(d.version)),
            ("started_at_ms", JsonValue::Number(d.started_at_ms as i64)),
            (
                "socket_path",
                JsonValue::String(d.socket_path.to_string_lossy().into_owned()),
            ),
            ("sessions_count", JsonValue::Number(d.sessions_count as i64)),
            ("panes_count", JsonValue::Number(d.panes_count as i64)),
            ("agents_count", JsonValue::Number(d.agents_count as i64)),
            ("status", JsonValue::String(status.to_string())),
            ("is_current", JsonValue::Bool(is_cur)),
            ("rss_bytes", d.rss_bytes.map_or(JsonValue::Null, |n| JsonValue::Number(n as i64))),
            ("restart_count", JsonValue::Number(i64::from(d.restart_count))),
            ("last_exit", d.last_exit.as_ref().map_or(JsonValue::Null, last_exit_to_json)),
            ("limit_max_bytes", d.limit_max_bytes.map_or(JsonValue::Null, |n| JsonValue::Number(n as i64))),
            ("limit_high_bytes", d.limit_high_bytes.map_or(JsonValue::Null, |n| JsonValue::Number(n as i64))),
            ("limit_backend", backend),
            ("host_ptys", d.host_ptys.map_or(JsonValue::Null, JsonValue::Bool)),
            ("last_heartbeat_ms", (d.last_heartbeat_ms != 0).then_some(d.last_heartbeat_ms).map_or(JsonValue::Null, |n| JsonValue::Number(n as i64))),
            ("heartbeat_age_ms", age_ms.map_or(JsonValue::Null, |n| JsonValue::Number(n as i64))),
            ("abandoned", JsonValue::Bool(d.abandoned)),
        ]));
    }

    let lock_path = daemon_lock_path_in(&runtime_dir, name).ok();
    let lock_rec = lock_path
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| DaemonLockRecord::from_json(&s).ok());

    if let Some(rec) = lock_rec {
        Ok(JsonValue::obj([
            ("name", JsonValue::String(rec.name)),
            ("pid", JsonValue::Number(rec.pid as i64)),
            ("version", JsonValue::String(rec.version)),
            (
                "socket_path",
                JsonValue::String(rec.socket_path.to_string_lossy().into_owned()),
            ),
            ("status", JsonValue::String("crashed".to_string())),
        ]))
    } else {
        Ok(JsonValue::obj([
            ("name", JsonValue::String(name.to_string())),
            ("status", JsonValue::String("stopped".to_string())),
        ]))
    }
}

/// Handles `daemon.start`.
pub fn handle_daemon_start(params: &JsonValue) -> Result<JsonValue, String> {
    let runtime_dir = resolve_runtime_dir().map_err(|e| format!("runtime directory error: {e}"))?;
    let name = params
        .get("name")
        .and_then(JsonValue::as_str)
        .unwrap_or("default");

    let (restart, limits, host_ptys) = parse_start_params(params)?;

    match ensure_started_opts(&runtime_dir, name, restart, limits, host_ptys) {
        Ok(DaemonStartResult::Started { pid, socket_path }) => Ok(JsonValue::obj([
            ("status", JsonValue::String("started".to_string())),
            ("name", JsonValue::String(name.to_string())),
            ("pid", JsonValue::Number(pid as i64)),
            (
                "socket_path",
                JsonValue::String(socket_path.to_string_lossy().into_owned()),
            ),
        ])),
        Ok(DaemonStartResult::AlreadyRunning { pid, socket_path }) => Ok(JsonValue::obj([
            ("status", JsonValue::String("already_running".to_string())),
            ("name", JsonValue::String(name.to_string())),
            ("pid", JsonValue::Number(pid as i64)),
            (
                "socket_path",
                JsonValue::String(socket_path.to_string_lossy().into_owned()),
            ),
        ])),
        Err(e) => Err(format!("failed to start daemon '{name}': {e}")),
    }
}

/// Handles `daemon.stop`.
pub fn handle_daemon_stop(params: &JsonValue) -> Result<JsonValue, String> {
    let runtime_dir = resolve_runtime_dir().map_err(|e| format!("runtime directory error: {e}"))?;
    let name = params
        .get("name")
        .and_then(JsonValue::as_str)
        .unwrap_or("default");
    let force = params
        .get("force")
        .and_then(JsonValue::as_bool)
        .unwrap_or(false);

    let outcome = if force {
        kill_or_abandon_daemon(&runtime_dir, name, true, FORCE_STOP_WAIT)
    } else {
        stop_daemon(&runtime_dir, name, false).map(|stopped| {
            if stopped { AbandonResult::Killed { pid: 0 } } else { AbandonResult::NotRunning }
        })
    };
    match outcome {
        Ok(AbandonResult::Abandoned { pid }) => Ok(JsonValue::obj([
            ("status", JsonValue::String("abandoned".to_string())),
            ("name", JsonValue::String(name.to_string())),
            ("pid", JsonValue::Number(i64::from(pid))),
            ("abandoned", JsonValue::Bool(true)),
        ])),
        Ok(AbandonResult::Killed { .. }) => Ok(JsonValue::obj([
            ("status", JsonValue::String("stopped".to_string())),
            ("name", JsonValue::String(name.to_string())),
        ])),
        Ok(AbandonResult::NotRunning) => Ok(JsonValue::obj([
            ("status", JsonValue::String("not_running".to_string())),
            ("name", JsonValue::String(name.to_string())),
        ])),
        Err(e) => Err(format!("failed to stop daemon '{name}': {e}")),
    }
}

/// Handles `daemon.switch`.
pub fn handle_daemon_switch(params: &JsonValue) -> Result<JsonValue, String> {
    let name = params
        .get("name")
        .and_then(JsonValue::as_str)
        .ok_or_else(|| "missing 'name' parameter for daemon.switch".to_string())?;

    Ok(JsonValue::obj([
        ("status", JsonValue::String("switched".to_string())),
        ("name", JsonValue::String(name.to_string())),
    ]))
}

/// Shared `restart` / `memory_max` / `memory_high` / `host_ptys` parsing for `daemon.start` and
/// `daemon.new`. `memory_*` accept "2G" strings or plain byte counts (high requires max).
fn parse_start_params(params: &JsonValue) -> Result<(RestartMode, MemoryLimits, bool), String> {
    let restart = match params.get("restart").and_then(JsonValue::as_str) {
        Some(v) => RestartMode::parse(v)?,
        None => RestartMode::Never,
    };
    let size = |k: &str| -> Option<String> {
        match params.get(k) {
            Some(JsonValue::String(s)) => Some(s.clone()),
            Some(JsonValue::Number(n)) => Some(n.to_string()),
            _ => None,
        }
    };
    let limits = MemoryLimits::from_args(size("memory_max").as_deref(), size("memory_high").as_deref())?;
    let host_ptys = params.get("host_ptys").and_then(JsonValue::as_bool).unwrap_or(false);
    Ok((restart, limits, host_ptys))
}

impl super::rpc::AutomationControlPlane {
    /// `daemon.new {name?, restart?, memory_max?, memory_high?, host_ptys?}`: creates a NEW daemon,
    /// lowered through `Action::Daemon(DaemonSupervisorOp::New)`. Without `name` the first free
    /// `daemon-N` is used; the chosen `name` is in the result. An existing name is an error.
    pub(super) fn rpc_daemon_new(&mut self, params: &JsonValue) -> Result<JsonValue, String> {
        use crate::action::{Action, DaemonSupervisorOp};
        let (restart, limits, host_ptys) = parse_start_params(params)?;
        let name = match params.get("name") {
            None | Some(JsonValue::Null) => None,
            Some(JsonValue::String(s)) => Some(s.clone()),
            Some(_) => return Err("'name' must be a string".to_string()),
        };
        let op = DaemonSupervisorOp::New { name, restart: Some(restart), limits: Some(limits).filter(|l| !l.is_unlimited()), host_ptys };
        self.apply_with_policy(Action::Daemon(op), super::rpc::SnapshotPolicy::Trusted)?;
        let data = self.wm.take_command_data().ok_or_else(|| "no daemon.new data".to_string())?;
        let v = JsonValue::parse(&data).ok_or_else(|| "invalid daemon.new data".to_string())?;
        if v.get("status").and_then(JsonValue::as_str) == Some("error") {
            return Err(v.get("error").and_then(JsonValue::as_str).unwrap_or("daemon.new failed").to_string());
        }
        Ok(v)
    }
}

impl super::rpc::AutomationControlPlane {
    /// `session.transfer {sessions?: [name], all?, to, takeover?, retire?}`: moves live sessions to
    /// another session host without restarting any shell; lowered through
    /// `Action::Daemon(DaemonSupervisorOp::SessionTransfer)`. Same gate as `daemon.stop`.
    pub(super) fn rpc_session_transfer(&mut self, params: &JsonValue) -> Result<JsonValue, String> {
        use crate::action::{Action, DaemonSupervisorOp};
        let to = params.get("to").and_then(JsonValue::as_str).ok_or("session.transfer needs 'to' (target daemon name)")?.to_string();
        let sessions = match params.get("sessions") {
            None | Some(JsonValue::Null) => Vec::new(),
            Some(JsonValue::Array(a)) => a.iter().map(|v| v.as_str().map(str::to_string).ok_or("'sessions' must be strings")).collect::<Result<_, _>>()?,
            Some(_) => return Err("'sessions' must be an array of names".to_string()),
        };
        let flag = |k: &str| params.get(k).and_then(JsonValue::as_bool).unwrap_or(false);
        let op = DaemonSupervisorOp::SessionTransfer { sessions, all: flag("all"), to, takeover: flag("takeover"), retire: flag("retire") };
        self.apply_with_policy(Action::Daemon(op), super::rpc::SnapshotPolicy::Trusted)?;
        Self::transfer_result(self.wm.take_command_data(), "session.transfer")
    }

    /// `daemon.restart {name?, live: true}`: live restart of a session host; lowered through
    /// `Action::Daemon(DaemonSupervisorOp::RestartLive)`.
    pub(super) fn rpc_daemon_restart(&mut self, params: &JsonValue) -> Result<JsonValue, String> {
        use crate::action::{Action, DaemonSupervisorOp};
        if params.get("live").and_then(JsonValue::as_bool) != Some(true) {
            return Err("daemon.restart needs {\"live\": true}: only a live restart (sessions and shells kept) exists".to_string());
        }
        let name = params.get("name").and_then(JsonValue::as_str).map(str::to_string);
        self.apply_with_policy(Action::Daemon(DaemonSupervisorOp::RestartLive { name }), super::rpc::SnapshotPolicy::Trusted)?;
        Self::transfer_result(self.wm.take_command_data(), "daemon.restart")
    }

    /// `daemon.migrate {source?, sessions?: [name], keep_source?}`: migrates live sessions from a
    /// shared host onto dedicated per-session hosts (`s-<session>-<gen>`); lowered through
    /// `Action::Daemon(DaemonSupervisorOp::MigrateSessions)`.
    pub(super) fn rpc_daemon_migrate(&mut self, params: &JsonValue) -> Result<JsonValue, String> {
        use crate::action::{Action, DaemonSupervisorOp};
        let source = match params.get("source") {
            None | Some(JsonValue::Null) => None,
            Some(JsonValue::String(s)) => Some(s.clone()),
            Some(_) => return Err("'source' must be a string".to_string()),
        };
        let sessions = match params.get("sessions") {
            None | Some(JsonValue::Null) => Vec::new(),
            Some(JsonValue::Array(a)) => a
                .iter()
                .map(|v| v.as_str().map(str::to_string).ok_or("'sessions' must be strings"))
                .collect::<Result<_, _>>()?,
            Some(_) => return Err("'sessions' must be an array of names".to_string()),
        };
        let keep_source = match params.get("keep_source") {
            None | Some(JsonValue::Null) => false,
            Some(JsonValue::Bool(b)) => *b,
            Some(_) => return Err("'keep_source' must be a boolean".to_string()),
        };
        let op = DaemonSupervisorOp::MigrateSessions { source, sessions, keep_source };
        self.apply_with_policy(Action::Daemon(op), super::rpc::SnapshotPolicy::Trusted)?;
        let data = self.wm.take_command_data().ok_or_else(|| "no daemon.migrate data".to_string())?;
        let v = JsonValue::parse(&data).ok_or_else(|| "invalid daemon.migrate data".to_string())?;
        if v.get("status").and_then(JsonValue::as_str) == Some("error") {
            // Preserve structured report when any session failed post-commit so callers keep
            // `post_commit`, `target_host`, and `target_pid` for already-moved live PTYs.
            let any_post_commit = v
                .get("failed")
                .and_then(JsonValue::as_array)
                .is_some_and(|arr| arr.iter().any(|f| f.get("post_commit").and_then(JsonValue::as_bool) == Some(true)));
            if !any_post_commit {
                return Err(v.get("error").and_then(JsonValue::as_str).unwrap_or("failed").to_string());
            }
        }
        Ok(v)
    }

    fn transfer_result(data: Option<String>, what: &str) -> Result<JsonValue, String> {
        let data = data.ok_or_else(|| format!("no {what} data"))?;
        let v = JsonValue::parse(&data).ok_or_else(|| format!("invalid {what} data"))?;
        if v.get("status").and_then(JsonValue::as_str) == Some("error") {
            return Err(v.get("error").and_then(JsonValue::as_str).unwrap_or("failed").to_string());
        }
        Ok(v)
    }
}
