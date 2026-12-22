//! `bilterm sem resolve|explain|go <phrase> [--json]` (semantic addressing, `UNI-R01`).
//!
//! Lowers to `sem.resolve` with `phrase` and `mode`, the same params as RPC/MCP. The reply is
//! always JSON, so `--json` is accepted here only (never a shared flag) and changes nothing. A
//! phrase word that starts with `--` needs a leading `--`: `bilterm sem resolve -- @a --b`.

use crate::api::JsonValue;
use crate::wm::semantic::SemOp;
use super::{CliEnv, Parsed, RpcCall, base_params, str_val};
use crate::wm::semantic::op::clean_phrase;

const ALIAS_USAGE: &str = "usage: bilterm sem alias <NAME|clear> [--pane SELECTOR]   (example: bilterm sem alias build)";
const USAGE: &str = "usage: bilterm sem <resolve|explain|go> <phrase> [--json]   (example: bilterm sem resolve @build)";
const SEM_FILTERS: &[&str] = &["tool", "state", "session", "cwd", "cmd", "hist", "daemon"];
const INCLUDE_FLAGS: &[(&str, &str, &str)] = &[
    ("include-parked", "no-parked", "include_parked"),
    ("include-daemons", "no-daemons", "include_daemons"),
    ("include-all-history", "no-all-history", "include_all_history"),
];

fn parse_bool_str(flag: &str, raw: &str) -> Result<bool, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" => Ok(true),
        "false" | "0" | "no" => Ok(false),
        _ => Err(format!("--{flag} needs a boolean (true/false), got '{raw}'")),
    }
}

/// Drops `--json` (before any `--`) so the shared flag table never has to know it.
pub(super) fn strip_json(args: &[String]) -> Vec<String> {
    let mut literal = false;
    args.iter()
        .filter(|a| {
            if a.as_str() == "--" {
                literal = true;
            }
            literal || a.as_str() != "--json"
        })
        .cloned()
        .collect()
}

pub(super) fn parse_sem(p: &Parsed, env: &CliEnv) -> Result<RpcCall, String> {
    let (mode, words) = p.pos.split_first().ok_or_else(|| USAGE.to_string())?;
    if mode == "alias" {
        return parse_alias(p, words, env);
    }
    if !matches!(mode.as_str(), "resolve" | "explain" | "go") {
        return Err(format!("unknown sem verb '{mode}'\n{USAGE}"));
    }
    let mut e: Vec<(&str, JsonValue)> = Vec::new();
    let mut has_filter = false;
    for key in SEM_FILTERS {
        if let Some(v) = p.flag(key) {
            has_filter = true;
            e.push((key, str_val(v)));
        }
    }
    for (pos_flag, neg_flag, rpc_key) in INCLUDE_FLAGS {
        if p.has(neg_flag) {
            e.push((rpc_key, JsonValue::Bool(false)));
        } else if p.has(pos_flag) {
            let val = match p.flag(pos_flag) {
                None => true,
                Some(raw) => parse_bool_str(pos_flag, raw)?,
            };
            e.push((rpc_key, JsonValue::Bool(val)));
        }
    }
    let phrase = if words.is_empty() && has_filter {
        String::new()
    } else {
        clean_phrase(&words.join(" ")).map_err(|err| format!("{err}\n{USAGE}"))?
    };
    e.push(("phrase", str_val(&phrase)));
    e.push(("mode", str_val(mode)));
    Ok(RpcCall {
        method: "sem.resolve".to_string(),
        params: base_params(env, e),
        poll: None,
    })
}

/// `bilterm sem alias NAME|clear [--pane SELECTOR]`; `--clear` is the same as the word `clear`.
/// Without `--pane` the alias goes on the pane the command runs in.
fn parse_alias(p: &Parsed, words: &[String], env: &CliEnv) -> Result<RpcCall, String> {
    let mut e = Vec::new();
    if p.has("clear") {
        e.push(("clear", JsonValue::Bool(true)));
    } else {
        let name = words.first().ok_or_else(|| ALIAS_USAGE.to_string())?;
        if words.len() > 1 {
            return Err(format!("an alias is one word\n{ALIAS_USAGE}"));
        }
        SemOp::alias(name, None).map_err(|e| format!("{e}\n{ALIAS_USAGE}"))?;
        e.push(("name", str_val(name)));
    }
    if let Some(sel) = p.flag("pane") {
        e.push(("selector", str_val(sel)));
    }
    Ok(RpcCall { method: "sem.alias".to_string(), params: base_params(env, e), poll: None })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn forwards_haystack_filters_and_include_toggles() {
        let mut flags = BTreeMap::new();
        flags.insert("tool".to_string(), Some("agy".to_string()));
        flags.insert("state".to_string(), Some("blocked".to_string()));
        flags.insert("session".to_string(), Some("core".to_string()));
        flags.insert("cwd".to_string(), Some("/src".to_string()));
        flags.insert("cmd".to_string(), Some("cargo".to_string()));
        flags.insert("hist".to_string(), Some("auth".to_string()));
        flags.insert("daemon".to_string(), Some("edge".to_string()));
        flags.insert("no-daemons".to_string(), None);
        flags.insert("no-parked".to_string(), None);
        flags.insert("include-all-history".to_string(), Some("false".to_string()));
        let parsed = Parsed { pos: vec!["resolve".to_string(), "@auth".to_string()], flags };
        let call = parse_sem(&parsed, &CliEnv::default()).unwrap();
        assert_eq!(call.method, "sem.resolve");
        assert_eq!(call.params.get("phrase").and_then(JsonValue::as_str), Some("auth"));
        assert_eq!(call.params.get("tool").and_then(JsonValue::as_str), Some("agy"));
        assert_eq!(call.params.get("daemon").and_then(JsonValue::as_str), Some("edge"));
        assert_eq!(call.params.get("include_parked").and_then(JsonValue::as_bool), Some(false));
        assert_eq!(call.params.get("include_daemons").and_then(JsonValue::as_bool), Some(false));
        assert_eq!(call.params.get("include_all_history").and_then(JsonValue::as_bool), Some(false));

        let mut filter_only_flags = BTreeMap::new();
        filter_only_flags.insert("tool".to_string(), Some("opencode".to_string()));
        let filter_only = Parsed { pos: vec!["resolve".to_string()], flags: filter_only_flags };
        let call2 = parse_sem(&filter_only, &CliEnv::default()).unwrap();
        assert_eq!(call2.params.get("phrase").and_then(JsonValue::as_str), Some(""));
        assert_eq!(call2.params.get("tool").and_then(JsonValue::as_str), Some("opencode"));
    }
}
