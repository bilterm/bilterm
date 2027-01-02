//! `bilterm daemon list|start|stop|status` and named-daemon targeting (`--daemon-name`,
//! `BILTERM_DAEMON`).
//!
//! These run against the runtime directory directly (lock records + registry), so they work
//! with no daemon running and for daemons started by hand (`bilterm --headless --name X`).

use std::path::Path;

use crate::daemon::list_view::{collect_rows, row_for, rows_json, table};
use crate::daemon::restart_policy::RestartMode;
use crate::daemon::limits::MemoryLimits;
use crate::daemon::supervisor::{ensure_started_opts, kill_or_abandon_daemon, stop_daemon, AbandonResult, DaemonStartResult, FORCE_STOP_WAIT};
use crate::secure_fs::validate_safe_name;

/// Switch that selects which named daemon a client command talks to.
pub const DAEMON_NAME_SWITCH: &str = "--daemon-name";
/// Environment fallback for [`DAEMON_NAME_SWITCH`].
pub const DAEMON_NAME_ENV: &str = "BILTERM_DAEMON";

/// One parsed `bilterm daemon ...` invocation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DaemonCmd {
    List { json: bool },
    Start { name: String, restart: RestartMode, limits: MemoryLimits, host_ptys: bool },
    /// `new [NAME]`: `name: None` = first free `daemon-N`; an existing name is refused.
    New { name: Option<String>, restart: RestartMode, limits: MemoryLimits, host_ptys: bool, json: bool },
    Stop { name: String, force: bool },
    Status { name: String, json: bool },
    /// `transfer [SESSION...|--all] --to DEST [--from NAME]`: ask host `from` to move sessions to `to`.
    Transfer { from: String, sessions: Vec<String>, all: bool, to: String },
    /// `restart --live [NAME]`: new process takes over every session of host NAME.
    Restart { name: String },
    /// `migrate [SOURCE] [--session NAME]... [--keep-source] [--json]`: move live sessions from a
    /// shared host onto dedicated per-session hosts (`s-<session>-<gen>`).
    Migrate { source: String, sessions: Vec<String>, keep_source: bool, json: bool },
    /// `logs [NAME] [-n N] [-f]`: the host's log file (`<runtime>/logs/host-NAME.log`); NAME defaults to `main`.
    Logs { name: String, lines: usize, follow: bool },
}

/// Lines `daemon logs` prints when `-n` is not given.
pub const DEFAULT_LOG_LINES: usize = 200;

/// Usage text for `bilterm daemon`.
pub fn usage() -> String {
    "\
Usage:
  bilterm daemon list [--json]              List daemons: status, PID, RSS, restarts, last exit
  bilterm daemon start [NAME] [--restart never|on-crash] [--memory-max SIZE] [--memory-high SIZE]
                                            Start daemon NAME in the background (no-op if running);
                                            on-crash respawns it with backoff (1s..60s) and stops after
                                            5 crashes in 120s (shown as 'failed').
                                            --memory-max (e.g. 2G) caps the host: a systemd user scope
                                            (MemoryMax, no swap, OOM kill) on Linux, else a best-effort RSS
                                            watchdog (SIGTERM, then SIGKILL). --memory-high must be below
                                            --memory-max and only throttles/warns
                                            --host-ptys: the host owns real PTYs (session host); a bare NAME 'main'
                                            starts as a session host (PTYs, attach, crash recovery)
  bilterm daemon new [NAME] [--host-ptys] [--restart ..] [--memory-max SIZE] [--memory-high SIZE] [--json]
                                            Create a NEW daemon; without NAME the first free daemon-N is
                                            used and printed. Refuses a NAME that already exists
  bilterm daemon stop [NAME] [--force]      Stop daemon NAME (SIGTERM; --force = SIGKILL)
  bilterm daemon status [NAME] [--json]     Show one daemon (exit 0 running, 3 otherwise)
  bilterm daemon logs [NAME] [-n N] [-f]    Show the last N (default 200) lines of a session host's log
                                            (NAME defaults to 'main'; -f follows; RUST_LOG sets verbosity
                                            for a host started afterwards). File: <runtime>/logs/host-NAME.log
  bilterm daemon transfer [SESSION...|--all] --to DEST [--from NAME]
                                            Move live sessions (shells keep running, same PIDs) from host
                                            NAME to host DEST (both need --host-ptys; unix only)
  bilterm daemon restart --live [NAME]      Replace host NAME with a fresh process of this binary; every
                                            session and shell moves over, nothing is killed or reset
  bilterm daemon migrate [SOURCE] [--session NAME]... [--keep-source] [--json]
                                            Migrate live sessions from shared host SOURCE (default 'main')
                                            onto dedicated per-session hosts (s-<session>-<gen>); retires
                                            SOURCE only after every session transfers and verifies (unix only)

NAME defaults to --daemon-name / BILTERM_DAEMON, else 'default'. Names: [A-Za-z0-9_-], max 64.
Each named daemon listens on its own socket (daemons/daemon-<NAME>.sock in the runtime dir);
target one from a client with `bilterm ctl --daemon-name NAME <METHOD>` or BILTERM_DAEMON=NAME."
        .to_string()
}

