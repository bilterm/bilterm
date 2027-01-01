//! First-class `bilterm agent|pane|workspace` subcommands (`HERDR-01`).
//!
//! Parsing is pure: [`parse`] turns argv into one [`RpcCall`] (method + JSON params) so every
//! subcommand lowers to the same JSON-RPC methods that MCP and `bilterm ctl` use, and so the
//! whole surface is unit-testable without a socket. `BILTERM_PANE_ID` becomes `from_pane`
//! (caller attribution and self-exclusion for `@semantic` selectors); `BILTERM_SOCKET` picks the
//! endpoint ([`resolve_endpoint`]).

pub mod agent_cmd;
mod coords_cmd;
mod director_cmd;
mod director_learning_cmd;
mod dispatch_cmd;
pub mod dispatch_watch;
mod editor_cmd;
mod find_cmd;
mod sem_cmd;
mod tmux_cmd;
pub mod wall_cmd;
pub mod daemon_cmd;
pub mod leading_opts;
pub mod on_flag;

use std::collections::BTreeMap;
use std::path::Path;

use crate::api::JsonValue;

/// Subcommand words owned by this module.
pub const CLI_COMMANDS: &[&str] = &["agent", "pane", "window", "workspace", "coords", "dispatch", "editor", "find", "sem", "repaint", "tmux", "tool", "director", "wall"];

/// True when `first` is one of [`CLI_COMMANDS`].
pub fn is_cli_command(first: Option<&str>) -> bool {
    first.is_some_and(|f| CLI_COMMANDS.contains(&f))
}

/// True when `args` invokes the local `bilterm dispatch watch ...` loop.
pub fn is_dispatch_watch(args: &[String]) -> bool {
    args.first().map(String::as_str) == Some("dispatch")
        && args.get(1).map(String::as_str) == Some("watch")
}

/// Environment the CLI inherits from the pane it runs in.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CliEnv {
    pub pane_id: Option<usize>,
    pub socket: Option<String>,
}

impl CliEnv {
    pub fn from_process() -> Self {
        Self {
            pane_id: std::env::var("BILTERM_PANE_ID").ok().and_then(|v| v.trim().parse().ok()),
            socket: std::env::var("BILTERM_SOCKET").ok().filter(|v| !v.trim().is_empty()),
        }
    }
}

/// Client-side polling of a `pending` result (used by `agent wait`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PollSpec {
    pub timeout_ms: u64,
    pub interval_ms: u64,
}

/// One JSON-RPC call a subcommand lowers to.
#[derive(Clone, Debug, PartialEq)]
pub struct RpcCall {
    pub method: String,
    pub params: JsonValue,
    pub poll: Option<PollSpec>,
}

/// Positionals plus `--flag [value]` options.
pub(crate) struct Parsed {
    pub pos: Vec<String>,
    pub flags: BTreeMap<String, Option<String>>,
}

const VALUE_FLAGS: &[&str] = &["timeout-ms", "until", "answer", "direction", "max-bytes", "name", "op", "turn", "lines", "pane", "style", "pid", "pgid", "sid", "pty", "cwd", "cmd", "user", "env", "title", "text", "session", "limit", "act", "send", "remote", "source", "since", "states", "from", "choice", "job-id", "kind", "placement", "agent", "prompt", "dir", "poll-ms", "iwq-lease", "json", "tool", "state", "hist", "daemon", "include-parked", "include-daemons", "include-all-history", "on"];
const BOOL_FLAGS: &[&str] = &["force", "enter", "allow-echo-lock", "blank", "print", "clear", "all", "detach", "redact", "switch", "signal", "focus", "once", "stdin", "auto", "no-parked", "no-daemons", "no-all-history"];

