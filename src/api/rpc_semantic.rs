//! JSON-RPC handler for semantic addressing (`sem.resolve`, `UNI-R01`).
//!
//! Builds the same [`SemOp`] the `:sem ...` / `:go` colon forms, `bilterm sem` and the MCP tool
//! `bilterm_sem_resolve` use and runs it through `WindowManager::apply`. Params: `phrase`
//! (required; a leading `@` is optional) and `mode` (`resolve` default, `explain`, `go`).
//! `sem.alias` (`bilterm sem alias`, MCP `bilterm_sem_alias`) sets or clears a pane alias.

use super::json::JsonValue;
use super::rpc::{AutomationControlPlane, SnapshotPolicy};
use crate::action::Action;
use crate::wm::semantic::SemOp;

/// Op for `sem.resolve` params.
pub fn op_from_params(params: &JsonValue) -> Result<SemOp, String> {
    let phrase = params
        .get("phrase")
        .and_then(JsonValue::as_str)
        .ok_or("missing 'phrase' parameter (for example \"@build\")")?;
    let mode = params
        .get("mode")
        .and_then(JsonValue::as_str)
        .unwrap_or("resolve");
    SemOp::new(mode, phrase)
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
