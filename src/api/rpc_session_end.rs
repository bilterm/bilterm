//! `session.end` and `session.delete` RPC methods and their MCP tools. Both lower to
//! [`Action::SessionEnd`] and take effect at once: a program cannot repeat a key press sensibly.

use super::json::JsonValue;
use super::rpc::{AutomationControlPlane, SnapshotPolicy};
use crate::action::Action;
use crate::input::AppAction;
use crate::wm::layout_profile::sanitize_profile_name;

impl AutomationControlPlane {
    /// `session.end {name}` keeps the saved layout; `session.delete {name}` removes it.
    pub(super) fn rpc_session_end(&mut self, method: &str, params: &JsonValue) -> Result<JsonValue, String> {
        let delete = method == "session.delete";
        // A bad name must never fall back to the active session or be read as another session.
        let name = match params.get("name") {
            None | Some(JsonValue::Null) => None,
            Some(v) => Some(
                v.as_str()
                    .filter(|n| self.wm.is_listed_session_name(n))
                    .ok_or_else(|| "invalid 'name' parameter: expected a session name".to_string())?
                    .to_string(),
            ),
        };
        // Both need a name. `bilterm ctl` sends `{}` when its JSON argument does not parse, and a
        // request without a name must not end the session the person is working in.
        let Some(name) = name else {
            return Err("missing 'name' parameter".to_string());
        };
        let ended = sanitize_profile_name(&name);
        // Confined, as `wm.command` runs `:session kill|delete`: same API-origin checks.
        let outcome = self.apply_with_policy(Action::SessionEnd { name: Some(name), delete }, SnapshotPolicy::Confined)?;
        let status = if outcome == AppAction::Quit { "quit" } else { "ok" };
        Ok(JsonValue::obj([
            ("status", JsonValue::String(status.to_string())),
            ("name", JsonValue::String(ended)),
            ("deleted", JsonValue::Bool(delete)),
        ]))
    }

    pub(super) fn session_end_mcp_tools() -> [JsonValue; 2] {
        [
            Self::mcp_tool_schema(
                "bilterm_session_end",
                "End a Bilterm session: its windows close and its programs stop; the saved layout stays. Ending the last session quits bilterm.",
                &[("name", "string", "Session to end (required; the active session is not ended by default)")],
            ),
            Self::mcp_tool_schema(
                "bilterm_session_delete",
                "Delete a Bilterm session: ends it and removes its saved layout. This cannot be undone. Deleting the last session quits bilterm.",
                &[("name", "string", "Session to delete (required)")],
            ),
        ]
    }
}