pub(crate) fn split_args(args: &[String]) -> Result<Parsed, String> {
    let mut pos = Vec::new();
    let mut flags = BTreeMap::new();
    let mut it = args.iter().peekable();
    let mut literal = false;
    while let Some(a) = it.next() {
        if literal || !a.starts_with("--") || a == "--" {
            if a == "--" && !literal {
                literal = true;
                continue;
            }
            pos.push(a.clone());
            continue;
        }
        let key = a.trim_start_matches("--");
        if let Some((k, v)) = key.split_once('=') {
            flags.insert(k.to_string(), Some(v.to_string()));
        } else if VALUE_FLAGS.contains(&key) {
            let v = it.next().ok_or_else(|| format!("--{key} needs a value"))?;
            flags.insert(key.to_string(), Some(v.clone()));
        } else if BOOL_FLAGS.contains(&key) {
            flags.insert(key.to_string(), None);
        } else {
            return Err(format!("unknown option --{key}"));
        }
    }
    Ok(Parsed { pos, flags })
}

impl Parsed {
    pub fn flag(&self, k: &str) -> Option<&str> {
        self.flags.get(k).and_then(|v| v.as_deref())
    }
    pub fn has(&self, k: &str) -> bool {
        self.flags.contains_key(k)
    }
}

pub(crate) fn str_val(v: &str) -> JsonValue {
    JsonValue::String(v.to_string())
}

/// Builds params with `from_pane` attached when the CLI runs inside a pane.
pub(crate) fn base_params(env: &CliEnv, entries: Vec<(&str, JsonValue)>) -> JsonValue {
    let mut v: Vec<(String, JsonValue)> = entries.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    if let Some(p) = env.pane_id {
        v.push(("from_pane".to_string(), JsonValue::Number(p as i64)));
    }
    JsonValue::obj(v)
}

fn call(method: &str, params: JsonValue) -> RpcCall {
    RpcCall { method: method.to_string(), params, poll: None }
}

