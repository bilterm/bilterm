//! CLI parsing for `bilterm director policy|auto|history|rules ...` (Spec 4). Pure argv -> `RpcCall`.
//!
//! `resume`, `rules approve` and `rules reject` parse, but the host refuses them over the API by design
//! (use the console or the `:director` colon forms); `pause` is always allowed.

use super::{CliEnv, Parsed, RpcCall, base_params, str_val};
use crate::api::JsonValue;

fn call(env: &CliEnv, method: &str, entries: Vec<(&str, JsonValue)>) -> Option<Result<RpcCall, String>> {
    Some(Ok(RpcCall { method: method.into(), params: base_params(env, entries), poll: None }))
}

/// `None` when `p` is not a learning subcommand (the caller falls through to the Spec 1 verbs).
pub(super) fn parse(p: &Parsed, env: &CliEnv) -> Option<Result<RpcCall, String>> {
    let pos: Vec<&str> = p.pos.iter().map(String::as_str).collect();
    match pos.as_slice() {
        ["policy"] | ["policy", "show"] => call(env, "director.policy", vec![]),
        ["policy" | "auto", "pause"] => call(env, "director.auto.pause", vec![]),
        ["policy" | "auto", "resume"] => call(env, "director.auto.resume", vec![]),
        ["auto", "eval"] => call(env, "director.auto.eval", vec![]),
        ["history"] => {
            let limit = match p.flag("limit") {
                None => 50,
                Some(raw) => match raw.parse::<i64>() {
                    Ok(n) if n > 0 => n,
                    _ => return Some(Err(format!("invalid --limit '{raw}'"))),
                },
            };
            call(env, "director.history", vec![("auto_only", JsonValue::Bool(p.has("auto"))), ("limit", JsonValue::Number(limit))])
        }
        ["rules"] | ["rules", "list"] => call(env, "director.rules", vec![("candidates_only", JsonValue::Bool(false))]),
        ["rules", "candidates"] => call(env, "director.rules", vec![("candidates_only", JsonValue::Bool(true))]),
        ["rules", "approve", id] => {
            call(env, "director.rules.approve", vec![("rule_id", str_val(id)), ("decision", str_val("allow"))])
        }
        ["rules", "approve", id, dec] => match crate::config::director_auto::RuleDecision::parse_str(dec) {
            Ok(d) => call(env, "director.rules.approve", vec![("rule_id", str_val(id)), ("decision", str_val(d.as_str()))]),
            Err(e) => Some(Err(e)),
        },
        ["rules", "reject", id] => call(env, "director.rules.reject", vec![("rule_id", str_val(id))]),
        ["policy" | "auto" | "rules" | "history", ..] => Some(Err(
            "usage: bilterm director policy [show|pause|resume] | auto pause|resume|eval | history [--auto] [--limit N] | rules [list|candidates|approve <id> [allow|deny|ask]|reject <id>]".to_string(),
        )),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::super::split_args;
    use super::*;

    fn run(args: &[&str]) -> Option<Result<RpcCall, String>> {
        let owned: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        parse(&split_args(&owned).unwrap(), &CliEnv::default())
    }

    #[test]
    fn parses_director_policy_history_and_rules_cli() {
        assert_eq!(run(&["policy"]).unwrap().unwrap().method, "director.policy");
        assert_eq!(run(&["policy", "pause"]).unwrap().unwrap().method, "director.auto.pause");
        assert_eq!(run(&["auto", "resume"]).unwrap().unwrap().method, "director.auto.resume");
        assert_eq!(run(&["auto", "eval"]).unwrap().unwrap().method, "director.auto.eval");
        let hist = run(&["history", "--auto", "--limit", "15"]).unwrap().unwrap();
        assert_eq!(hist.method, "director.history");
        assert_eq!(hist.params.get("auto_only").and_then(JsonValue::as_bool), Some(true));
        assert_eq!(hist.params.get("limit").and_then(JsonValue::as_usize), Some(15));
        let app = run(&["rules", "approve", "rule-1", "allow"]).unwrap().unwrap();
        assert_eq!(app.method, "director.rules.approve");
        assert_eq!(app.params.get("rule_id").and_then(JsonValue::as_str), Some("rule-1"));
        assert_eq!(run(&["rules", "reject", "rule-1"]).unwrap().unwrap().method, "director.rules.reject");
        assert_eq!(run(&["rules", "candidates"]).unwrap().unwrap().method, "director.rules");
        assert!(run(&["history", "--limit", "x"]).unwrap().is_err());
        assert!(run(&["rules", "approve", "r", "maybe"]).unwrap().is_err());
        assert!(run(&["rules", "bogus"]).unwrap().is_err());
        assert!(run(&["queue"]).is_none());
        assert!(run(&["unblock", "local:s:1"]).is_none());
    }
}
