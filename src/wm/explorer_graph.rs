//! Data and focus for the 3D session/window explorer (3X1).
//!
//! One pass over the live panes and every parked session, shared by the `explorer.graph` /
//! `explorer.focus` RPC methods and the `:explorer` colon command, so every surface reports and
//! does the same thing. Titles that look like secrets are replaced; screen text, argv, cwd and
//! env are never read. Pane ids repeat per session, so a window is addressed by
//! `(session, window)`.

use super::WindowManager;
use crate::action::Action;
use crate::pane::PaneId;

/// Shown in place of a window title that looks like a secret (same word as `agent.last_turn`).
pub const REDACTED_TITLE: &str = "[redacted]";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExplorerWindow {
    pub id: PaneId,
    pub title: String,
    pub focused: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExplorerSession {
    pub name: String,
    pub parent: Option<String>,
    pub active: bool,
    /// Its panes are running in memory. A saved-only session is not live and lists no windows.
    pub live: bool,
    pub windows: Vec<ExplorerWindow>,
}

fn safe_title(title: &str) -> String {
    if crate::pane::redact::classify(title) == Some(crate::pane::redact::Exclusion::Secret) {
        REDACTED_TITLE.to_string()
    } else {
        title.to_string()
    }
}

impl WindowManager {
    /// Every session except the active one, with whether its panes are live in the background:
    /// saved sessions by name, then live sessions that have no saved layout yet.
    pub fn other_sessions(&self) -> Vec<(String, bool)> {
        let active = &self.config().history_session;
        let live = &self.window_manage().background_sessions;
        let mut rows: Vec<(String, bool)> =
            self.list_sessions().into_iter().filter(|n| n != active).map(|n| {
                let is_live = live.contains_key(&n);
                (n, is_live)
            }).collect();
        for name in live.keys() {
            if name != active && !rows.iter().any(|(n, _)| n == name) {
                rows.push((name.clone(), true));
            }
        }
        rows
    }

    /// The active session first, then every other session, each with its windows.
    pub fn explorer_sessions(&self) -> Vec<ExplorerSession> {
        let active = self.config().history_session.clone();
        let active_id = self.active_pane_id();
        let parent = |name: &str| self.session_tree().node(name).and_then(|n| n.parent.clone());

        let live_windows = self
            .ordered_pane_ids()
            .into_iter()
            .filter_map(|id| self.pane(id).map(|p| ExplorerWindow { id, title: safe_title(p.title()), focused: id == active_id }))
            .collect();
        let mut out = vec![ExplorerSession { parent: parent(&active), name: active, active: true, live: true, windows: live_windows }];

        let background = &self.window_manage().background_sessions;
        for (name, live) in self.other_sessions() {
            let windows = background
                .get(&name)
                .map(|bg| {
                    let mut ids: Vec<PaneId> = bg.window_order.iter().copied().filter(|i| bg.panes.contains_key(i)).collect();
                    let rest: Vec<PaneId> = bg.panes.keys().copied().filter(|i| !ids.contains(i)).collect();
                    ids.extend(rest);
                    ids.into_iter()
                        .filter_map(|id| {
                            bg.panes.get(&id).map(|p| ExplorerWindow { id, title: safe_title(p.title()), focused: bg.z_stack.top() == Some(id) })
                        })
                        .collect()
                })
                .unwrap_or_default();
            out.push(ExplorerSession { parent: parent(&name), name, active: false, live, windows });
        }
        out
    }

    /// Switches to `session` (when it is not active) and focuses `window` in it. Everything is
    /// checked before anything changes, so an unknown session or window leaves the workspace as
    /// it was. Returns a one-line report.
    pub fn explorer_focus(&mut self, session: &str, window: Option<PaneId>) -> Result<String, String> {
        crate::secure_fs::validate_safe_name(session)?;
        let active = self.config().history_session.clone();
        if session == active {
            if let Some(w) = window
                && self.pane(w).is_none()
            {
                return Err(format!("window {w} not found in session '{session}'"));
            }
        } else {
            if !self.other_sessions().iter().any(|(n, _)| n == session) {
                return Err(format!("session '{session}' not found"));
            }
            if let Some(w) = window
                && !self.window_manage().background_sessions.get(session).is_some_and(|bg| bg.panes.contains_key(&w))
            {
                return Err(format!("window {w} not found in session '{session}'"));
            }
            self.apply(Action::SessionTreeCommand(format!("switch {session}"))).map_err(|e| e.to_string())?;
            if self.config().history_session != session {
                return Err(self.active_pane().status_message().unwrap_or("session switch failed").to_string());
            }
        }
        if let Some(w) = window {
            self.apply(Action::FocusPane(w)).map_err(|e| e.to_string())?;
            if self.active_pane_id() != w {
                return Err(format!("window {w} could not be focused in session '{session}'"));
            }
        }
        Ok(format!("Explorer: focused window {} in session '{session}'", self.active_pane_id()))
    }

    /// Opens the explorer page: starts the loopback server on first use, mints a one-time nonce
    /// and opens `http://127.0.0.1:PORT/explorer/?n=<nonce>` in a new browser window, or hands it
    /// to the system browser with `external`. Fails with a reason when the server cannot run in
    /// this process (the text list, `:explorer list`, still works).
    pub fn explorer_open(&mut self, external: bool) -> Result<String, String> {
        let state = self.explorer.clone();
        let port = state.ensure_listening().map_err(|e| e.to_string())?;
        let nonce = state.mint_nonce(None).map_err(|e| e.to_string())?;
        let url = format!("http://127.0.0.1:{port}/explorer/?n={nonce}");
        if external {
            crate::colon_command::execute_web::execute_web_open_external(self, Some(&url));
            let said = self.active_pane().status_message().unwrap_or("Explorer: handed to the system browser").to_string();
            return Ok(said);
        }
        let _ = self.take_command_data();
        self.apply_browser_window_op(Some(url));
        let data = self.take_command_data().and_then(|d| crate::api::JsonValue::parse(&d)).ok_or("explorer: no window result")?;
        if data.get("status").and_then(crate::api::JsonValue::as_str) != Some("ok") {
            return Err(data.get("error").and_then(crate::api::JsonValue::as_str).unwrap_or("explorer window did not open").to_string());
        }
        let pane = data.get("pane_id").and_then(crate::api::JsonValue::as_usize).ok_or("explorer: window id missing")?;
        state.bind_nonce_pane(&nonce, pane);
        Ok(format!("Explorer: opened window #{pane}"))
    }
}