/// Top-level usage text.
pub fn usage() -> String {
    "\
Usage:
  bilterm wall [--agents|--terminals|--session] <TEXT...|->   (one message to every agent and terminal; no TEXT reads stdin; needs [api] allow_config_write)
  bilterm wall --history [QUERY] | --cancel N | --resend N
  bilterm tmux list|refresh|manager|new-window|split [h|v]|new-session NAME|attach REMOTE [SESSION]|detach|kill-session|kill-window W|rename-session NEW|rename-window W NEW|select-window W  [--remote R] [--session S] [--name N] [--detach]
  bilterm agent list
  bilterm agent prompt <SELECTOR> <TEXT...>
  bilterm agent wait <SELECTOR> [--until idle|working|blocked|done|errored|attention] [--timeout-ms N]
  bilterm agent approve <SELECTOR> [--answer yes|y|n|no|esc] [--force]
  bilterm agent interrupt <SELECTOR> [--source LABEL]
  bilterm agent events [--since SEQ] [--timeout-ms N] [--states blocked,done,...]
  bilterm agent last-turn <SELECTOR> [--max-bytes N] [--redact]
  bilterm agent hud [open|close|toggle|next|prev|page-next|page-prev|select|approve|prompt|diff|zoom [SELECTOR]]
  bilterm agent replay <SELECTOR> [--turn ID] [--op open|close|prev|next|first|last|turn|scroll] [--lines N]
  bilterm agent watchdog
  bilterm agent guide [SELECTOR|all] [--print]   (no SELECTOR: return the agent guide; SELECTOR/all: inject it; `bilterm agents-md` prints it without a daemon)
  bilterm pane list
  bilterm pane spawn --job-id <id> [--kind build|agent] [--cwd DIR] [--session S] [--placement P] [--cmd CMD | --agent A --prompt P] [--title T] [--remote R] [--iwq-lease IDEA:WORKER:EPOCH] [--focus]
  bilterm pane read [SELECTOR] [--session NAME]
  bilterm pane split [h|v] [SELECTOR]
  bilterm pane focus <SELECTOR>
  bilterm pane zoom [SELECTOR]
  bilterm pane send <SELECTOR> <TEXT...> [--enter]
  bilterm pane mail [SELECTOR]
  bilterm pane mail-ack [SELECTOR | --all]
  bilterm pane remote [SELECTOR]
  bilterm window list
  bilterm window move [--switch] [--from SESSION] [ID] <TARGET_SESSION>
  bilterm window rename [ID] <NEW_NAME>
  bilterm window minimize|restore|shade [ID]   (minimize tray; restore without ID restores the last)
  bilterm tray list | restore [N] | close N | move N TO   (1-based tray positions)
  bilterm workspace list
  bilterm workspace select <NAME|wN>
  bilterm workspace new <NAME>
  bilterm workspace rename <NAME>
  bilterm editor open [PATH] | scratch [NAME] | save [--force] | saveas <PATH> [--force] | wrap [on|off] | find|findprev <TEXT> | undo | redo | goto <LINE> | revert | insert <TEXT> | text | status | close [--force]
  bilterm sem alias <NAME|clear> [--pane SELECTOR]   (per-pane alias for @phrase)
  bilterm sem resolve|explain|go <PHRASE> [--json] [--tool ID] [--state ST] [--session S] [--cwd D] [--cmd C] [--hist Q] [--daemon NAME] [--no-parked] [--no-daemons] [--no-all-history] [--include-parked BOOL] [--include-daemons BOOL] [--include-all-history BOOL]   (semantic address, e.g. @build; reply is JSON; put -- before a phrase word that starts with --)
  bilterm repaint   (force a full repaint of the host screen; same as `bilterm ctl ui.repaint`)
  bilterm coords resolve <COORD>   (e.g. d0:w1:main:y2)
  bilterm coords format [--pane N] [--style verbose|compact|daemon|off]
  bilterm tool register <JSON> | unregister <ID> | list | bind <TOOL_ID> [--pane N] | unbind [--pane N] | status
  bilterm director queue [FILTER...] [--all] | inspect <KEY> | unblock <KEY> [CHOICE] [--text TEXT] [--allow-echo-lock] | batch-unblock <KEY...> [--choice C] | snooze <KEY> [SECS] | advice <KEY> <HASH> <JSON> | advice-set <TARGET> (--json <JSON> | --stdin) | advice-clear <TARGET> | advice-request <TARGET>
  bilterm director policy [show|pause|resume] | auto pause|resume|eval | history [--auto] [--limit N] | rules [list|candidates|approve <ID> [allow|deny|ask]|reject <ID>]   (resume/approve/reject are refused over the API)
  bilterm dispatch run <file|-> | spawn --job-id <id> [--kind build|agent] [--cwd DIR] [--session S] [--placement P] [--cmd CMD | --agent A --prompt P] [--iwq-lease IDEA:WORKER:EPOCH] | list | status <id> | cancel <id> [--signal] | watch (--dir PATH | --cmd CMD) [--poll-ms N] [--once]
  bilterm find [--pid N --pgid N --sid N --pty P --cwd D --cmd C --name N --user U --env K[=V] --title T --text T --session S --pane N --tool ID --state ST --hist Q --daemon NAME --no-parked --no-daemons --no-all-history --include-parked BOOL --include-daemons BOOL --include-all-history BOOL --limit N] [--act locate|focus|send|beep|flash|select] [--send TEXT [--enter]] [--clear]

SELECTOR: w<N>:p<M> | p<M> | <id> | @claude | @agy | @idle | @working | @blocked | @done | @errored | @focused
Options: --on NAME|@tag     (agent, pane, ctl, say) run on a linked host, or every host with a tag (`:hosts connect`; needs [api] allow_config_write)
Selectors may name the host too: monster:w1:p2, @gpu
Options: --daemon-name NAME   talk to the named daemon (see `bilterm daemon list`); may come before or after the subcommand
Environment: BILTERM_DAEMON (named daemon), BILTERM_SOCKET (endpoint), BILTERM_PANE_ID (caller pane, excluded from @selectors)"
        .to_string()
}

