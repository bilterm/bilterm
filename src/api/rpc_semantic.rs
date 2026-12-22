//! JSON-RPC handler for semantic addressing (`sem.resolve`, `UNI-R01`).
//!
//! Builds the same [`SemOp`] the `:sem ...` / `:go` colon forms, `bilterm sem` and the MCP tool
//! `bilterm_sem_resolve` use and runs it through `WindowManager::apply`. Params: `phrase`
//! (required; a leading `@` is optional) and `mode` (`resolve` default, `explain`, `go`).
//! `sem.alias` (`bilterm sem alias`, MCP `bilterm_sem_alias`) sets or clears a pane alias.

use super::json::JsonValue;
use super::rpc::{AutomationControlPlane, SnapshotPolicy};
use crate::action::Action;
use crate::wm::semantic::op::clean_phrase;
use crate::wm::semantic::{SemFilter, SemOp, SemOptions};

fn opt_bool(params: &JsonValue, key: &str) -> Result<Option<bool>, String> {
    match params.get(key) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(JsonValue::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(format!("invalid '{key}' parameter")),
    }
}

fn opt_str(params: &JsonValue, key: &str) -> Result<Option<String>, String> {
    match params.get(key) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(JsonValue::String(s)) => {
            let t = s.trim();
            Ok((!t.is_empty()).then(|| t.to_string()))
        }
        Some(_) => Err(format!("invalid '{key}' parameter")),
    }
}

/// Op for `sem.resolve` params.
pub fn op_from_params(params: &JsonValue) -> Result<SemOp, String> {
    let mode = params
        .get("mode")
        .and_then(JsonValue::as_str)
        .unwrap_or("resolve");
    let include_parked = opt_bool(params, "include_parked")?;
    let include_daemons = opt_bool(params, "include_daemons")?;
    let include_all_history = opt_bool(params, "include_all_history")?;
    let filter = SemFilter {
        tool: opt_str(params, "tool")?,
        state: opt_str(params, "state")?,
        session: opt_str(params, "session")?,
        cwd: opt_str(params, "cwd")?,
        cmd: opt_str(params, "cmd")?,
        hist: opt_str(params, "hist")?,
        daemon: opt_str(params, "daemon")?,
    };
    let has_ext = include_parked.is_some()
        || include_daemons.is_some()
        || include_all_history.is_some()
        || !filter.is_empty();
    if !has_ext {
        let phrase = params
            .get("phrase")
            .and_then(JsonValue::as_str)
            .ok_or("missing 'phrase' parameter (for example \"@build\")")?;
        return SemOp::new(mode, phrase);
    }
    if !matches!(mode, "resolve" | "explain" | "go") {
        return Err(format!("unknown mode '{mode}' (resolve, explain or go)"));
    }
    let phrase = match params.get("phrase") {
        None | Some(JsonValue::Null) if !filter.is_empty() => String::new(),
        Some(JsonValue::String(s)) if s.trim().is_empty() && !filter.is_empty() => String::new(),
        Some(JsonValue::String(s)) => clean_phrase(s)?,
        _ => return Err("missing 'phrase' parameter (for example \"@build\")".to_string()),
    };
    Ok(SemOp::ResolveExt {
        mode: mode.to_string(),
        phrase,
        opts: Box::new(SemOptions {
            include_parked: include_parked.unwrap_or(true),
            include_daemons: include_daemons.unwrap_or(true),
            include_all_history: include_all_history.unwrap_or(true),
            filter,
        }),
    })
}

/// Op for `sem.alias` params: `name` (or `clear: true`); the pane is resolved by the caller.
pub fn alias_op_from_params(params: &JsonValue, pane: Option<usize>) -> Result<SemOp, String> {
    if params.get("clear").and_then(JsonValue::as_bool).unwrap_or(false) {
        return SemOp::alias("clear", pane);
    }
    let name = params
        .get("name")
        .and_then(JsonValue::as_str)
        .ok_or("missing 'name' parameter (an alias, or clear)")?;
    SemOp::alias(name, pane)
}

impl AutomationControlPlane {
    /// `sem.alias`: the target is `pane_key` / `selector` / `pane_id` (also `@phrase`, unique
    /// match only), else the calling pane (`from_pane`), else the active pane.
    pub(super) fn dispatch_sem_alias(&mut self, params: &JsonValue) -> Result<JsonValue, String> {
        let explicit = ["pane_key", "selector", "pane_id"].iter().any(|k| params.get(k).is_some());
        let pane = if explicit {
            self.target_pane(params)?
        } else {
            match params.get("from_pane").and_then(JsonValue::as_usize) {
                Some(p) if self.wm.pane(p).is_some() => p,
                _ => self.wm.active_pane_id(),
            }
        };
        let op = alias_op_from_params(params, Some(pane))?;
        self.apply_with_policy(Action::Semantic(op), SnapshotPolicy::Trusted)?;
        let data = self.wm.take_command_data().unwrap_or_default();
        let value = JsonValue::parse(&data).ok_or_else(|| "sem.alias produced no result".to_string())?;
        match value.get("error").and_then(JsonValue::as_str) {
            Some(e) => Err(e.to_string()),
            None => Ok(value),
        }
    }

