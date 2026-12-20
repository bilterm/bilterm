//! Selectable Session List popup modal state, `SessionListOp` vocabulary, and switching logic.

use crate::api::JsonValue;
use crate::error::Result;
use crate::wm::layout_profile::sanitize_profile_name;
use crate::wm::{Modal, SavedWorkspaceSession, WindowManager};

/// Unified vocabulary for every Session List modal gesture across keyboard, mouse, colon, and RPC (`ARCH-R01`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionListOp {
    Open,
    Close,
    Push(char),
    Pop,
    ClearQuery,
    Move(i16),
    Select(usize),
    Activate,
}

impl SessionListOp {
    /// Canonical colon form or summary for logging and recording.
    pub fn colon_form(&self) -> String {
        match self {
            Self::Open => ":session list".to_string(),
            Self::Close => ":session list close".to_string(),
            Self::Push(c) => format!(":session list push {c}"),
            Self::Pop => ":session list pop".to_string(),
            Self::ClearQuery => ":session list clear".to_string(),
            Self::Move(n) => format!(":session list move {n}"),
            Self::Select(i) => format!(":session list select {i}"),
            Self::Activate => ":session list activate".to_string(),
        }
    }
}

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
    fn set_session_status(&mut self, msg: String) {
        if !self.panes.is_empty() {
            self.active_pane_mut().set_status_message(Some(msg));
        }
    }

    /// Collects all known sessions (active, parked live, pending-restore, saved on disk / in-memory,
    /// and tree-registered) freshly in the authoritative `ordered_sessions_with_active` order.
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

    /// Filters the cached snapshot (zero disk I/O per frame/input), falling back to a fresh read
    /// only when called while no snapshot has been cached.
    pub fn filtered_session_list(&self, query: &str) -> Vec<SessionListEntry> {
        let q = query.trim().to_ascii_lowercase();
        let match_fn = |e: &SessionListEntry| q.is_empty() || e.name.to_ascii_lowercase().contains(&q);
        if let Some(cached) = &self.window_manage.session_list_cache {
            return cached.iter().filter(|e| match_fn(e)).cloned().collect();
        }
        self.session_list_entries()
            .into_iter()
            .filter(match_fn)
            .collect()
    }

    /// Opens the selectable Session List popup modal, caches the snapshot to eliminate per-frame
    /// disk I/O, pre-selects the active session, and populates `command_data` JSON.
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
        let count = entries.len();
        self.window_manage.session_list_cache = Some(entries);
        self.modal = Modal::SessionList {
            query: String::new(),
            selected,
        };
        self.set_command_data(json.to_json_string());
        self.set_session_status(format!("Sessions: {count} (active: {active_name})"));
    }

    /// Executes a [`SessionListOp`] through `WindowManager::apply`.
    pub fn apply_session_list_op(&mut self, op: SessionListOp) {
        match op {
            SessionListOp::Open => self.open_session_list(),
            SessionListOp::Close => self.close_modal(),
            SessionListOp::Push(c) => {
                if !c.is_control()
                    && let Modal::SessionList { query, selected } = &mut self.modal
                {
                    query.push(c);
                    *selected = 0;
                }
            }
            SessionListOp::Pop => {
                if let Modal::SessionList { query, selected } = &mut self.modal {
                    query.pop();
                    *selected = 0;
                }
            }
            SessionListOp::ClearQuery => {
                if let Modal::SessionList { query, selected } = &mut self.modal {
                    query.clear();
                    *selected = 0;
                }
            }
            SessionListOp::Move(delta) => {
                let Some((query, selected)) = self.session_list_state() else {
                    return;
                };
                let count = self.filtered_session_list(query).len();
                let next = if count == 0 {
                    0
                } else {
                    (selected.min(count - 1) as i64)
                        .saturating_add(i64::from(delta))
                        .clamp(0, (count - 1) as i64) as usize
                };
                if let Modal::SessionList { selected, .. } = &mut self.modal {
                    *selected = next;
                }
            }
            SessionListOp::Select(idx) => {
                let Some((query, _)) = self.session_list_state() else {
                    return;
                };
                let max = self.filtered_session_list(query).len().saturating_sub(1);
                if let Modal::SessionList { selected, .. } = &mut self.modal {
                    *selected = idx.min(max);
                }
            }
            SessionListOp::Activate => {
                let Some((query, selected)) = self.session_list_state() else {
                    return;
                };
                let entries = self.filtered_session_list(query);
                let target = entries
                    .get(selected.min(entries.len().saturating_sub(1)))
                    .map(|e| e.name.clone());
                if let Some(name) = target {
                    let _ = self.session_list_select_and_switch(&name);
                } else {
                    self.set_session_status("No matching session".to_string());
                }
            }
        }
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
        self.set_session_status(msg);
        res
    }
}