/// Removes the first `--daemon-name NAME` / `--daemon-name=NAME` from `args` (stopping at a
/// literal `--`) and returns the validated target, falling back to `env_value` (`BILTERM_DAEMON`).
pub fn take_daemon_target(args: &mut Vec<String>, env_value: Option<&str>) -> Result<Option<String>, String> {
    let mut found = None;
    let prefix = format!("{DAEMON_NAME_SWITCH}=");
    for i in 0..args.len() {
        if args[i] == "--" {
            break;
        }
        if args[i] == DAEMON_NAME_SWITCH {
            if i + 1 >= args.len() {
                return Err(format!("{DAEMON_NAME_SWITCH} needs a NAME"));
            }
            found = Some(args.remove(i + 1));
            args.remove(i);
            break;
        }
        if let Some(v) = args[i].strip_prefix(&prefix) {
            found = Some(v.to_string());
            args.remove(i);
            break;
        }
    }
    let target = found.or_else(|| env_value.map(str::trim).filter(|v| !v.is_empty()).map(str::to_string));
    if let Some(name) = &target {
        validate_safe_name(name).map_err(|e| format!("invalid daemon name '{name}': {e}"))?;
    }
    Ok(target)
}

/// Parses the words after `bilterm daemon`. `target` is the `--daemon-name` / env default name.
pub fn parse_daemon_args(args: &[String], target: Option<&str>) -> Result<DaemonCmd, String> {
    let mut pos = Vec::new();
    let (mut json, mut force, mut host_ptys) = (false, false, false);
    let mut restart = RestartMode::Never;
    let (mut mem_max, mut mem_high): (Option<String>, Option<String>) = (None, None);
    let (mut live, mut all, mut to, mut from): (bool, bool, Option<String>, Option<String>) = (false, false, None, None);
    let (mut keep_source, mut migrate_sessions): (bool, Vec<String>) = (false, Vec::new());
    let (mut follow, mut lines): (bool, Option<usize>) = (false, None);
    let mut args_it = args.iter();
    while let Some(a) = args_it.next() {
        match a.as_str() {
            "--live" => live = true,
            "--keep-source" => keep_source = true,
            "--session" => {
                let v = args_it.next().ok_or_else(|| format!("--session needs a session name\n{}", usage()))?;
                if v.starts_with('-') {
                    return Err(format!("--session needs a session name\n{}", usage()));
                }
                migrate_sessions.push(v.clone());
            }
            s if s.starts_with("--session=") => {
                let v = &s["--session=".len()..];
                if v.is_empty() {
                    return Err(format!("--session needs a session name\n{}", usage()));
                }
                migrate_sessions.push(v.to_string());
            }
            "--follow" => follow = true,
            "-n" | "--lines" => {
                let v = args_it.next().ok_or_else(|| format!("-n needs a line count\n{}", usage()))?;
                lines = Some(v.parse().map_err(|_| format!("-n needs a line count, got '{v}'\n{}", usage()))?);
            }
            "--all" => all = true,
            "--to" => to = Some(args_it.next().ok_or_else(|| format!("--to needs a daemon name\n{}", usage()))?.clone()),
            "--from" => from = Some(args_it.next().ok_or_else(|| format!("--from needs a daemon name\n{}", usage()))?.clone()),
            "--restart" => {
                let v = args_it.next().ok_or_else(|| format!("--restart needs never|on-crash\n{}", usage()))?;
                restart = RestartMode::parse(v)?;
            }
            s if s.starts_with("--restart=") => restart = RestartMode::parse(&s["--restart=".len()..])?,
            "--memory-max" => mem_max = Some(args_it.next().ok_or_else(|| format!("--memory-max needs a size\n{}", usage()))?.clone()),
            "--memory-high" => mem_high = Some(args_it.next().ok_or_else(|| format!("--memory-high needs a size\n{}", usage()))?.clone()),
            s if s.starts_with("--memory-max=") => mem_max = Some(s["--memory-max=".len()..].to_string()),
            s if s.starts_with("--memory-high=") => mem_high = Some(s["--memory-high=".len()..].to_string()),
            "--json" => json = true,
            "--host-ptys" => host_ptys = true,
            "--force" | "-f" => force = true,
            "-h" | "--help" | "help" => return Err(usage()),
            s if s.starts_with('-') => return Err(format!("unknown option {s}\n{}", usage())),
            _ => pos.push(a.as_str()),
        }
    }
    let sub = pos.first().copied().unwrap_or("list");
    if sub == "transfer" {
        let to = to.ok_or_else(|| format!("transfer needs --to <daemon>\n{}", usage()))?;
        let sessions: Vec<String> = pos[1..].iter().map(|s| s.to_string()).collect();
        if all && !sessions.is_empty() {
            return Err("use either session names or --all, not both".to_string());
        }
        let from = from.or_else(|| target.map(str::to_string)).unwrap_or_else(|| "default".to_string());
        validate_safe_name(&from).map_err(|e| format!("invalid daemon name '{from}': {e}"))?;
        validate_safe_name(&to).map_err(|e| format!("invalid daemon name '{to}': {e}"))?;
        return Ok(DaemonCmd::Transfer { from, sessions, all, to });
    }
    if sub == "restart" && !live {
        return Err(format!("only a live restart exists: bilterm daemon restart --live [NAME]\n{}", usage()));
    }
    if pos.len() > 2 {
        return Err(format!("too many arguments\n{}", usage()));
    }
    let name = || -> Result<String, String> {
        let n = pos.get(1).copied().or(target).unwrap_or("default");
        validate_safe_name(n).map_err(|e| format!("invalid daemon name '{n}': {e}"))?;
        Ok(n.to_string())
    };
    match sub {
        "list" | "ls" if pos.len() <= 1 => Ok(DaemonCmd::List { json }),
        "start" => Ok(DaemonCmd::Start { name: name()?, restart, limits: MemoryLimits::from_args(mem_max.as_deref(), mem_high.as_deref())?, host_ptys }),
        "new" => {
            let explicit = pos.get(1).copied().or(target);
            if let Some(n) = explicit {
                validate_safe_name(n).map_err(|e| format!("invalid daemon name '{n}': {e}"))?;
            }
            let limits = MemoryLimits::from_args(mem_max.as_deref(), mem_high.as_deref())?;
            Ok(DaemonCmd::New { name: explicit.map(str::to_string), restart, limits, host_ptys, json })
        }
        "stop" => Ok(DaemonCmd::Stop { name: name()?, force }),
        "logs" => {
            let n = pos.get(1).copied().or(target).unwrap_or("main");
            validate_safe_name(n).map_err(|e| format!("invalid daemon name '{n}': {e}"))?;
            // `-f` is `--force` for `stop`; for `logs` it means follow.
            Ok(DaemonCmd::Logs { name: n.to_string(), lines: lines.unwrap_or(DEFAULT_LOG_LINES), follow: follow || force })
        }
        "status" => Ok(DaemonCmd::Status { name: name()?, json }),
        "restart" => Ok(DaemonCmd::Restart { name: name()? }),
        "migrate" => {
            let src = pos.get(1).copied().or(target).unwrap_or("main");
            validate_safe_name(src).map_err(|e| format!("invalid daemon name '{src}': {e}"))?;
            Ok(DaemonCmd::Migrate { source: src.to_string(), sessions: migrate_sessions, keep_source, json })
        }
        other => Err(format!("unknown daemon subcommand '{other}'\n{}", usage())),
    }
}

