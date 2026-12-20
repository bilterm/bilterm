//! Selectable Session List popup modal state and switching logic (`:session list`, `:session switch`).

use crate::api::JsonValue;
use crate::error::Result;
use crate::wm::layout_profile::sanitize_profile_name;
use crate::wm::{Modal, SavedWorkspaceSession, WindowManager};

/// One row displayed in the `:session list` popup modal and emitted in `command_data` JSON.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionListEntry {
    pub name: String,
    pub active: bool,
    pub live: bool,
    pub saved: bool,
    pub pending_restore: bool,
    pub pane_count: Option<usize>,
}

impl SessionListEntry {
    /// Human-readable status badges for the popup row.
    pub fn status_badges(&self) -> Vec<&'static str> {
        let mut badges = Vec::with_capacity(3);
        if self.active {
            badges.push("active");
        } else if self.live {
            badges.push("live");
        }
        if self.pending_restore {
            badges.push("pending");
        }
        if self.saved {
            badges.push("saved");
        }
        badges
    }

    pub fn to_json(&self) -> JsonValue {
        JsonValue::obj([
            ("name", JsonValue::String(self.name.clone())),
            ("active", JsonValue::Bool(self.active)),
            ("live", JsonValue::Bool(self.live)),
            ("saved", JsonValue::Bool(self.saved)),
            ("pending_restore", JsonValue::Bool(self.pending_restore)),
            (
                "pane_count",
                self.pane_count
                    .map(|n| JsonValue::Number(n as i64))
                    .unwrap_or(JsonValue::Null),
            ),
        ])
    }
}

impl WindowManager {
    /// Collects all known sessions (active, parked live, pending-restore, saved on disk / in-memory,
    /// and tree-registered) in the authoritative `ordered_sessions_with_active` order.
    pub fn session_list_entries(&self) -> Vec<SessionListEntry> {
        let active_key = sanitize_profile_name(&self.config.history_session);
        let session_dir = self.resolve_session_dir().ok();
        self.ordered_sessions_with_active()
            .into_iter()
            .map(|name| {
                let clean = sanitize_profile_name(&name);
                let active = clean == active_key;
                let bg = self
                    .window_manage
                    .background_sessions
                    .get(&name)
                    .or_else(|| self.window_manage.background_sessions.get(&clean));
                let live = active || bg.is_some();
                let pending_snap = self
                    .window_manage
                    .pending_restore
                    .get(&name)
                    .or_else(|| self.window_manage.pending_restore.get(&clean));
                let pending_restore =
                    self.restore_is_pending(&name) || self.restore_is_pending(&clean);
                let mem_snap = self
                    .layout_profiles_mem
                    .get(&clean)
                    .or_else(|| self.layout_profiles_mem.get(&name));
                let disk_path = session_dir
                    .as_ref()
                    .map(|d| d.join(format!("{clean}.toml")))
                    .filter(|p| p.is_file());
                let saved = mem_snap.is_some() || disk_path.is_some();
                let pane_count = if active {
                    Some(self.panes.len())
                } else if let Some(b) = bg {
                    Some(b.panes.len())
                } else if let Some(snap) = pending_snap {
                    Some(snap.panes.len())
                } else if let Some(snap) = mem_snap {
                    Some(snap.panes.len())
                } else if let Some(path) = disk_path {
                    std::fs::read_to_string(path)
                        .ok()
                        .and_then(|raw| toml::from_str::<SavedWorkspaceSession>(&raw).ok())
                        .map(|s| s.panes.len())
                        .or_else(|| {
                            self.daemon_state
                                .session_panes
                                .get(&clean)
                                .or_else(|| self.daemon_state.session_panes.get(&name))
                                .copied()
                        })
                } else {
                    self.daemon_state
                        .session_panes
                        .get(&clean)
                        .or_else(|| self.daemon_state.session_panes.get(&name))
                        .copied()
                };
                SessionListEntry {
                    name,
                    active,
                    live,
                    saved,
                    pending_restore,
                    pane_count,
                }
            })
            .collect()
    }

    /// Returns sessions matching `query` (case-insensitive substring match) in authoritative order.
    pub fn filtered_session_list(&self, query: &str) -> Vec<SessionListEntry> {
        let q = query.trim().to_ascii_lowercase();
        let entries = self.session_list_entries();
        if q.is_empty() {
            return entries;
        }
        entries
            .into_iter()
            .filter(|e| e.name.to_ascii_lowercase().contains(&q))
            .collect()
    }

    /// Opens the selectable Session List popup modal, pre-selecting the active session, and
    /// populates `command_data` JSON for RPC/automation callers.
    pub fn open_session_list(&mut self) {
        let entries = self.session_list_entries();
        let active_name = sanitize_profile_name(&self.config.history_session);
        let selected = entries.iter().position(|e| e.active).unwrap_or(0);
        let json = JsonValue::obj([
            ("active", JsonValue::String(active_name.clone())),
            (
                "sessions",
                JsonValue::Array(entries.iter().map(SessionListEntry::to_json).collect()),
            ),
        ]);
        self.modal = Modal::SessionList {
            query: String::new(),
            selected,
        };
        self.set_command_data(json.to_json_string());
        self.active_pane_mut().set_status_message(Some(format!(
            "Sessions: {} (active: {active_name})",
            entries.len()
        )));
    }

    /// Whether the Session List modal is currently open.
    pub fn is_session_list_visible(&self) -> bool {
        matches!(self.modal, Modal::SessionList { .. })
    }

    /// `(query, selected)` while the Session List modal is open.
    pub fn session_list_state(&self) -> Option<(&str, usize)> {
        match &self.modal {
            Modal::SessionList { query, selected } => Some((query.as_str(), *selected)),
            _ => None,
        }
    }

    /// Mutable access to `(query, selected)` while the Session List modal is open.
    pub(crate) fn session_list_mut_state(&mut self) -> Option<(&mut String, &mut usize)> {
        match &mut self.modal {
            Modal::SessionList { query, selected } => Some((query, selected)),
            _ => None,
        }
    }

    /// Closes the Session List modal, switches focus to `name` preserving live parked PTYs,
    /// and reports the outcome on the status line.
    pub fn session_list_select_and_switch(&mut self, name: &str) -> Result<(String, usize, bool)> {
        self.close_modal();
        let res = self.switch_or_create_session(name);
        let msg = match &res {
            Ok((sess, count, created)) => {
                if *created {
                    format!("Created and switched to new session '{sess}' ({count} pane)")
                } else {
                    format!("Switched to session '{sess}' ({count} pane(s))")
                }
            }
            Err(e) => format!("Session switch error: {e}"),
        };
        self.active_pane_mut().set_status_message(Some(msg));
        res
    }
}
