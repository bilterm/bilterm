//! `bilterm dispatch ...` and `bilterm pane spawn ...` CLI subcommands (`UNI-R01`).
//!
//! Lowers cleanly to `pane.spawn`, `dispatch.batch`, `dispatch.list`, `dispatch.status`,
//! and `dispatch.cancel`; `bilterm dispatch watch` runs locally via [`super::dispatch_watch`].

use std::io::Read;

use crate::api::JsonValue;
use crate::wm::dispatch::DispatchBatchSpec;

use super::{CliEnv, Parsed, RpcCall, base_params, str_val};

pub(super) const DISPATCH_USAGE: &str = "\
usage:
  bilterm dispatch run <file|->
  bilterm dispatch spawn --job-id <id> [--kind build|agent] [--cwd DIR] [--session S] [--placement P] [--cmd CMD | --agent A --prompt P] [--title T] [--remote R] [--focus]
  bilterm dispatch list
  bilterm dispatch status <id>
  bilterm dispatch cancel <id> [--signal]
  bilterm dispatch watch (--dir <path> | --cmd <cmd>) [--poll-ms <ms>] [--once]";

/// Parses `bilterm dispatch ...` into one JSON-RPC call.
pub(super) fn parse_dispatch(p: &Parsed, env: &CliEnv) -> Result<RpcCall, String> {
    let (sub, rest) = p.pos.split_first().ok_or_else(|| DISPATCH_USAGE.to_string())?;
    match sub.as_str() {
        "run" => {
            let source = rest.first().ok_or_else(|| "dispatch run needs <file|->".to_string())?;
            let raw = read_batch_spec(source)?;
            parse_run_spec(&raw, env)
        }
        "spawn" => parse_spawn_call(p, env),
        "list" | "ls" => Ok(RpcCall {
            method: "dispatch.list".to_string(),
            params: base_params(env, vec![]),
            poll: None,
        }),
        "status" => {
            let id = rest.first().ok_or_else(|| "dispatch status needs <id>".to_string())?;
            Ok(RpcCall {
                method: "dispatch.status".to_string(),
                params: base_params(env, vec![("job_id", str_val(id))]),
                poll: None,
            })
        }
        "cancel" => {
            let id = rest.first().ok_or_else(|| "dispatch cancel needs <id>".to_string())?;
            Ok(RpcCall {
                method: "dispatch.cancel".to_string(),
                params: base_params(
                    env,
                    vec![
                        ("job_id", str_val(id)),
                        ("signal_only", JsonValue::Bool(p.has("signal"))),
                    ],
                ),
                poll: None,
            })
        }
        "watch" => Err(
            "dispatch watch runs as a local loop via `bilterm dispatch watch` (dispatch_watch::run_watch), not a single-shot RPC call"
                .to_string(),
        ),
        other => Err(format!("unknown dispatch subcommand '{other}'\n{DISPATCH_USAGE}")),
    }
}

/// Parses `bilterm dispatch spawn ...` and `bilterm pane spawn ...` into `pane.spawn`.
pub(super) fn parse_spawn_call(p: &Parsed, env: &CliEnv) -> Result<RpcCall, String> {
    let job_id = p
        .flag("job-id")
        .ok_or_else(|| "spawn needs --job-id <id>".to_string())?;
    let mut e = vec![("job_id", str_val(job_id))];

    let kind = p.flag("kind").unwrap_or("build");
    if !matches!(kind, "build" | "agent") {
        return Err(format!("invalid --kind '{kind}' (expected build or agent)"));
    }
    e.push(("kind", str_val(kind)));

    if let Some(raw_placement) = p.flag("placement") {
        let placement = match raw_placement {
            "split_h" | "split-h" => "split_h",
            "split_v" | "split-v" => "split_v",
            "tab" => "tab",
            "float" => "float",
            "minimized" => "minimized",
            other => {
                return Err(format!(
                    "invalid --placement '{other}' (expected split_h, split_v, tab, float, or minimized)"
                ));
            }
        };
        e.push(("placement", str_val(placement)));
    }

    for (flag, key) in [
        ("cwd", "cwd"),
        ("session", "session"),
        ("cmd", "command"),
        ("agent", "agent"),
        ("prompt", "prompt"),
        ("title", "title"),
        ("remote", "remote"),
        ("iwq-lease", "iwq_lease"),
    ] {
        if let Some(val) = p.flag(flag) {
            e.push((key, str_val(val)));
        }
    }
    if p.flag("iwq-lease").is_none()
        && let Some(lease) = iwq_lease_from_env(
            std::env::var("IWQ_IDEA_ID").ok().as_deref(),
            std::env::var("IWQ_LEASE_EPOCH").ok().as_deref(),
            std::env::var("IWQ_WORKER").ok().as_deref(),
        )
    {
        e.push(("iwq_lease", str_val(&lease)));
    }
    if p.has("focus") {
        e.push(("focus", JsonValue::Bool(true)));
    }

    Ok(RpcCall {
        method: "pane.spawn".to_string(),
        params: base_params(env, e),
        poll: None,
    })
}

/// Synthesizes `<idea_id>:<worker>:<epoch>` from `IWQ_*` env vars when both idea and epoch are non-empty.
fn iwq_lease_from_env(
    idea_id: Option<&str>,
    epoch: Option<&str>,
    worker: Option<&str>,
) -> Option<String> {
    let idea = idea_id.map(str::trim).filter(|s| !s.is_empty())?;
    let epoch = epoch.map(str::trim).filter(|s| !s.is_empty())?;
    let worker = worker
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("bilterm");
    Some(format!("{idea}:{worker}:{epoch}"))
}