/// `unix:PATH` endpoint of running daemon `name`, or a message saying it is not running.
pub fn resolve_daemon_endpoint(runtime_dir: &Path, name: &str) -> Result<String, String> {
    crate::daemon::process::running_daemon_socket_in(runtime_dir, name)
        .map(|p| format!("unix:{}", p.display()))
        .ok_or_else(|| format!("daemon '{name}' is not running (start it with `bilterm daemon start {name}`)"))
}

/// Runs `cmd` against `runtime_dir`, returning the text to print and the process exit code.
pub fn run(cmd: &DaemonCmd, runtime_dir: &Path) -> (String, i32) {
    match cmd {
        DaemonCmd::List { json } => {
            let rows = collect_rows(runtime_dir, true);
            if *json {
                (rows_json(&rows).to_json_string(), 0)
            } else {
                (table(&rows), 0)
            }
        }
        DaemonCmd::Status { name, json } => {
            let row = row_for(runtime_dir, name);
            let code = if row.status == "running" { 0 } else { 3 };
            if *json {
                return (row.to_json().to_json_string(), code);
            }
            let text = match (row.status, row.pid) {
                ("running", Some(pid)) => {
                    let note = if row.host_ptys == Some(false) {
                        format!(
                            "\n  WARNING: started without --host-ptys (model-only): panes have no shell and cannot run commands; `bilterm daemon stop {name}` then `bilterm daemon new {name} --host-ptys`"
                        )
                    } else {
                        String::new()
                    };
                    format!("daemon '{name}': running (PID {pid}, v{}, socket {}, ptys: {}){note}", row.version, row.socket, row.pty_text())
                }
                ("not-responding", Some(pid)) => {
                    let age = row.heartbeat_age_ms.map_or_else(|| "unknown".into(), |ms| format!("{:.1}s", ms as f64 / 1000.0));
                    format!(
                        "daemon '{name}': not responding (PID {pid}, last main-loop heartbeat {age} ago) — `bilterm daemon restart --live {name}` or `bilterm daemon stop {name} --force`"
                    )
                }
                ("abandoned", Some(pid)) => format!(
                    "daemon '{name}': abandoned (PID {pid} did not exit after SIGKILL) — start a replacement with `bilterm daemon start {name}`"
                ),
                ("crashed", Some(pid)) => format!(
                    "daemon '{name}': crashed (PID {pid} exited without cleanup) — `bilterm daemon start {name}` restarts it"
                ),
                ("failed", _) => format!(
                    "daemon '{name}': failed (crash loop, {} restarts, last exit {}) — `bilterm daemon start {name}` clears it",
                    row.restart_count,
                    row.last_exit_text()
                ),
                ("restarting", _) => {
                    format!("daemon '{name}': restarting after a crash ({} restarts, last exit {})", row.restart_count, row.last_exit_text())
                }
                _ => format!("daemon '{name}': not running"),
            };
            (text, code)
        }
        DaemonCmd::New { name, restart, limits, host_ptys, json } => {
            match crate::daemon::create::create_daemon(runtime_dir, name.as_deref(), *restart, *limits, *host_ptys) {
                Ok((chosen, DaemonStartResult::Started { pid, socket_path } | DaemonStartResult::AlreadyRunning { pid, socket_path }))
                    if *json =>
                {
                    let v = crate::api::json::JsonValue::obj([
                        ("name", crate::api::json::JsonValue::String(chosen)),
                        ("status", crate::api::json::JsonValue::String("started".into())),
                        ("pid", crate::api::json::JsonValue::Number(i64::from(pid))),
                        ("socket_path", crate::api::json::JsonValue::String(socket_path.display().to_string())),
                    ]);
                    (v.to_json_string(), 0)
                }
                Ok((chosen, DaemonStartResult::Started { pid, socket_path } | DaemonStartResult::AlreadyRunning { pid, socket_path })) => {
                    (format!("daemon '{chosen}' created (PID {pid}, socket {})", socket_path.display()), 0)
                }
                Err(e) => (format!("bilterm: {e}"), 1),
            }
        }
        // `main` is the session host every plain `bilterm` attaches to: a bare start needs real PTYs, the
        // attach socket and the journal recovery that only a host start does. An explicit `--host-ptys`
        // keeps the plain start (a host without attach).
        #[cfg(unix)]
        DaemonCmd::Start { name, host_ptys: false, .. } if name == crate::thin::ensure::HOST_NAME => match crate::thin::ensure::ensure_host_named(runtime_dir, name) {
            Ok(sock) => (format!("daemon '{name}' is running as a session host (socket {})", sock.display()), 0),
            Err(e) => (format!("bilterm: failed to start daemon '{name}': {e}"), 1),
        },
        DaemonCmd::Start { name, restart, limits, host_ptys } => match ensure_started_opts(runtime_dir, name, *restart, *limits, *host_ptys) {
            Ok(DaemonStartResult::Started { pid, socket_path }) => {
                (format!("daemon '{name}' started (PID {pid}, socket {})", socket_path.display()), 0)
            }
            Ok(DaemonStartResult::AlreadyRunning { pid, socket_path }) => {
                (format!("daemon '{name}' is already running (PID {pid}, socket {})", socket_path.display()), 0)
            }
            Err(e) => (format!("bilterm: failed to start daemon '{name}': {e}"), 1),
        },
        DaemonCmd::Transfer { from, sessions, all, to } => run_transfer(runtime_dir, from, sessions, *all, to),
        DaemonCmd::Restart { name } => run_restart(runtime_dir, name),
        DaemonCmd::Migrate { source, sessions, keep_source, json } => {
            run_migrate(runtime_dir, source, sessions, *keep_source, *json)
        }
        DaemonCmd::Logs { name, lines, follow } => run_logs(runtime_dir, name, *lines, *follow),
        DaemonCmd::Stop { name, force: true } => match kill_or_abandon_daemon(runtime_dir, name, true, FORCE_STOP_WAIT) {
            Ok(AbandonResult::Killed { .. }) => (format!("daemon '{name}' stopped"), 0),
            Ok(AbandonResult::NotRunning) => (format!("daemon '{name}' was not running"), 0),
            Ok(AbandonResult::Abandoned { pid }) => (
                format!("daemon '{name}' abandoned (PID {pid} did not exit after SIGKILL; start a replacement with `bilterm daemon new --host-ptys`)"),
                0,
            ),
            Err(e) => (format!("bilterm: failed to stop daemon '{name}': {e}"), 1),
        },
        DaemonCmd::Stop { name, force: false } => match stop_daemon(runtime_dir, name, false) {
            Ok(true) => (format!("daemon '{name}' stopped"), 0),
            Ok(false) => (format!("daemon '{name}' was not running"), 0),
            Err(e) => (format!("bilterm: failed to stop daemon '{name}': {e}"), 1),
        },
    }
}

