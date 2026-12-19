//! CLI parsing for `bilterm tool ...` and `bilterm director ...` (Spec 1 §4.2).

use super::{CliEnv, Parsed, RpcCall, base_params, str_val};
use crate::api::JsonValue;

fn validate_target_key(raw: &str) -> Result<(), String> {
    // Split from the right so daemon origins containing colons (e.g. `daemon:node2:main:1`) validate cleanly.
    let mut parts = raw.rsplitn(3, ':');
    let pane_raw = parts.next().ok_or("target key needs origin:session:pane")?;
    let _session = parts
        .next()
        .filter(|s| !s.is_empty())
        .ok_or("target key needs origin:session:pane")?;
    let _origin = parts
        .next()
        .filter(|s| !s.is_empty())
        .ok_or("target key needs origin:session:pane")?;
    pane_raw
        .parse::<usize>()
        .map_err(|_| "pane id in target key must be numeric")?;
    Ok(())
}

fn parse_pane_flag(p: &Parsed) -> Result<Option<JsonValue>, String> {
    match p.flag("pane") {
        None => Ok(None),
        Some(s) => s
            .parse::<usize>()
            .map(|n| Some(JsonValue::Number(n as i64)))
            .map_err(|_| format!("--pane needs a numeric pane id, got '{s}'")),
    }
}

pub(super) fn parse_tool(p: &Parsed, env: &CliEnv) -> Result<RpcCall, String> {
    let (sub, rest) = p
        .pos
        .split_first()
        .map(|(s, r)| (s.as_str(), r))
        .unwrap_or(("list", &[]));
    match sub {
        "list" | "ls" => Ok(RpcCall {
            method: "tool.list".into(),
            params: base_params(env, vec![]),
            poll: None,
        }),
        "status" => Ok(RpcCall {
            method: "tool.status".into(),
            params: base_params(env, vec![]),
            poll: None,
        }),
        "register" => {
            let raw = rest.first().ok_or("tool register needs JSON descriptor")?;
            let val = JsonValue::parse(raw).ok_or("tool register JSON invalid")?;
            Ok(RpcCall {
                method: "tool.register".into(),
                params: base_params(env, vec![("tool", val)]),
                poll: None,
            })
        }
        "unregister" | "rm" => {
            let id = rest.first().ok_or("tool unregister needs ID")?;
            Ok(RpcCall {
                method: "tool.unregister".into(),
                params: base_params(env, vec![("id", str_val(id))]),
                poll: None,
            })
        }
        "bind" => {
            let tool_id = rest.first().ok_or("tool bind needs TOOL_ID")?;
            let mut e = vec![("tool_id", str_val(tool_id))];
            if let Some(pid) = parse_pane_flag(p)? {
                e.push(("pane_id", pid));
            }
            Ok(RpcCall {
                method: "tool.bind".into(),
                params: base_params(env, e),
                poll: None,
            })
        }
        "unbind" => {
            let mut e = Vec::new();
            if let Some(pid) = parse_pane_flag(p)? {
                e.push(("pane_id", pid));
            }
            Ok(RpcCall {
                method: "tool.unbind".into(),
                params: base_params(env, e),
                poll: None,
            })
        }
        other => Err(format!("unknown tool subcommand '{other}'")),
    }
}

pub(super) fn parse_director(p: &Parsed, env: &CliEnv) -> Result<RpcCall, String> {
    let (sub, rest) = p
        .pos
        .split_first()
        .map(|(s, r)| (s.as_str(), r))
        .unwrap_or(("queue", &[]));
    match sub {
        "queue" | "list" | "ls" => {
            let mut e = Vec::new();
            if !rest.is_empty() {
                e.push(("filter", str_val(&rest.join(" "))));
            }
            if p.has("all") {
                e.push(("include_snoozed", JsonValue::Bool(true)));
            }
            Ok(RpcCall {
                method: "director.queue".into(),
                params: base_params(env, e),
                poll: None,
            })
        }
        "inspect" => {
            let key = rest.first().ok_or("director inspect needs KEY")?;
            validate_target_key(key)?;
            Ok(RpcCall {
                method: "director.inspect".into(),
                params: base_params(env, vec![("key", str_val(key))]),
                poll: None,
            })
        }
        "unblock" => {
            let key = rest.first().ok_or("director unblock needs KEY")?;
            validate_target_key(key)?;
            let mut e = vec![("key", str_val(key))];
            if let Some(t) = p.flag("text") {
                e.push(("text", str_val(t)));
                if let Some(c) = rest.get(1) {
                    e.push(("choice", str_val(c)));
                }
            } else {
                let choice = rest.get(1).map(String::as_str).unwrap_or("y");
                e.push(("choice", str_val(choice)));
            }
            if p.has("allow-echo-lock") {
                e.push(("force_echo_lock", JsonValue::Bool(true)));
            }
            Ok(RpcCall {
                method: "director.unblock".into(),
                params: base_params(env, e),
                poll: None,
            })
        }
        "batch-unblock" => {
            if p.has("allow-echo-lock") {
                return Err(
                    "refused: --allow-echo-lock is not allowed on director batch-unblock"
                        .to_string(),
                );
            }
            if rest.is_empty() {
                return Err("director batch-unblock needs at least one KEY".to_string());
            }
            let mut keys = Vec::with_capacity(rest.len());
            for key in rest {
                validate_target_key(key)?;
                keys.push(str_val(key));
            }
            let choice = p.flag("choice").unwrap_or("y");
            Ok(RpcCall {
                method: "director.batch_unblock".into(),
                params: base_params(
                    env,
                    vec![("keys", JsonValue::Array(keys)), ("choice", str_val(choice))],
                ),
                poll: None,
            })
        }
        "snooze" => {
            let key = rest.first().ok_or("director snooze needs KEY")?;
            validate_target_key(key)?;
            let mut e = vec![("key", str_val(key))];
            if let Some(raw_secs) = rest.get(1) {
                let secs = raw_secs
                    .parse::<i64>()
                    .ok()
                    .filter(|&n| n >= 0)
                    .ok_or("director snooze secs must be a non-negative integer")?;
                e.push(("secs", JsonValue::Number(secs)));
            }
            Ok(RpcCall {
                method: "director.snooze".into(),
                params: base_params(env, e),
                poll: None,
            })
        }
        "advice" => {
            let key = rest.first().ok_or("director advice needs KEY HASH JSON")?;
            validate_target_key(key)?;
            let raw_hash = rest.get(1).ok_or("director advice needs KEY HASH JSON")?;
            let hash = raw_hash
                .parse::<u64>()
                .map_err(|_| "director advice prompt_hash must be a u64 integer")?;
            let raw_json = rest.get(2).ok_or("director advice needs KEY HASH JSON")?;
            let val = JsonValue::parse(raw_json).ok_or("director advice JSON invalid")?;
            let hash_val = i64::try_from(hash)
                .map(JsonValue::Number)
                .unwrap_or_else(|_| str_val(raw_hash));
            let field = if matches!(val, JsonValue::Array(_)) {
                "proposals"
            } else {
                "proposal"
            };
            Ok(RpcCall {
                method: "director.advice.set".into(),
                params: base_params(
                    env,
                    vec![("key", str_val(key)), ("prompt_hash", hash_val), (field, val)],
                ),
                poll: None,
            })
        }
        other => Err(format!("unknown director subcommand '{other}'")),
    }
}