/// Parses `args` (starting at the subcommand word) into one RPC call. `Err` carries a message
/// for the user (usage or the specific mistake).
pub fn parse(args: &[String], env: &CliEnv) -> Result<RpcCall, String> {
    let (cmd, rest) = args.split_first().ok_or_else(usage)?;
    // The message is free text: `bilterm wall` reads its own arguments.
    if cmd == "wall" {
        return wall_cmd::parse_wall(rest, env);
    }
    let sem_rest;
    let rest = if cmd == "sem" {
        sem_rest = sem_cmd::strip_json(rest);
        &sem_rest[..]
    } else {
        rest
    };
    let p = split_args(rest)?;
    let on = match p.flag("on") {
        Some(_) if !matches!(cmd.as_str(), "agent" | "pane") => return Err("--on works with ctl, agent, pane and say only".to_string()),
        Some(v) => Some(on_flag::check_target(v)?),
        None => None,
    };
    let mut out = match cmd.as_str() {
        "agent" => agent_cmd::parse_agent(&p, env),
        "pane" => parse_pane(&p, env),
        "window" => parse_window(&p, env),
        "tray" => parse_tray(&p, env),
        "workspace" => parse_workspace(&p),
        "coords" => coords_cmd::parse_coords(&p, env),
        "dispatch" => dispatch_cmd::parse_dispatch(&p, env),
        "editor" => editor_cmd::parse_editor(&p, env),
        "find" => find_cmd::parse_find(&p, env),
        "sem" => sem_cmd::parse_sem(&p, env),
        "tmux" => tmux_cmd::parse_tmux(&p, env),
        "tool" => director_cmd::parse_tool(&p, env),
        "director" => director_cmd::parse_director(&p, env),
        "repaint" | "redraw" => Ok(call("ui.repaint", base_params(env, vec![]))),
        other => Err(format!("unknown command '{other}'\n{}", usage())),
    }?;
    if let Some(on) = on {
        // A tag answers with one result per host, which the wait loop cannot poll.
        if out.poll.is_some() && on.starts_with('@') {
            return Err("agent wait needs one host, not a @tag".to_string());
        }
        on_flag::inject_on(&mut out.params, &on)?;
    }
    Ok(out)
}

fn parse_pane(p: &Parsed, env: &CliEnv) -> Result<RpcCall, String> {
    let (sub, rest) = p.pos.split_first().ok_or_else(usage)?;
    let sel = |i: usize| rest.get(i).map(|s| ("selector", str_val(s)));
    match sub.as_str() {
        "list" | "ls" => Ok(call("pane.list", base_params(env, vec![]))),
        "spawn" => dispatch_cmd::parse_spawn_call(p, env),
        "read" => {
            let session = p.flag("session").map(|s| ("session", str_val(s)));
            Ok(call("pane.read", base_params(env, sel(0).into_iter().chain(session).collect())))
        }
        "split" => {
            let (dir, selector) = match rest.first().map(String::as_str) {
                Some(d @ ("h" | "v" | "horizontal" | "vertical")) => (d.to_string(), rest.get(1)),
                _ => (p.flag("direction").unwrap_or("h").to_string(), rest.first()),
            };
            let mut e = vec![("direction", str_val(&dir))];
            if let Some(s) = selector {
                e.push(("selector", str_val(s)));
            }
            Ok(call("pane.split", base_params(env, e)))
        }
        "focus" => Ok(call("pane.focus", base_params(env, vec![sel(0).ok_or("pane focus needs a SELECTOR")?]))),
        "zoom" => Ok(call("pane.zoom", base_params(env, sel(0).into_iter().collect()))),
        "remote" => Ok(call("remote.status", base_params(env, sel(0).into_iter().collect()))),
        "mail" => Ok(call("pane.mail_state", base_params(env, sel(0).into_iter().collect()))),
        "mail-ack" => {
            let mut e: Vec<(&str, JsonValue)> = sel(0).into_iter().collect();
            if p.has("all") {
                e.push(("all", JsonValue::Bool(true)));
            }
            Ok(call("pane.mail_ack", base_params(env, e)))
        }
        "send" => {
            let selector = rest.first().ok_or("pane send needs SELECTOR and TEXT")?;
            if rest.len() < 2 {
                return Err("pane send needs SELECTOR and TEXT".to_string());
            }
            let mut e = vec![("selector", str_val(selector)), ("text", str_val(&rest[1..].join(" ")))];
            if p.has("enter") {
                e.push(("enter", JsonValue::Bool(true)));
            }
            if p.has("allow-echo-lock") {
                e.push(("allow_echo_lock", JsonValue::Bool(true)));
            }
            Ok(call("pane.send", base_params(env, e)))
        }
        other => Err(format!("unknown pane subcommand '{other}'\n{}", usage())),
    }
}

