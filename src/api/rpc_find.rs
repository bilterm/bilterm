//! JSON-RPC handlers for session find (`find.locate|focus|send|beep|flash|select`, `UNI-R01`).
//!
//! Each method builds the same [`SessionFindOp`] the `:find ...` colon form, the CLI, the MCP tool,
//! the palette and `Ctrl+Alt+D` use and runs it through `WindowManager::apply`, returning the JSON
//! the executor stored in `command_data`. Params are the query filters (`pid`, `pgid`, `sid`,
//! `pty`, `cwd`, `cmd`, `name`, `user`, `env`, `title`, `text`, `session`, `pane`, `limit`);
//! `find.send` adds `text_to_send` (`send`) and `enter`; `find.select` accepts `clear: true`.
//! `find.send` is refused on a daemon without `--host-ptys` (like `pane.send`) and skips
//! read-only and `!ECHO` password panes.

use super::json::JsonValue;
use super::rpc::{AutomationControlPlane, SnapshotPolicy};
use crate::action::Action;
use crate::wm::registry::FindOptions;
use crate::wm::session_find::{FindAct, FindQuery, SessionFindOp};

const FILTERS: &[&str] = &[
    "pid",
    "pgid",
    "sid",
    "pane",
    "limit",
    "pty",
    "cwd",
    "cmd",
    "name",
    "user",
    "env",
    "title",
    "text",
    "session",
    "tool",
    "state",
    "hist",
    "daemon",
    "include_parked",
    "include_daemons",
    "include_all_history",
];

const REGISTRY_FILTER_KEYS: &[&str] = &["tool", "state", "session", "cwd", "cmd", "hist", "daemon"];

fn opt_bool(params: &JsonValue, key: &str) -> Result<bool, String> {
    match params.get(key) {
        None | Some(JsonValue::Null) => Ok(true),
        Some(JsonValue::Bool(b)) => Ok(*b),
        Some(_) => Err(format!("invalid '{key}' parameter")),
    }
}

/// Builds [`FindOptions`] from `include_parked`, `include_daemons`, and `include_all_history`
/// (all default to `true` when absent or `null`).
pub fn find_options_from_params(params: &JsonValue) -> Result<FindOptions, String> {
    Ok(FindOptions {
        include_parked: opt_bool(params, "include_parked")?,
        include_daemons: opt_bool(params, "include_daemons")?,
        include_all_history: opt_bool(params, "include_all_history")?,
    })
}

/// Folds structured filter params (`tool`, `state`, `session`, `cwd`, `cmd`, `hist`, `daemon`)
/// into `key:value` prefixes prepended to `query`.
pub fn fold_registry_query(params: &JsonValue) -> Result<String, String> {
    let mut parts = Vec::new();
    for key in REGISTRY_FILTER_KEYS {
        let raw = match params.get(key) {
            None | Some(JsonValue::Null) => continue,
            Some(JsonValue::String(s)) => s.trim(),
            Some(_) => return Err(format!("invalid '{key}' parameter")),
        };
        if raw.is_empty() {
            continue;
        }
        if raw.chars().any(char::is_whitespace) {
            parts.push(format!("{key}:\"{raw}\""));
        } else {
            parts.push(format!("{key}:{raw}"));
        }
    }
    let query = match params.get("query") {
        None | Some(JsonValue::Null) => "",
        Some(v) => v.as_str().ok_or_else(|| "invalid 'query' parameter".to_string())?,
    };
    if !query.is_empty() {
        parts.push(query.to_string());
    }
    Ok(parts.join(" "))
}

/// Builds a query from RPC params (numbers, booleans, or strings accepted).
pub fn query_from_params(params: &JsonValue) -> Result<FindQuery, String> {
    let mut q = FindQuery::default();
    for key in FILTERS {
        let raw = match params.get(key) {
            None | Some(JsonValue::Null) => continue,
            Some(JsonValue::String(s)) => s.clone(),
            Some(JsonValue::Number(n)) => n.to_string(),
            Some(JsonValue::Bool(b)) => b.to_string(),
            Some(_) => return Err(format!("invalid '{key}' parameter")),
        };
        q.set(key, &raw)?;
    }
    Ok(q)
}

/// Op for `method` (`find.<verb>`) and `params`.
pub fn op_from_params(method: &str, params: &JsonValue) -> Result<SessionFindOp, String> {
    let query = query_from_params(params)?;
    let act = match method {
        "find.locate" => return Ok(SessionFindOp::Locate(Box::new(query))),
        "find.focus" => FindAct::Focus,
        "find.beep" => FindAct::Beep,
        "find.flash" => FindAct::Flash,
        "find.select" => {
            if params.get("clear").and_then(JsonValue::as_bool).unwrap_or(false) {
                return Ok(SessionFindOp::ClearSelection);
            }
            FindAct::Select
        }
        "find.send" => {
            let text = params
                .get("send")
                .and_then(JsonValue::as_str)
                .filter(|t| !t.is_empty())
                .ok_or_else(|| "missing 'send' parameter (the text to type)".to_string())?;
            FindAct::Send { text: text.to_string(), enter: params.get("enter").and_then(JsonValue::as_bool).unwrap_or(false) }
        }
        other => return Err(format!("Method not found: {other}")),
    };
    Ok(SessionFindOp::Act { act, query: Box::new(query) })
}

impl AutomationControlPlane {
    pub(super) fn dispatch_session_find(&mut self, method: &str, params: &JsonValue) -> Result<JsonValue, String> {
        let op = op_from_params(method, params)?;
        // The RPC is not the local user: attribute any injected text to `api` (traffic graph, pane-mail envelope).
        let prev = self.wm.is_api_origin();
        self.wm.set_api_origin(true);
        let applied = self.apply_with_policy(Action::SessionFind(op), SnapshotPolicy::Trusted);
        self.wm.set_api_origin(prev);
        applied?;
        let data = self.wm.take_command_data().unwrap_or_default();
        let value = JsonValue::parse(&data).ok_or_else(|| "find produced no result".to_string())?;
        match value.get("error").and_then(JsonValue::as_str) {
            Some(e) => Err(e.to_string()),
            None => Ok(value),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_haystack_options_and_folds_structured_filters() {
        let p = JsonValue::parse(
            r#"{"query":"billing","tool":"grok-build","state":"blocked","hist":"auth api","include_parked":false}"#,
        )
        .unwrap();
        let opts = find_options_from_params(&p).unwrap();
        assert!(!opts.include_parked && opts.include_daemons && opts.include_all_history);
        let q = fold_registry_query(&p).unwrap();
        assert!(
            q.contains("tool:grok-build")
                && q.contains("state:blocked")
                && q.contains(r#"hist:"auth api""#)
                && q.ends_with("billing")
        );

        let sf = query_from_params(&p).unwrap();
        assert_eq!(sf.tool.as_deref(), Some("grok-build"));
        assert_eq!(sf.state.as_deref(), Some("blocked"));
        assert!(!sf.include_parked);

        let bad_bool = JsonValue::parse(r#"{"include_parked":"yes"}"#).unwrap();
        assert!(find_options_from_params(&bad_bool).is_err());

        let bad_filter = JsonValue::parse(r#"{"tool":123}"#).unwrap();
        assert!(fold_registry_query(&bad_filter).is_err());
    }
}
