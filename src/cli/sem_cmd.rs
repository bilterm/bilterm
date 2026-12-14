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
    let phrase = clean_phrase(&words.join(" ")).map_err(|e| format!("{e}\n{USAGE}"))?;
    Ok(RpcCall {
        method: "sem.resolve".to_string(),
        params: base_params(
            env,
            vec![("phrase", str_val(&phrase)), ("mode", str_val(mode))],
        ),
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