fn read_batch_spec(source: &str) -> Result<String, String> {
    if source == "-" {
        let mut buf = String::new();
        std::io::stdin()
            .read_to_string(&mut buf)
            .map_err(|e| format!("failed to read dispatch spec from stdin: {e}"))?;
        Ok(buf)
    } else {
        std::fs::read_to_string(source)
            .map_err(|e| format!("failed to read dispatch spec '{source}': {e}"))
    }
}

fn parse_run_spec(raw: &str, env: &CliEnv) -> Result<RpcCall, String> {
    // Validate JSON/TOML syntax before contacting the daemon; hook policy stays daemon-side.
    DispatchBatchSpec::parse_str(raw)?;
    Ok(RpcCall {
        method: "dispatch.batch".to_string(),
        params: base_params(env, vec![("spec", str_val(raw))]),
        poll: None,
    })
}

#[cfg(test)]
mod tests {
    use crate::api::JsonValue;
    use crate::cli::{CliEnv, parse};

    fn args(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn parses_dispatch_and_pane_spawn_cli_commands() {
        let env = CliEnv {
            pane_id: Some(3),
            socket: None,
        };

        let list = parse(&args(&["dispatch", "list"]), &env).unwrap();
        assert_eq!(list.method, "dispatch.list");
        assert_eq!(list.params.get("from_pane").and_then(JsonValue::as_i64), Some(3));

        let status = parse(&args(&["dispatch", "status", "b1"]), &env).unwrap();
        assert_eq!(status.method, "dispatch.status");
        assert_eq!(status.params.get("job_id").and_then(JsonValue::as_str), Some("b1"));

        let cancel = parse(&args(&["dispatch", "cancel", "b1", "--signal"]), &env).unwrap();
        assert_eq!(cancel.method, "dispatch.cancel");
        assert_eq!(cancel.params.get("job_id").and_then(JsonValue::as_str), Some("b1"));
        assert_eq!(cancel.params.get("signal_only").and_then(JsonValue::as_bool), Some(true));

        let spawn = parse(
            &args(&[
                "dispatch",
                "spawn",
                "--job-id",
                "b1",
                "--kind",
                "build",
                "--cwd",
                "/tmp",
                "--session",
                "work",
                "--placement",
                "split-h",
                "--cmd",
                "cargo test -q",
                "--iwq-lease",
                "idea-1:bilterm:3",
                "--focus",
            ]),
            &env,
        )
        .unwrap();
        assert_eq!(spawn.method, "pane.spawn");
        assert_eq!(spawn.params.get("job_id").and_then(JsonValue::as_str), Some("b1"));
        assert_eq!(spawn.params.get("kind").and_then(JsonValue::as_str), Some("build"));
        assert_eq!(spawn.params.get("placement").and_then(JsonValue::as_str), Some("split_h"));
        assert_eq!(spawn.params.get("command").and_then(JsonValue::as_str), Some("cargo test -q"));
        assert_eq!(spawn.params.get("cwd").and_then(JsonValue::as_str), Some("/tmp"));
        assert_eq!(spawn.params.get("session").and_then(JsonValue::as_str), Some("work"));
        assert_eq!(spawn.params.get("iwq_lease").and_then(JsonValue::as_str), Some("idea-1:bilterm:3"));
        assert_eq!(spawn.params.get("focus").and_then(JsonValue::as_bool), Some(true));

        let pane_spawn = parse(
            &args(&[
                "pane",
                "spawn",
                "--job-id",
                "a1",
                "--kind",
                "agent",
                "--agent",
                "claude",
                "--prompt",
                "fix tests",
            ]),
            &env,
        )
        .unwrap();
        assert_eq!(pane_spawn.method, "pane.spawn");
        assert_eq!(pane_spawn.params.get("agent").and_then(JsonValue::as_str), Some("claude"));
        assert_eq!(pane_spawn.params.get("prompt").and_then(JsonValue::as_str), Some("fix tests"));

        let tmp = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(tmp.path(), r#"{"version":1,"jobs":[{"job_id":"b1","kind":"build"}]}"#).unwrap();
        let run = parse(&args(&["dispatch", "run", tmp.path().to_str().unwrap()]), &env).unwrap();
        assert_eq!(run.method, "dispatch.batch");
        assert!(run.params.get("spec").and_then(JsonValue::as_str).is_some());

        assert!(parse(&args(&["dispatch", "spawn"]), &env).is_err());
        assert!(parse(&args(&["dispatch", "spawn", "--job-id", "b1", "--kind", "nope"]), &env).is_err());
        assert!(parse(&args(&["dispatch", "spawn", "--job-id", "b1", "--placement", "nope"]), &env).is_err());
        assert!(parse(&args(&["dispatch", "status"]), &env).is_err());
        assert!(parse(&args(&["dispatch", "cancel"]), &env).is_err());
        assert!(parse(&args(&["dispatch", "run"]), &env).is_err());
    }

    #[test]
    fn iwq_lease_env_fallback_formats_and_requires_idea_and_epoch() {
        use super::iwq_lease_from_env;
        assert_eq!(
            iwq_lease_from_env(Some(" idea-42 "), Some(" 7 "), None).as_deref(),
            Some("idea-42:bilterm:7")
        );
        assert_eq!(
            iwq_lease_from_env(Some("idea-42"), Some("7"), Some(" agy-1 ")).as_deref(),
            Some("idea-42:agy-1:7")
        );
        assert_eq!(iwq_lease_from_env(Some("idea-42"), Some("7"), Some("   ")).as_deref(), Some("idea-42:bilterm:7"));
        assert_eq!(iwq_lease_from_env(None, Some("7"), None), None);
        assert_eq!(iwq_lease_from_env(Some("  "), Some("7"), None), None);
        assert_eq!(iwq_lease_from_env(Some("idea-42"), Some(""), None), None);
    }
}