/// `daemon logs`: prints the tail (and with `follow`, keeps streaming until interrupted).
fn run_logs(runtime_dir: &Path, name: &str, lines: usize, follow: bool) -> (String, i32) {
    use crate::daemon::hostlog;
    let path = match hostlog::log_path(runtime_dir, name) {
        Ok(p) => p,
        Err(e) => return (format!("bilterm: {e}"), 2),
    };
    let tail = match hostlog::tail_lines(&path, lines) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return (format!("bilterm: no log for host '{name}' yet ({}); only session hosts (--host-ptys) write one, start it with `bilterm --thin` or `bilterm daemon start {name} --host-ptys`", path.display()), 1);
        }
        Err(e) => return (format!("bilterm: cannot read {}: {e}", path.display()), 1),
    };
    if !follow {
        return (tail, 0);
    }
    if !tail.is_empty() {
        println!("{tail}");
    }
    let mut out = std::io::stdout();
    match hostlog::follow(&path, &mut out, || false) {
        Ok(()) => (String::new(), 0),
        Err(e) => (format!("bilterm: {e}"), 1),
    }
}

#[cfg(unix)]
fn run_transfer(runtime_dir: &Path, from: &str, sessions: &[String], all: bool, to: &str) -> (String, i32) {
    let Some(sock) = crate::daemon::process::running_daemon_socket_in(runtime_dir, from) else {
        return (format!("bilterm: daemon '{from}' is not running"), 1);
    };
    let list = sessions.iter().map(|s| format!("{s:?}")).collect::<Vec<_>>().join(",");
    let params = format!("{{\"sessions\":[{list}],\"all\":{all},\"to\":{to:?}}}");
    match crate::daemon::restart_live::rpc_call(&sock, "session.transfer", &params, std::time::Duration::from_secs(60)) {
        Ok(v) => (v.to_json_string(), 0),
        Err(e) => (format!("bilterm: transfer failed: {e}"), 1),
    }
}

