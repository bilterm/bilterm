//! JSON-RPC handler for semantic addressing (`sem.resolve`, `UNI-R01`).
//!
//! Builds the same [`SemOp`] the `:sem ...` / `:go` colon forms, `bilterm sem` and the MCP tool
//! `bilterm_sem_resolve` use and runs it through `WindowManager::apply`. Params: `phrase`
//! (required; a leading `@` is optional) and `mode` (`resolve` default, `explain`, `go`).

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

impl AutomationControlPlane {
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
}