fn parse_window(p: &Parsed, env: &CliEnv) -> Result<RpcCall, String> {
    let (sub, rest) = p.pos.split_first().ok_or_else(usage)?;
    match sub.as_str() {
        "list" | "ls" => Ok(call("window.list", base_params(env, vec![]))),
        "move" => {
            let switch = p.has("switch");
            let from_session = p.flag("from").map(str::to_string);
            let (window_id, target_session) = match rest {
                [target] => (None, target.clone()),
                [id, target] => {
                    let n = id
                        .trim_start_matches('#')
                        .parse::<i64>()
                        .map_err(|_| "window move takes a numeric window ID")?;
                    (Some(n), target.clone())
                }
                _ => return Err("window move needs [--switch] [--from SESSION] [ID] <TARGET_SESSION>".to_string()),
            };
            let mut e = vec![("target_session", str_val(&target_session))];
            if let Some(id) = window_id {
                e.push(("window_id", JsonValue::Number(id)));
            }
            if let Some(from) = from_session {
                e.push(("from_session", str_val(&from)));
            }
            if switch {
                e.push(("switch", JsonValue::Bool(true)));
            }
            Ok(call("window.move", base_params(env, e)))
        }
        "rename" | "renname" | "name" => {
            if rest.is_empty() {
                return Err("window rename needs NEW_NAME (or ID NEW_NAME)".to_string());
            }
            let (window_id, new_name) = if rest.len() >= 2 && rest[0].parse::<usize>().is_ok() {
                (
                    rest[0].parse::<i64>().ok().map(JsonValue::Number),
                    rest[1..].join(" "),
                )
            } else {
                (None, rest.join(" "))
            };
            let mut e = vec![("new_name", str_val(&new_name))];
            if let Some(id) = window_id {
                e.push(("window_id", id));
            }
            Ok(call("window.rename", base_params(env, e)))
        }
        "undo" => Ok(call("window.undo", base_params(env, vec![]))),
        "float" | "unfloat" => {
            let mut e = Vec::new();
            let mut on: Option<bool> = (sub == "unfloat").then_some(false);
            let mut window_id: Option<i64> = None;
            for arg in rest {
                match arg.to_ascii_lowercase().as_str() {
                    "on" | "true" => on = Some(true),
                    "off" | "false" => on = Some(false),
                    _ => {
                        let id = arg
                            .trim_start_matches('#')
                            .parse::<i64>()
                            .map_err(|_| format!("window {sub} takes optional numeric window ID and [on|off]"))?;
                        window_id = Some(id);
                    }
                }
            }
            if let Some(id) = window_id {
                e.push(("window_id", JsonValue::Number(id)));
            }
            if let Some(flag) = on {
                e.push(("on", JsonValue::Bool(flag)));
            }
            Ok(call("window.float", base_params(env, e)))
        }
        "minimize" | "min" | "restore" | "shade" => {
            let method = match sub.as_str() {
                "restore" => "tray.restore",
                "shade" => "window.shade",
                _ => "tray.minimize",
            };
            let id = match rest.first() {
                Some(r) => Some(r.trim_start_matches('#').parse::<i64>().map_err(|_| format!("window {sub} takes a numeric window ID"))?),
                None => None,
            };
            Ok(call(method, base_params(env, id.map(|n| ("window_id", JsonValue::Number(n))).into_iter().collect())))
        }
        other => Err(format!("unknown window subcommand '{other}'\n{}", usage())),
    }
}

fn parse_tray(p: &Parsed, env: &CliEnv) -> Result<RpcCall, String> {
    let (sub, rest) = p.pos.split_first().ok_or_else(usage)?;
    let n = |i: usize, what: &str| -> Result<(&'static str, JsonValue), String> {
        let v = rest.get(i).ok_or_else(|| format!("tray {sub} needs {what}"))?;
        let k = if i == 0 { "item" } else { "to" };
        v.parse::<i64>().map(|n| (k, JsonValue::Number(n))).map_err(|_| format!("tray {sub}: '{v}' is not a number"))
    };
    match sub.as_str() {
        "list" | "ls" => Ok(call("tray.list", base_params(env, vec![]))),
        "restore" => Ok(call("tray.restore", base_params(env, rest.first().map(|_| n(0, "N")).transpose()?.into_iter().collect()))),
        "close" => Ok(call("tray.close", base_params(env, vec![n(0, "N")?]))),
        "move" => Ok(call("tray.move", base_params(env, vec![n(0, "N")?, n(1, "TO")?]))),
        other => Err(format!("unknown tray subcommand '{other}'\n{}", usage())),
    }
}