#[cfg(unix)]
fn run_restart(runtime_dir: &Path, name: &str) -> (String, i32) {
    match crate::daemon::restart_live::restart_live(None, runtime_dir, name) {
        Ok(r) => (
            format!(
                "daemon '{}' restarted live: PID {} -> {}, {} window(s) in {} session(s) kept (shell PIDs unchanged: {:?}){}",
                r.name, r.old_pid, r.new_pid, r.panes, r.sessions.len(), r.pids,
                if r.new_is_serving { "" } else { "; the new daemon is still starting" }
            ),
            0,
        ),
        Err(e) => (format!("bilterm: live restart failed: {e}"), 1),
    }
}

#[cfg(unix)]
fn run_migrate(runtime_dir: &Path, source: &str, sessions: &[String], keep_source: bool, json: bool) -> (String, i32) {
    use crate::api::json::JsonValue;
    let subset = (!sessions.is_empty()).then_some(sessions);
    match crate::daemon::restart_live::migrate_sessions_to_per_session_hosts(None, runtime_dir, source, subset, !keep_source) {
        Ok(r) => {
            let code = if r.failed.is_empty() { 0 } else { 1 };
            if json {
                let migrated = JsonValue::Array(
                    r.migrated
                        .iter()
                        .map(|m| {
                            let mut row = vec![
                                ("session", JsonValue::String(m.session.clone())),
                                ("host", JsonValue::String(m.host.clone())),
                                ("generation", JsonValue::Number(m.generation as i64)),
                                ("pid", JsonValue::Number(i64::from(m.pid))),
                                ("panes", JsonValue::Number(m.panes as i64)),
                                ("pids", JsonValue::Array(m.pids.iter().map(|p| JsonValue::Number(i64::from(*p))).collect())),
                            ];
                            if let Some(kept) = m.pause_kept {
                                row.push(("director_paused", JsonValue::Bool(kept)));
                            }
                            JsonValue::obj(row)
                        })
                        .collect(),
                );
                let failed = JsonValue::Array(
                    r.failed
                        .iter()
                        .map(|f| {
                            let mut row = vec![
                                ("session", JsonValue::String(f.session.clone())),
                                ("error", JsonValue::String(f.error.clone())),
                                ("post_commit", JsonValue::Bool(f.post_commit)),
                            ];
                            if let Some(ref h) = f.target_host {
                                row.push(("target_host", JsonValue::String(h.clone())));
                            }
                            if let Some(p) = f.target_pid {
                                row.push(("target_pid", JsonValue::Number(i64::from(p))));
                            }
                            JsonValue::obj(row)
                        })
                        .collect(),
                );
                let v = JsonValue::obj([
                    (
                        "status",
                        JsonValue::String(
                            if r.failed.is_empty() {
                                "migrated"
                            } else if r.migrated.is_empty() {
                                "error"
                            } else {
                                "partial"
                            }
                            .into(),
                        ),
                    ),
                    ("source", JsonValue::String(r.source)),
                    ("migrated", migrated),
                    ("skipped", JsonValue::Array(r.skipped.into_iter().map(JsonValue::String).collect())),
                    ("failed", failed),
                    ("source_retired", JsonValue::Bool(r.source_retired)),
                ]);
                return (v.to_json_string(), code);
            }
            let mut lines = Vec::new();
            for m in &r.migrated {
                lines.push(format!(
                    "migrated session '{}' -> host '{}' (gen {}, PID {}, {} window(s), shell PIDs {:?})",
                    m.session, m.host, m.generation, m.pid, m.panes, m.pids
                ));
            }
            for s in &r.skipped {
                lines.push(format!("skipped session '{}' (already on its per-session host '{}')", s, r.source));
            }
            for f in &r.failed {
                if f.post_commit {
                    lines.push(format!(
                        "FAILED POST-COMMIT session '{}' (moved to host '{}' PID {:?}, needs verification): {}",
                        f.session,
                        f.target_host.as_deref().unwrap_or("unknown"),
                        f.target_pid,
                        f.error
                    ));
                } else {
                    lines.push(format!("FAILED session '{}' (kept intact on '{}'): {}", f.session, r.source, f.error));
                }
            }
            lines.push(format!(
                "source '{}': {}",
                r.source,
                if r.source_retired { "retired" } else { "kept running" }
            ));
            (lines.join("\n"), code)
        }
        Err(e) => (format!("bilterm: migration failed: {e}"), 1),
    }
}