    pub(super) fn dispatch_semantic(&mut self, params: &JsonValue) -> Result<JsonValue, String> {
        let op = op_from_params(params)?;
        self.apply_with_policy(Action::Semantic(op), SnapshotPolicy::Trusted)?;
        let data = self.wm.take_command_data().unwrap_or_default();
        let value = JsonValue::parse(&data).ok_or_else(|| "sem produced no result".to_string())?;
        match value.get("error").and_then(JsonValue::as_str) {
            Some(e) => Err(e.to_string()),
            None => Ok(value),
        }
    }

    /// MCP tool schemas for `bilterm_sem_resolve` and `bilterm_sem_alias`.
    pub(super) fn sem_mcp_tools() -> Vec<JsonValue> {
        vec![
            Self::mcp_tool_schema(
                "bilterm_sem_resolve",
                "Semantic addressing: resolve an @phrase (for example @build, @claude bilterm; typos, synonyms and spoken forms tolerated) to ranked panes with the reasons each matched. Deterministic; reads titles, session, cwd, program names and agent kind, never screen text. mode=go focuses the top hit (an ambiguous result still focuses it and says so).",
                &[
                    ("phrase", "string", "The phrase, with or without a leading @ (max 256 bytes)"),
                    ("mode", "string", "resolve (default) | explain (adds tokens and facts) | go (focus the top hit)"),
                    ("include_parked", "boolean", "Include live parked background sessions (default true)"),
                    ("include_daemons", "boolean", "Include remote daemon blocker snapshots (default true)"),
                    ("include_all_history", "boolean", "Search all sessions' history.log when filtering by hist (default true)"),
                    ("tool", "string", "Filter by Director tool id or agent name"),
                    ("state", "string", "Filter by agent/blocker state"),
                    ("session", "string", "Filter by session name"),
                    ("cwd", "string", "Filter by working directory"),
                    ("cmd", "string", "Filter by command"),
                    ("hist", "string", "Filter by session history.log substring"),
                    ("daemon", "string", "Filter by remote daemon name"),
                ],
            ),
            Self::mcp_tool_schema(
                "bilterm_sem_alias",
                "Set or clear a pane's semantic alias (the strongest @phrase signal; letters, digits, - and _ only, max 64). Without a selector it applies to the calling pane (else the active one). The alias is saved with the layout. The selector accepts @phrase, which must match exactly one pane.",
                &[
                    ("name", "string", "The alias, or clear to remove it"),
                    ("clear", "boolean", "true removes the alias (same as name=clear)"),
                    ("selector", "string", "Target pane: p3, 3, @agent-name or an @phrase (refused when ambiguous); default the calling pane"),
                ],
            ),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn op_from_params_builds_resolve_ext_when_haystack_fields_present() {
        let p = JsonValue::parse(
            r#"{"phrase":"@auth","mode":"resolve","tool":"agy","include_daemons":false}"#,
        )
        .unwrap();
        let op = op_from_params(&p).unwrap();
        match op {
            SemOp::ResolveExt { mode, phrase, opts } => {
                assert_eq!((mode.as_str(), phrase.as_str()), ("resolve", "auth"));
                assert_eq!(opts.filter.tool.as_deref(), Some("agy"));
                assert!(opts.include_parked && !opts.include_daemons && opts.include_all_history);
            }
            other => panic!("expected ResolveExt, got {other:?}"),
        }

        let plain = JsonValue::parse(r#"{"phrase":"@build"}"#).unwrap();
        assert_eq!(op_from_params(&plain).unwrap(), SemOp::Resolve("build".into()));

        let filter_only = JsonValue::parse(r#"{"tool":"opencode","state":"blocked"}"#).unwrap();
        match op_from_params(&filter_only).unwrap() {
            SemOp::ResolveExt { mode, phrase, opts } => {
                assert_eq!(mode, "resolve");
                assert_eq!(phrase, "");
                assert_eq!(opts.filter.tool.as_deref(), Some("opencode"));
                assert_eq!(opts.filter.state.as_deref(), Some("blocked"));
            }
            other => panic!("expected ResolveExt, got {other:?}"),
        }

        let bad = JsonValue::parse(r#"{"phrase":"@auth","include_parked":"nope"}"#).unwrap();
        assert!(op_from_params(&bad).is_err());
    }
}