fn parse_workspace(p: &Parsed) -> Result<RpcCall, String> {
    let (sub, rest) = p.pos.split_first().ok_or_else(usage)?;
    let name = || {
        rest.first()
            .map(|n| JsonValue::obj([("name", str_val(n))]))
            .ok_or_else(|| format!("workspace {sub} needs a NAME"))
    };
    match sub.as_str() {
        "list" | "ls" => Ok(call("workspace.list", JsonValue::obj([] as [(&str, JsonValue); 0]))),
        "select" => Ok(call("workspace.select", name()?)),
        "new" => Ok(call("workspace.new", name()?)),
        "rename" => Ok(call("workspace.rename", name()?)),
        other => Err(format!("unknown workspace subcommand '{other}'\n{}", usage())),
    }
}

/// Explanation when `BILTERM_SOCKET` names a unix socket that no longer exists (the bilterm
/// instance that exported it exited), else `None`. Callers must not silently fall back to another
/// instance or the `default` daemon: that is a different target than the one the caller meant.
pub fn stale_env_socket(env: &CliEnv) -> Option<String> {
    let raw = env.socket.as_deref()?;
    let path = match raw.strip_prefix("unix:") {
        Some(p) => p,
        None if raw.contains(':') && !raw.starts_with('/') => return None, // host:port, not a file
        None => raw,
    };
    if Path::new(path).exists() {
        return None;
    }
    Some(format!(
        "bilterm: BILTERM_SOCKET={raw} points at a socket that no longer exists (stale: the bilterm instance that exported it has exited). \
         Not falling back to the 'default' daemon or another instance, because that would be a different target. \
         Unset BILTERM_SOCKET to use the default daemon, or name a target with --daemon NAME / BILTERM_DAEMON."
    ))
}

/// Picks the endpoint (`unix:PATH`): `BILTERM_SOCKET`, else the registry's newest live instance /
/// `bilterm.sock` link under `runtime`, else `None` (caller falls back to its default).
pub fn resolve_endpoint(env: &CliEnv, runtime: Option<&Path>) -> Option<String> {
    if let Some(s) = env.socket.as_deref() {
        return Some(if s.contains(':') && !s.starts_with('/') { s.to_string() } else { format!("unix:{s}") });
    }
    let rt = runtime?;
    crate::api::instance_registry::resolve_client_socket(rt, None).map(|p| format!("unix:{}", p.display()))
}

/// [`resolve_endpoint`] that, with no explicit `BILTERM_SOCKET`, prefers a running per-user session
/// host `main` (the thin-client host, found in `daemon_runtime`, the directory `bilterm daemon`
/// uses) over any other instance and over the model-only `default` daemon.
pub fn resolve_endpoint_prefer_main(env: &CliEnv, runtime: Option<&Path>, daemon_runtime: Option<&Path>) -> Option<String> {
    if env.socket.is_none()
        && let Some(p) = daemon_runtime.and_then(|d| crate::daemon::process::running_daemon_socket_in(d, "main"))
    {
        return Some(format!("unix:{}", p.display()));
    }
    resolve_endpoint(env, runtime)
}