#[cfg(not(unix))]
fn run_transfer(_: &Path, _: &str, _: &[String], _: bool, _: &str) -> (String, i32) {
    ("bilterm: session transfer is unix only".to_string(), 1)
}

#[cfg(not(unix))]
fn run_restart(_: &Path, _: &str) -> (String, i32) {
    ("bilterm: live restart is unix only".to_string(), 1)
}

#[cfg(not(unix))]
fn run_migrate(_: &Path, _: &str, _: &[String], _: bool, _: bool) -> (String, i32) {
    ("bilterm: session migration is unix only".to_string(), 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parses_logs_with_main_as_the_default_host() {
        let logs = |name: &str, lines, follow| Ok(DaemonCmd::Logs { name: name.into(), lines, follow });
        assert_eq!(parse_daemon_args(&v(&["logs"]), None), logs("main", DEFAULT_LOG_LINES, false));
        assert_eq!(parse_daemon_args(&v(&["logs", "main", "-f"]), None), logs("main", DEFAULT_LOG_LINES, true));
        assert_eq!(parse_daemon_args(&v(&["logs", "--follow", "-n", "5", "beta"]), None), logs("beta", 5, true));
        assert_eq!(parse_daemon_args(&v(&["logs"]), Some("gamma")), logs("gamma", DEFAULT_LOG_LINES, false));
        assert!(parse_daemon_args(&v(&["logs", "-n"]), None).unwrap_err().contains("line count"));
        assert!(parse_daemon_args(&v(&["logs", "-n", "x"]), None).unwrap_err().contains("line count"));
        assert!(parse_daemon_args(&v(&["logs", "../x"]), None).unwrap_err().contains("invalid daemon name"));
    }

    #[test]
    fn logs_reads_the_host_log_tail_and_explains_a_missing_one() {
        let t = crate::secure_fs::short_tempdir();
        let (msg, code) = run(&DaemonCmd::Logs { name: "main".into(), lines: 5, follow: false }, t.path());
        assert_eq!(code, 1);
        assert!(msg.contains("no log for host 'main'"), "{msg}");
        let mut log = crate::daemon::hostlog::RotatingLog::open_host(t.path(), "main").unwrap();
        for i in 0..10 {
            log.write_line(&format!("line {i}")).unwrap();
        }
        let (msg, code) = run(&DaemonCmd::Logs { name: "main".into(), lines: 3, follow: false }, t.path());
        assert_eq!((msg.as_str(), code), ("line 7\nline 8\nline 9", 0));
    }

    #[test]
    fn parses_subcommands_and_defaults() {
        assert_eq!(parse_daemon_args(&v(&[]), None), Ok(DaemonCmd::List { json: false }));
        assert_eq!(parse_daemon_args(&v(&["ls", "--json"]), None), Ok(DaemonCmd::List { json: true }));
        assert_eq!(parse_daemon_args(&v(&["start", "alpha"]), None), Ok(DaemonCmd::Start { name: "alpha".into(), restart: RestartMode::Never, limits: MemoryLimits::default(), host_ptys: false }));
        assert_eq!(parse_daemon_args(&v(&["start"]), None), Ok(DaemonCmd::Start { name: "default".into(), restart: RestartMode::Never, limits: MemoryLimits::default(), host_ptys: false }));
        assert_eq!(
            parse_daemon_args(&v(&["start", "--restart", "on-crash", "w"]), None),
            Ok(DaemonCmd::Start { name: "w".into(), restart: RestartMode::OnCrash, limits: MemoryLimits::default(), host_ptys: false })
        );
        assert_eq!(
            parse_daemon_args(&v(&["start", "--restart=never"]), None),
            Ok(DaemonCmd::Start { name: "default".into(), restart: RestartMode::Never, limits: MemoryLimits::default(), host_ptys: false })
        );
        assert!(parse_daemon_args(&v(&["start", "--restart", "always"]), None).unwrap_err().contains("invalid restart"));
        assert!(parse_daemon_args(&v(&["start", "--restart"]), None).unwrap_err().contains("needs"));
        assert_eq!(
            parse_daemon_args(&v(&["stop", "beta", "--force"]), None),
            Ok(DaemonCmd::Stop { name: "beta".into(), force: true })
        );
        assert_eq!(
            parse_daemon_args(&v(&["--force", "stop"]), Some("gamma")),
            Ok(DaemonCmd::Stop { name: "gamma".into(), force: true })
        );
        assert_eq!(
            parse_daemon_args(&v(&["status"]), Some("gamma")),
            Ok(DaemonCmd::Status { name: "gamma".into(), json: false })
        );
        // An explicit NAME beats the --daemon-name / env default.
        assert_eq!(
            parse_daemon_args(&v(&["status", "alpha", "--json"]), Some("gamma")),
            Ok(DaemonCmd::Status { name: "alpha".into(), json: true })
        );
    }

    #[test]
    fn rejects_bad_input() {
        assert!(parse_daemon_args(&v(&["start", "../evil"]), None).unwrap_err().contains("invalid daemon name"));
        assert!(parse_daemon_args(&v(&["restart"]), None).unwrap_err().contains("live restart"));
        assert_eq!(parse_daemon_args(&v(&["restart", "--live", "w"]), None), Ok(DaemonCmd::Restart { name: "w".into() }));
        assert_eq!(
            parse_daemon_args(&v(&["migrate"]), None),
            Ok(DaemonCmd::Migrate { source: "main".into(), sessions: vec![], keep_source: false, json: false })
        );
        assert_eq!(
            parse_daemon_args(&v(&["migrate", "shared", "--session", "work", "--session=ops", "--keep-source", "--json"]), None),
            Ok(DaemonCmd::Migrate { source: "shared".into(), sessions: vec!["work".into(), "ops".into()], keep_source: true, json: true })
        );
        assert!(parse_daemon_args(&v(&["migrate", "--session"]), None).is_err());
        assert!(parse_daemon_args(&v(&["migrate", "../bad"]), None).is_err());
        assert_eq!(
            parse_daemon_args(&v(&["transfer", "a", "b", "--to", "z"]), Some("src")),
            Ok(DaemonCmd::Transfer { from: "src".into(), sessions: vec!["a".into(), "b".into()], all: false, to: "z".into() })
        );
        assert!(parse_daemon_args(&v(&["transfer", "a"]), None).unwrap_err().contains("--to"));
        assert!(parse_daemon_args(&v(&["stop", "a", "b"]), None).unwrap_err().contains("too many"));
        assert!(parse_daemon_args(&v(&["list", "--bogus"]), None).unwrap_err().contains("unknown option"));
        assert!(parse_daemon_args(&v(&["list", "extra"]), None).is_err());
        assert!(parse_daemon_args(&v(&["--help"]), None).unwrap_err().starts_with("Usage:"));
    }

    #[test]
    fn takes_daemon_target_from_switch_then_env() {
        let mut a = v(&["ctl", "--daemon-name", "alpha", "daemon.status"]);
        assert_eq!(take_daemon_target(&mut a, Some("envd")), Ok(Some("alpha".into())));
        assert_eq!(a, v(&["ctl", "daemon.status"]));

        let mut a = v(&["pane", "list", "--daemon-name=beta"]);
        assert_eq!(take_daemon_target(&mut a, None), Ok(Some("beta".into())));
        assert_eq!(a, v(&["pane", "list"]));

        let mut a = v(&["ctl", "daemon.status"]);
        assert_eq!(take_daemon_target(&mut a, Some(" envd ")), Ok(Some("envd".into())));
        assert_eq!(take_daemon_target(&mut a, Some("")), Ok(None));
        assert_eq!(take_daemon_target(&mut a, None), Ok(None));
        assert_eq!(a, v(&["ctl", "daemon.status"]));
    }

    #[test]
    fn daemon_target_edge_cases() {
        // Text after a literal `--` is payload, never a switch.
        let mut a = v(&["pane", "send", "p1", "--", "--daemon-name", "x"]);
        assert_eq!(take_daemon_target(&mut a, None), Ok(None));
        assert_eq!(a.len(), 6);

        let mut a = v(&["ctl", "--daemon-name"]);
        assert!(take_daemon_target(&mut a, None).unwrap_err().contains("needs a NAME"));
        let mut a = v(&["ctl", "--daemon-name", "a/b"]);
        assert!(take_daemon_target(&mut a, None).unwrap_err().contains("invalid daemon name"));
        let mut a = v(&["ctl"]);
        assert!(take_daemon_target(&mut a, Some("../x")).is_err());
    }

    #[test]
    fn list_status_and_endpoint_on_empty_runtime_dir() {
        let dir = crate::secure_fs::short_tempdir();
        let (text, code) = run(&DaemonCmd::List { json: false }, dir.path());
        assert!(text.starts_with("No bilterm daemons running"), "{text}");
        assert_eq!(code, 0);
        assert_eq!(run(&DaemonCmd::List { json: true }, dir.path()).0, r#"{"daemons":[]}"#);
        let (text, code) = run(&DaemonCmd::Status { name: "alpha".into(), json: false }, dir.path());
        assert_eq!((text.as_str(), code), ("daemon 'alpha': not running", 3));
        let (text, code) = run(&DaemonCmd::Stop { name: "alpha".into(), force: false }, dir.path());
        assert_eq!((text.as_str(), code), ("daemon 'alpha' was not running", 0));
        assert!(resolve_daemon_endpoint(dir.path(), "alpha").unwrap_err().contains("bilterm daemon start alpha"));
    }

    #[test]
    fn lists_and_resolves_a_lock_holding_daemon() {
        use crate::daemon::supervisor::{acquire_lock, DaemonLockResult};
        let dir = crate::secure_fs::short_tempdir();
        let sock = dir.path().join("custom.sock");
        let DaemonLockResult::Acquired(lock) = acquire_lock(dir.path(), "alpha", sock.clone()).unwrap() else {
            panic!("expected to acquire the lock");
        };
        assert_eq!(resolve_daemon_endpoint(dir.path(), "alpha"), Ok(format!("unix:{}", sock.display())));
        let (text, code) = run(&DaemonCmd::Status { name: "alpha".into(), json: false }, dir.path());
        assert!(text.contains("running") && text.contains("custom.sock"), "{text}");
        assert_eq!(code, 0);
        let (text, _) = run(&DaemonCmd::List { json: false }, dir.path());
        assert!(text.contains("alpha") && text.contains("running"), "{text}");
        drop(lock);
        assert!(resolve_daemon_endpoint(dir.path(), "alpha").is_err());
    }
}
