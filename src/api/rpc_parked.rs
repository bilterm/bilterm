//! Windows of sessions that are not active, for `pane.list`, `workspace.status` and `pane.read`:
//! their programs keep running, so they must never look lost (#350).

use super::json::JsonValue;
use super::rpc::AutomationControlPlane;
use super::selector::{Selector, parse_selector};
use crate::pane::{CompositePane, PaneId};
use crate::wm::layout_profile::sanitize_profile_name;

impl AutomationControlPlane {
    /// One row per window of every parked session. Kept apart from `panes`: ids repeat between
    /// sessions, so a row is only addressed by `(session, id)`.
    pub(super) fn parked_panes_json(&self) -> JsonValue {
        let mut rows = Vec::new();
        for (session, bg) in &self.wm.window_manage().background_sessions {
            for (&id, pane) in &bg.panes {
                let (r, c) = pane.vt().size();
                rows.push(JsonValue::obj([
                    ("session", JsonValue::String(session.clone())),
                    ("id", JsonValue::Number(id as i64)),
                    ("title", JsonValue::String(pane.title().to_string())),
                    ("kind", JsonValue::String(pane.window_kind().as_str().to_string())),
                    ("exited", JsonValue::Bool(pane.has_exited())),
                    ("rows", JsonValue::Number(i64::from(r))),
                    ("cols", JsonValue::Number(i64::from(c))),
                ]));
            }
        }
        JsonValue::Array(rows)
    }

    /// The window a read-only request names: `session` picks a parked session, otherwise the
    /// active session is searched as for every other request.
    pub(super) fn readable_pane(&mut self, params: &JsonValue) -> Result<(PaneId, &CompositePane), String> {
        let session = params.get("session").and_then(JsonValue::as_str).map(str::trim).filter(|s| !s.is_empty());
        let Some(name) = session.filter(|s| *s != self.wm.config().history_session) else {
            let id = self.target_pane(params)?;
            let missing = self.pane_not_found(id);
            return self.wm.pane(id).map(|p| (id, p)).ok_or(missing);
        };
        if params.get("pane_key").is_some() {
            return Err("give either pane_key or session, not both".to_string());
        }
        let wanted = match (params.get("selector").and_then(JsonValue::as_str), params.get("pane_id")) {
            (Some(sel), _) => match parse_selector(sel)? {
                Selector::Pane { workspace: 1, pane } => Some(pane),
                _ => return Err(format!("with a session, name the pane by id (p<M>), not '{sel}'")),
            },
            (None, Some(id)) => Some(id.as_usize().ok_or("with a session, pane_id must be a number")?),
            (None, None) => None,
        };
        let parked = &self.wm.window_manage().background_sessions;
        let bg = parked
            .get(name)
            .or_else(|| parked.get(&sanitize_profile_name(name)))
            .ok_or_else(|| format!("session '{name}' is not running here (see `workspace.status` sessions)"))?;
        let id = wanted
            .or_else(|| bg.z_stack.top())
            .or_else(|| bg.panes.keys().next().copied())
            .ok_or_else(|| format!("session '{name}' has no panes"))?;
        bg.panes.get(&id).map(|p| (id, p)).ok_or_else(|| format!("pane p{id} not found in session '{name}'"))
    }

    /// Error for a pane id the active session does not have, naming the parked sessions that do.
    pub(super) fn pane_not_found(&self, id: PaneId) -> String {
        let holders: Vec<String> = self
            .wm
            .window_manage()
            .background_sessions
            .iter()
            .filter(|(_, bg)| bg.panes.contains_key(&id))
            .map(|(name, _)| format!("session '{name}'"))
            .collect();
        if holders.is_empty() {
            return format!("pane #{id} not found");
        }
        format!(
            "pane #{id} not found in the active session; {} has a pane #{id} (read it with `pane read p{id} --session NAME`, or switch to that session)",
            holders.join(", ")
        )
    }
}