/// Sends `call` and returns the final response line. Polls while `poll` is set and the result
/// status is `pending`, up to the deadline (then returns the last response with status `timeout`).
pub async fn run_call(
    call: &RpcCall,
    endpoint: &str,
    token: Option<&str>,
) -> crate::error::Result<String> {
    use crate::api::send_rpc_request_with_token;
    let started = std::time::Instant::now();
    loop {
        let resp = send_rpc_request_with_token(endpoint, &call.method, call.params.clone(), token).await?;
        let Some(poll) = call.poll else { return Ok(resp) };
        let pending = JsonValue::parse(&resp)
            .and_then(|v| v.get("result").and_then(|r| r.get("status")).and_then(|s| s.as_str().map(str::to_string)))
            .is_some_and(|s| s == "pending");
        if !pending {
            return Ok(resp);
        }
        if started.elapsed().as_millis() as u64 >= poll.timeout_ms {
            return Ok(resp.replacen("\"pending\"", "\"timeout\"", 1));
        }
        tokio::time::sleep(std::time::Duration::from_millis(poll.interval_ms)).await;
    }
}

#[cfg(test)]
mod prefer_main_tests {
    use super::*;

    #[test]
    fn a_running_main_host_beats_the_registry_but_never_an_explicit_socket() {
        let t = crate::secure_fs::short_tempdir();
        let rt = t.path();
        let none = CliEnv::default();
        assert_eq!(resolve_endpoint_prefer_main(&none, Some(rt), Some(rt)), None, "no main, no instances: nothing");
        let sock = crate::daemon::process::session_daemon_socket_path_in(rt, "main").unwrap();
        // This process stands in for a live host: it holds the lock record `main` would.
        let lock = match crate::daemon::supervisor::acquire_lock(rt, "main", sock.clone()).unwrap() {
            crate::daemon::supervisor::DaemonLockResult::Acquired(l) => l,
            other => panic!("{other:?}"),
        };
        assert_eq!(resolve_endpoint_prefer_main(&none, Some(rt), Some(rt)), Some(format!("unix:{}", sock.display())));
        assert_eq!(resolve_endpoint_prefer_main(&none, None, None), None, "no daemon runtime dir: falls through");
        let env = CliEnv { socket: Some("/run/x/explicit.sock".into()), ..CliEnv::default() };
        assert_eq!(resolve_endpoint_prefer_main(&env, Some(rt), Some(rt)).as_deref(), Some("unix:/run/x/explicit.sock"), "BILTERM_SOCKET always wins");
        drop(lock);
    }

    #[test]
    fn split_args_consumes_include_flag_values_space_and_equals() {
        let argv = |xs: &[&str]| xs.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
        let p = split_args(&argv(&[
            "--include-parked",
            "false",
            "--include-daemons=false",
            "--include-all-history",
            "true",
            "--no-parked",
            "@auth",
        ]))
        .unwrap();
        assert_eq!(p.pos, vec!["@auth".to_string()]);
        assert_eq!(p.flag("include-parked"), Some("false"));
        assert_eq!(p.flag("include-daemons"), Some("false"));
        assert_eq!(p.flag("include-all-history"), Some("true"));
        assert!(p.has("no-parked"));

        assert!(split_args(&argv(&["--include-parked"])).is_err());

        let sem_call = parse(
            &argv(&["sem", "resolve", "@auth", "--include-parked", "false", "--tool", "agy"]),
            &CliEnv::default(),
        )
        .unwrap();
        assert_eq!(sem_call.method, "sem.resolve");
        assert_eq!(sem_call.params.get("phrase").and_then(JsonValue::as_str), Some("auth"));
        assert_eq!(sem_call.params.get("include_parked").and_then(JsonValue::as_bool), Some(false));
        assert_eq!(sem_call.params.get("tool").and_then(JsonValue::as_str), Some("agy"));

        let find_call = parse(
            &argv(&["find", "--include-parked", "false", "--include-daemons=false", "--hist", "auth api"]),
            &CliEnv::default(),
        )
        .unwrap();
        assert_eq!(find_call.method, "find.locate");
        assert_eq!(find_call.params.get("include_parked").and_then(JsonValue::as_bool), Some(false));
        assert_eq!(find_call.params.get("include_daemons").and_then(JsonValue::as_bool), Some(false));
        assert_eq!(find_call.params.get("hist").and_then(JsonValue::as_str), Some("auth api"));

        let u = usage();
        for needle in ["--tool", "--state", "--hist", "--daemon", "--no-parked", "--no-daemons", "--no-all-history", "--include-parked"] {
            assert!(u.contains(needle), "usage missing {needle}");
        }
    }
}
