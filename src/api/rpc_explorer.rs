//! `explorer.graph` and `explorer.focus` (3X1): the read and the one action behind the 3D
//! session/window explorer. The data and the focus logic live in `wm::explorer_graph`, shared
//! with the `:explorer` colon command.
//!
//! `session.map` lists the windows of the active session only, and focusing a window of a parked
//! session takes two calls (`workspace.select`, then `pane.focus`) whose second half reports
//! success for a pane that does not exist. These two methods close both holes.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use super::json::JsonValue;
use super::rpc::AutomationControlPlane;
use crate::pane::PaneId;

impl AutomationControlPlane {
    /// `explorer.graph` (read-only). `since` = a previous `epoch`: an unchanged graph answers
    /// `{epoch, unchanged: true}` without the session list.
    pub(super) fn rpc_explorer_graph(&mut self, params: &JsonValue) -> Result<JsonValue, String> {
        let sessions: Vec<JsonValue> = self
            .wm
            .explorer_sessions()
            .into_iter()
            .map(|s| {
                let windows = s
                    .windows
                    .into_iter()
                    .map(|w| {
                        JsonValue::obj([
                            ("id", JsonValue::Number(w.id as i64)),
                            ("title", JsonValue::String(w.title)),
                            ("focused", JsonValue::Bool(w.focused)),
                        ])
                    })
                    .collect();
                JsonValue::obj([
                    ("name", JsonValue::String(s.name)),
                    ("parent", s.parent.map(JsonValue::String).unwrap_or(JsonValue::Null)),
                    ("active", JsonValue::Bool(s.active)),
                    ("live", JsonValue::Bool(s.live)),
                    ("windows", JsonValue::Array(windows)),
                ])
            })
            .collect();
        let body = JsonValue::Array(sessions);
        let mut h = DefaultHasher::new();
        body.to_json_string().hash(&mut h);
        let epoch = format!("{:016x}", h.finish());
        if params.get("since").and_then(JsonValue::as_str) == Some(epoch.as_str()) {
            return Ok(JsonValue::obj([("epoch", JsonValue::String(epoch)), ("unchanged", JsonValue::Bool(true))]));
        }
        Ok(JsonValue::obj([
            ("epoch", JsonValue::String(epoch)),
            ("active_session", JsonValue::String(self.wm.config().history_session.clone())),
            ("active_window", JsonValue::Number(self.wm.active_pane_id() as i64)),
            ("sessions", body),
        ]))
    }

    /// `explorer.open {external?}`: opens the explorer page (a browser window, or the system
    /// browser with `external`). Starts the loopback server on first use.
    pub(super) fn rpc_explorer_open(&mut self, params: &JsonValue) -> Result<JsonValue, String> {
        let external = match params.get("external") {
            None | Some(JsonValue::Null) => false,
            Some(JsonValue::Bool(b)) => *b,
            Some(_) => return Err("'external' must be a boolean".to_string()),
        };
        // The system browser is a host process: gated as `web.open_external` is.
        if external && let Some(err) = self.wm.config_write_denied(&crate::action::Action::WebOpenExternal { url: None }) {
            return Err(err);
        }
        let message = self.wm.explorer_open(external)?;
        Ok(JsonValue::obj([
            ("status", JsonValue::String("opened".to_string())),
            ("external", JsonValue::Bool(external)),
            ("port", self.wm.explorer_state().port().map_or(JsonValue::Null, |p| JsonValue::Number(i64::from(p)))),
            ("message", JsonValue::String(message)),
        ]))
    }

    /// `explorer.focus {session, window?}`: the same call `:explorer focus` makes.
    pub(super) fn rpc_explorer_focus(&mut self, params: &JsonValue) -> Result<JsonValue, String> {
        let session = params
            .get("session")
            .and_then(JsonValue::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "missing 'session' parameter".to_string())?
            .to_string();
        let window: Option<PaneId> = match params.get("window") {
            None | Some(JsonValue::Null) => None,
            Some(v) => Some(v.as_usize().ok_or_else(|| "'window' must be a window id (number)".to_string())?),
        };
        self.wm.explorer_focus(&session, window)?;
        Ok(JsonValue::obj([
            ("status", JsonValue::String("focused".to_string())),
            ("session", JsonValue::String(session)),
            ("window", JsonValue::Number(self.wm.active_pane_id() as i64)),
        ]))
    }
}
