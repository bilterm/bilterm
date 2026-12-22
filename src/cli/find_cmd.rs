//! `bilterm find [filters] [--act locate|focus|send|beep|flash|select]` (`UNI-R01`).
//!
//! Lowers to `find.<act>` with the same params as RPC/MCP; `--act` defaults to `locate`.

use super::{CliEnv, Parsed, RpcCall, base_params, str_val};
use crate::api::JsonValue;

const FILTERS: &[&str] = &["pid", "pgid", "sid", "pane", "limit", "pty", "cwd", "cmd", "name", "user", "env", "title", "text", "session", "tool", "state", "hist", "daemon"];
const INCLUDE_FLAGS: &[(&str, &str, &str)] = &[
    ("include-parked", "no-parked", "include_parked"),
    ("include-daemons", "no-daemons", "include_daemons"),
    ("include-all-history", "no-all-history", "include_all_history"),
];
const ACTS: &[&str] = &["locate", "focus", "send", "beep", "flash", "select"];

fn parse_bool_str(flag: &str, raw: &str) -> Result<bool, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" => Ok(true),
        "false" | "0" | "no" => Ok(false),
        _ => Err(format!("--{flag} needs a boolean (true/false), got '{raw}'")),
    }
}

pub(super) fn parse_find(p: &Parsed, env: &CliEnv) -> Result<RpcCall, String> {
    if let Some(stray) = p.pos.first() {
        return Err(format!("find takes --options only, got '{stray}' (bilterm find --pid N --act focus)"));
    }
    let mut act = p.flag("act").unwrap_or("locate").to_string();
    if p.flag("send").is_some() && p.flag("act").is_none() {
        act = "send".to_string();
    }
    if !ACTS.contains(&act.as_str()) {
        return Err(format!("unknown --act '{act}' (accepted: {})", ACTS.join(", ")));
    }
    let mut e: Vec<(&str, JsonValue)> = Vec::new();
    for key in FILTERS {
        if let Some(v) = p.flag(key) {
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
    if act == "send" {
        let text = p.flag("send").ok_or("find --act send needs --send TEXT")?;
        e.push(("send", str_val(text)));
        if p.has("enter") {
            e.push(("enter", JsonValue::Bool(true)));
        }
    }
    if act == "select" && p.has("clear") {
        e.push(("clear", JsonValue::Bool(true)));
    }
    Ok(RpcCall { method: format!("find.{act}"), params: base_params(env, e), poll: None })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn forwards_haystack_filters_and_include_toggles() {
        let mut flags = BTreeMap::new();
        flags.insert("tool".to_string(), Some("grok-build".to_string()));
        flags.insert("state".to_string(), Some("blocked".to_string()));
        flags.insert("hist".to_string(), Some("auth api".to_string()));
        flags.insert("daemon".to_string(), Some("edge".to_string()));
        flags.insert("no-parked".to_string(), None);
        flags.insert("no-daemons".to_string(), None);
        flags.insert("include-all-history".to_string(), Some("false".to_string()));
        let parsed = Parsed { pos: vec![], flags };
        let call = parse_find(&parsed, &CliEnv::default()).unwrap();
        assert_eq!(call.method, "find.locate");
        assert_eq!(call.params.get("tool").and_then(JsonValue::as_str), Some("grok-build"));
        assert_eq!(call.params.get("state").and_then(JsonValue::as_str), Some("blocked"));
        assert_eq!(call.params.get("hist").and_then(JsonValue::as_str), Some("auth api"));
        assert_eq!(call.params.get("daemon").and_then(JsonValue::as_str), Some("edge"));
        assert_eq!(call.params.get("include_parked").and_then(JsonValue::as_bool), Some(false));
        assert_eq!(call.params.get("include_daemons").and_then(JsonValue::as_bool), Some(false));
        assert_eq!(call.params.get("include_all_history").and_then(JsonValue::as_bool), Some(false));
    }
}