#[cfg(test)]
mod tests {
    use crate::api::JsonValue;
    use crate::cli::{CliEnv, parse};

    #[test]
    fn cli_lowers_tool_and_director_subcommands_to_rpc() {
        let env = CliEnv::default();
        let c = parse(&["tool".into(), "list".into()], &env).unwrap();
        assert_eq!(c.method, "tool.list");
        let c = parse(&["tool".into(), "bind".into(), "grok-build".into(), "--pane".into(), "3".into()], &env).unwrap();
        assert_eq!(c.method, "tool.bind");
        let c = parse(&["director".into(), "queue".into()], &env).unwrap();
        assert_eq!(c.method, "director.queue");
        let c = parse(&["director".into(), "unblock".into(), "local:main:2".into(), "1".into()], &env).unwrap();
        assert_eq!(c.method, "director.unblock");
        let c = parse(&["director".into(), "snooze".into(), "local:main:2".into(), "120".into()], &env).unwrap();
        assert_eq!(c.method, "director.snooze");
    }

    #[test]
    fn cli_handles_daemon_keys_flags_batch_and_advice_and_rejects_bad_inputs() {
        let env = CliEnv::default();
        let c = parse(
            &["director".into(), "inspect".into(), "daemon:node2:main:3".into()],
            &env,
        )
        .unwrap();
        assert_eq!(c.method, "director.inspect");
        assert_eq!(c.params.get("key").and_then(JsonValue::as_str), Some("daemon:node2:main:3"));

        let c = parse(
            &["director".into(), "queue".into(), "session:beta".into(), "--all".into()],
            &env,
        )
        .unwrap();
        assert_eq!(c.params.get("include_snoozed").and_then(JsonValue::as_bool), Some(true));
        assert_eq!(c.params.get("filter").and_then(JsonValue::as_str), Some("session:beta"));

        let c = parse(
            &["director".into(), "batch-unblock".into(), "local:main:1".into(), "daemon:node2:main:2".into(), "--choice".into(), "n".into()],
            &env,
        )
        .unwrap();
        assert_eq!(c.method, "director.batch_unblock");
        assert_eq!(c.params.get("choice").and_then(JsonValue::as_str), Some("n"));
        assert!(parse(
            &["director".into(), "batch-unblock".into(), "local:main:1".into(), "--allow-echo-lock".into()],
            &env,
        )
        .is_err());

        let c = parse(
            &["director".into(), "unblock".into(), "local:main:2".into(), "--text".into(), "hi".into(), "--allow-echo-lock".into()],
            &env,
        )
        .unwrap();
        assert_eq!(c.params.get("force_echo_lock").and_then(JsonValue::as_bool), Some(true));
        assert!(c.params.get("choice").is_none());

        let big_hash = (i64::MAX as u64 + 10).to_string();
        let c = parse(
            &["director".into(), "advice".into(), "local:main:2".into(), big_hash.clone(), "[]".into()],
            &env,
        )
        .unwrap();
        assert_eq!(c.method, "director.advice.set");
        assert_eq!(c.params.get("prompt_hash").and_then(JsonValue::as_str), Some(big_hash.as_str()));

        assert!(parse(&["tool".into(), "bind".into(), "pi".into(), "--pane".into(), "nope".into()], &env).is_err());
        assert!(parse(&["director".into(), "inspect".into(), "bad".into()], &env).is_err());
        assert!(parse(&["director".into(), "snooze".into(), "local:main:2".into(), "abc".into()], &env).is_err());
    }
}
