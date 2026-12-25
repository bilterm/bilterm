//! Session creation, naming/renaming, switching, deletion, and list reordering (`src/wm/session_manager.rs`).

use std::collections::BTreeMap;
use std::time::Instant;

use serde::{Deserialize, Serialize};

use super::{SavedWorkspaceSession, WindowManager, WorkspaceLayoutMode};
use crate::error::Result;
use crate::pane::CompositePane;
use crate::pty::PtyConfig;
use crate::wm::layout_profile::sanitize_profile_name;
use crate::wm::session_tree::SessionNodeKind;
use crate::wm::split_tree::SplitTree;
use crate::wm::z_stack::ZStack;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct PersistedSessionOrder {
    pub order: Vec<String>,
}

impl WindowManager {
    pub(crate) fn should_persist_sessions_to_disk(&self) -> bool {
        !self.headless_mode || self.config.session_dir.is_some()
    }

    /// Loads the user-defined session order from `<session_dir>/session_order.toml` merged with `config.session_order`.
    pub fn load_session_order(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        if let Ok(dir) = self.resolve_session_dir() {
            let p = dir.join("session_order.toml");
            if let Ok(raw) = std::fs::read_to_string(p)
                && let Ok(parsed) = toml::from_str::<PersistedSessionOrder>(&raw)
            {
                for item in parsed.order {
                    let clean = sanitize_profile_name(&item);
                    if !out.contains(&clean) {
                        out.push(clean);
                    }
                }
            }
        }
        for item in &self.config.session_order {
            let clean = sanitize_profile_name(item);
            if !out.contains(&clean) {
                out.push(clean);
            }
        }
        out
    }

    /// Saves the user-defined session order to `config.session_order` and `<session_dir>/session_order.toml`.
    pub fn save_session_order(&mut self, order: Vec<String>) {
        let mut dedup = Vec::with_capacity(order.len());
        for item in order {
            let clean = sanitize_profile_name(&item);
            if !dedup.contains(&clean) {
                dedup.push(clean);
            }
        }
        self.config.session_order = dedup.clone();
        self.drawer.invalidate_saved_sessions();
        if self.should_persist_sessions_to_disk()
            && let Ok(dir) = self.resolve_session_dir()
        {
            let _ = crate::secure_fs::create_private_dir_all(&dir);
            let payload = PersistedSessionOrder { order: dedup };
            if let Ok(toml_str) = toml::to_string_pretty(&payload) {
                let _ = crate::secure_fs::write_private_file(&dir.join("session_order.toml"), toml_str.as_bytes());
            }
        }
    }

    /// Lists all saved workspace session names found in `<session_dir>` (and in-memory session snapshots),
    /// ordered by the user's custom `session_order` first and then alphabetically (`:session list`, `ECO-02`).
    pub fn list_sessions(&self) -> Vec<String> {
        let dir = match self.resolve_session_dir() {
            Ok(d) => d,
            Err(e) => {
                tracing::warn!(error = %e, "session dir unavailable");
                return Vec::new();
            }
        };
        if self.config.session_dir.is_some() && std::fs::read_dir(&dir).is_err() {
            return Vec::new();
        }
        let mut names: Vec<String> = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for e in entries.flatten() {
                let p = e.path();
                if p.extension().and_then(|s| s.to_str()) == Some("toml")
                    && let Some(stem) = p.file_stem().and_then(|s| s.to_str())
                    && !matches!(stem, "layout_profile_meta" | "session_order")
                {
                    let owned = stem.to_owned();
                    if !names.contains(&owned) {
                        names.push(owned);
                    }
                }
            }
        }
        for mem_name in self.layout_profiles_mem.keys() {
            if !matches!(mem_name.as_str(), "layout_profile_meta" | "session_order")
                && !names.contains(mem_name)
            {
                names.push(mem_name.clone());
            }
        }
        for name in self.window_manage.pending_restore.keys() {
            if !names.contains(name) {
                names.push(name.clone());
            }
        }
        let order = self.load_session_order();
        names.sort_by(|a, b| {
            let pos_a = order.iter().position(|x| x == a);
            let pos_b = order.iter().position(|x| x == b);
            match (pos_a, pos_b) {
                (Some(ia), Some(ib)) => ia.cmp(&ib),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => a.cmp(b),
            }
        });
        names
    }

    /// Returns every session (saved, parked, active, tree-registered) in the one authoritative order.
    pub fn ordered_sessions_with_active(&self) -> Vec<String> {
        self.session_order_view(&self.load_session_order(), &self.list_sessions())
    }

    /// Generates the next available default session name (`session-2`, `session-3`, ...).
    pub fn generate_next_session_name(&self) -> String {
        let existing = self.ordered_sessions_with_active();
        let mut idx = 2usize;
        loop {
            let candidate = format!("session-{idx}");
            if !existing.contains(&candidate)
                && !self.window_manage.background_sessions.contains_key(&candidate)
            {
                return candidate;
            }
            idx += 1;
        }
    }

    /// Initializes a CLI `-n`/`--new-session` or `-B`/`--blank` workspace on startup by reusing
    /// the freshly spawned initial pane without killing its shell or overwriting prior `"default"` session state.
    pub fn init_cli_new_session(&mut self, name_opt: Option<&str>, blank: bool) -> Result<String> {
        let new_name = match name_opt.filter(|s| !s.trim().is_empty()) {
            Some(raw) => sanitize_profile_name(raw),
            None if blank => "blank".to_string(),
            None => self.generate_next_session_name(),
        };
        self.config.history_session = new_name.clone();
        self.config.active_layout_profile = new_name.clone();
        if blank {
            self.active_pane_mut().prompt_mut().history.clear();
            let _ = self.active_pane_mut().vt_mut().clear_scrollback();
        } else {
            self.sync_history_config();
            let snap = self.snapshot_session(&new_name);
            self.layout_profiles_mem.insert(new_name.clone(), snap);
            if self.should_persist_sessions_to_disk() {
                let _ = self.save_session(&new_name);
            }
            let mut order = self.ordered_sessions_with_active();
            if !order.contains(&new_name) {
                order.push(new_name.clone());
            }
            self.save_session_order(order);
        }
        self.daemon_state
            .session_tree
            .upsert_session(&new_name, SessionNodeKind::Rooted, None);
        self.daemon_state.session_panes.insert(new_name.clone(), 1);
        Ok(new_name)
    }

    /// Per-pane cleanup for every current pane id, for sites that replace `panes` wholesale
    /// (session new/switch, layout restore) instead of going through `remove_pane`: without it
    /// agent names, queued prompts and fleet references keep ids that new panes then reuse.
    pub(crate) fn forget_all_pane_ids_before_replace(&mut self) {
        // New panes reuse the ids: a pick would act on a different pane.
        self.url_open.menu = None;
        self.window_manage.window_order.clear();
        let dropped: Vec<crate::wm::PaneId> = self.panes.keys().copied().collect();
        for id in dropped {
            self.fleet.remove_pane_references(id);
            self.agent_mail.forget_pane(id);
            self.prompt_queue.remove_pane(id);
        }
    }

    /// Drops what refers to the pane `id` that is being removed.
    pub(crate) fn forget_pane_references(&mut self, id: crate::wm::PaneId) {
        self.fleet.remove_pane_references(id);
        if self.url_open.menu.as_ref().is_some_and(|m| m.pane == id) {
            self.url_open.menu = None;
        }
    }

    /// Starts a clean 1-pane session named `name` (or auto-generated if `None`) and makes it active.
    /// The outgoing session keeps running in the background; re-creating the active session under
    /// its own name resets it in place, moving its running windows to `<name>-kept`. A name that is already live in the background is refused.
    /// When `blank` is `true`, clears initial command history and scrollback without saving the outgoing session.
    pub fn create_new_session(&mut self, name_opt: Option<&str>, blank: bool) -> Result<String> {
        let outgoing = sanitize_profile_name(&self.config.history_session);
        let new_name = match name_opt.filter(|s| !s.trim().is_empty()) {
            Some(raw) => sanitize_profile_name(raw),
            None if blank => "blank".to_string(),
            None => self.generate_next_session_name(),
        };
        if new_name != outgoing && self.window_manage.background_sessions.contains_key(&new_name) {
            return Err(crate::error::BiltermError::Config(format!(
                "session '{new_name}' is already running in the background (use :session switch {new_name})"
            )));
        }
        if new_name != outgoing && self.window_manage.pending_restore.contains_key(&new_name) {
            return Err(crate::error::BiltermError::Config(format!(
                "session '{new_name}' is waiting to be restored (use :session switch {new_name})"
            )));
        }
        self.restore_drop_session(&new_name);
        // An empty pane map means the caller already parked the outgoing session.
        if !blank && self.config.layout_autosave && !self.panes.is_empty() {
            let snap = self.snapshot_session(&outgoing);
            self.layout_profiles_mem.insert(outgoing.clone(), snap);
            if self.should_persist_sessions_to_disk() {
                let _ = self.save_session(&outgoing);
            }
        }

        let (rows, cols) = self.default_size;
        let mut initial_pane = if self.model_only_panes() {
            CompositePane::new_headless(1, rows, cols)
        } else {
            CompositePane::spawn(
                1,
                PtyConfig {
                    rows,
                    cols,
                    ..Default::default()
                },
            )
            .unwrap_or_else(|_| CompositePane::new_headless(1, rows, cols))
        };
        initial_pane.set_scroll_mode_from_config(self.config.scroll_mode);
        self.init_pane_prompt_mode(&mut initial_pane);

        let mut new_panes = BTreeMap::new();
        new_panes.insert(1, initial_pane);
        // Queued prompts stay with a session that is parked, not replaced.
        let parks = new_name != outgoing;
        let prompts = if parks { std::mem::take(&mut self.prompt_queue) } else { Default::default() };
        self.forget_all_pane_ids_before_replace();
        if parks {
            self.prompt_queue = prompts;
        }
        // Resetting the active session in place parks its running windows instead (#93).
        let kept_note = if new_name != outgoing {
            self.park_active_session();
            None
        } else {
            self.park_live_panes_before_reset()
        };
        self.panes = new_panes;
        self.window_manage.tray = Default::default();
        self.split_tree = SplitTree::new(1);
        self.z_stack = ZStack::new(1);
        self.layout_mode = WorkspaceLayoutMode::Tiled;
        self.zoomed_pane = None;
        self.next_pane_id = 2;
        self.clear_agents_demo();
        self.client_detached = false;

        self.config.history_session = new_name.clone();
        self.config.active_layout_profile = new_name.clone();

        if blank {
            self.active_pane_mut().prompt_mut().history.clear();
            let _ = self.active_pane_mut().vt_mut().clear_scrollback();
        } else {
            self.sync_history_config();
            let snap = self.snapshot_session(&new_name);
            self.layout_profiles_mem.insert(new_name.clone(), snap);
            if self.should_persist_sessions_to_disk() {
                let _ = self.save_session(&new_name);
            }
            let mut order = self.ordered_sessions_with_active();
            if !order.contains(&new_name) {
                order.push(new_name.clone());
            }
            self.save_session_order(order);
        }

        self.daemon_state
            .session_tree
            .upsert_session(&new_name, SessionNodeKind::Rooted, None);
        self.daemon_state.session_panes.insert(new_name.clone(), 1);
        self.reflow_default_viewport();
        self.rebalance_scrollback(Instant::now());
        if let Some(note) = kept_note {
            self.active_pane_mut().set_status_message(Some(note));
        }
        Ok(new_name)
    }

    /// Refuses `new` when another live session has that name: taking it over would drop that
    /// session's windows and end their programs.
    pub(crate) fn refuse_live_session_name(&self, old: &str, new: &str) -> std::result::Result<(), String> {
        let new = sanitize_profile_name(new);
        let taken = self.live_session_names().iter().map(|n| sanitize_profile_name(n)).any(|n| n == new)
            || self.window_manage.pending_restore.contains_key(&new);
        if taken && sanitize_profile_name(old) != new {
            return Err(format!("session '{new}' already exists; choose another name"));
        }
        Ok(())
    }

    /// Renames `old_name_opt` (or the active session when `None`) to `new_raw`, preserving its slot in `session_order`.
    pub fn rename_session(
        &mut self,
        old_name_opt: Option<&str>,
        new_raw: &str,
    ) -> std::result::Result<(String, String), String> {
        if new_raw.trim().is_empty() {
            return Err("Usage: :session rename [old_name] <new_name>".to_string());
        }
        let old_name = old_name_opt
            .filter(|s| !s.trim().is_empty())
            .map(sanitize_profile_name)
            .unwrap_or_else(|| sanitize_profile_name(&self.config.history_session));
        let new_name = sanitize_profile_name(new_raw);
        if old_name == new_name {
            return Ok((old_name, new_name));
        }
        self.refuse_live_session_name(&old_name, &new_name)?;

        let mut order = self.ordered_sessions_with_active();
        if let Some(pos) = order.iter().position(|x| x == &old_name) {
            order[pos] = new_name.clone();
        } else {
            order.push(new_name.clone());
        }

        let parked = &mut self.window_manage.background_sessions;
        let raw_old = old_name_opt.map_or("", str::trim);
        if let Some(bg) = parked.remove(raw_old).or_else(|| parked.remove(&old_name)) {
            parked.insert(new_name.clone(), bg);
        }
        self.restore_rename_session(&old_name, &new_name);
        if let Some(mut snap) = self.window_manage.pending_restore.remove(&old_name) {
            snap.name = new_name.clone();
            self.window_manage.pending_restore.insert(new_name.clone(), snap);
        }
        if let Some(mut snap) = self.layout_profiles_mem.remove(&old_name) {
            snap.name = new_name.clone();
            self.layout_profiles_mem.insert(new_name.clone(), snap);
        }

        if let Ok(dir) = self.resolve_session_dir() {
            let old_path = dir.join(format!("{old_name}.toml"));
            let new_path = dir.join(format!("{new_name}.toml"));
            if old_path.is_file() {
                if let Ok(raw) = std::fs::read_to_string(&old_path)
                    && let Ok(mut saved) = toml::from_str::<SavedWorkspaceSession>(&raw)
                {
                    saved.name = new_name.clone();
                    if let Ok(toml_str) = toml::to_string_pretty(&saved) {
                        let _ = crate::secure_fs::write_private_file(&new_path, toml_str.as_bytes());
                    }
                } else {
                    let _ = std::fs::rename(&old_path, &new_path);
                }
                let _ = std::fs::remove_file(&old_path);
            }
        }

        if sanitize_profile_name(&self.config.history_session) == old_name {
            self.config.history_session = new_name.clone();
            if sanitize_profile_name(&self.config.active_layout_profile) == old_name {
                self.config.active_layout_profile = new_name.clone();
            }
            if sanitize_profile_name(&self.config.default_layout_profile) == old_name {
                self.config.default_layout_profile = new_name.clone();
            }
            self.sync_history_config();
            let snap = self.snapshot_session(&new_name);
            self.layout_profiles_mem.insert(new_name.clone(), snap);
            if self.should_persist_sessions_to_disk() {
                let _ = self.save_session(&new_name);
            }
        }

        if let Some(cnt) = self.daemon_state.session_panes.remove(&old_name) {
            self.daemon_state.session_panes.insert(new_name.clone(), cnt);
        }
        if !self.daemon_state.session_tree.rename_node(&old_name, &new_name) {
            self.daemon_state
                .session_tree
                .upsert_session(&new_name, SessionNodeKind::Rooted, None);
        }
        self.save_session_order(order);
        Ok((old_name, new_name))
    }

    /// Switches to session `name`, or creates it if it does not exist yet. The outgoing session
    /// keeps running in the background whichever way the target comes up (live, saved, or new).
    /// Returns `(session, pane_count, created)`; switching to the active session changes nothing.
    pub fn switch_or_create_session(&mut self, name: &str) -> Result<(String, usize, bool)> {
        let target = sanitize_profile_name(name);
        let live = [name, target.as_str()]
            .into_iter()
            .find(|k| self.window_manage.background_sessions.contains_key(*k))
            .map(str::to_string);
        if let Some(key) = live {
            let count = self
                .switch_to_session_preserving_panes(&key)
                .map_err(crate::error::BiltermError::Config)?;
            return Ok((self.config.history_session.clone(), count, false));
        }
        let outgoing = sanitize_profile_name(&self.config.history_session);
        if outgoing == target {
            return Ok((target, self.panes.len(), false));
        }
        let saved = self.layout_profiles_mem.contains_key(&target)
            || self.window_manage.pending_restore.contains_key(&target)
            || self
                .resolve_session_dir()
                .map(|d| d.join(format!("{target}.toml")).is_file())
                .unwrap_or(false);
        if self.config.layout_autosave {
            let snap = self.snapshot_session(&outgoing);
            self.layout_profiles_mem.insert(outgoing.clone(), snap);
            if self.should_persist_sessions_to_disk() {
                let _ = self.save_session(&outgoing);
            }
        }
        // Restoring or creating the target over the live panes would drop them and kill their
        // programs, so the outgoing session is parked first.
        let count = self
            .switch_to_session_preserving_panes(&target)
            .map_err(crate::error::BiltermError::Config)?;
        self.sync_history_config();
        self.reflow_default_viewport();
        Ok((target, count, !saved))
    }

    /// Moves `session_opt` (or the active session) to `target_pos` (`up`, `down`, `top`, `bottom`, or 1-based index).
    pub fn move_session_in_order(
        &mut self,
        session_opt: Option<&str>,
        target_pos: &str,
    ) -> std::result::Result<Vec<String>, String> {
        let mut order = self.ordered_sessions_with_active();
        if order.is_empty() {
            return Err("No sessions available to reorder".to_string());
        }
        let target = session_opt
            .filter(|s| !s.trim().is_empty())
            .map(sanitize_profile_name)
            .unwrap_or_else(|| sanitize_profile_name(&self.config.history_session));
        if !order.contains(&target) {
            order.push(target.clone());
        }
        let cur_idx = order.iter().position(|x| x == &target).unwrap_or(0);
        let len = order.len();
        let new_idx = crate::wm::session_order::resolve_move_index(cur_idx, len, target_pos).ok_or_else(|| {
            "Usage: :session move [name] <up|down|top|bottom|1..N>".to_string()
        })?;
        let item = order.remove(cur_idx);
        order.insert(new_idx, item);
        self.save_session_order(order.clone());
        Ok(order)
    }

    /// Reorders the session list so `names` appear first in the given order, followed by any remaining sessions.
    pub fn reorder_sessions(&mut self, names: &[&str]) -> Vec<String> {
        let existing = self.ordered_sessions_with_active();
        let mut new_order: Vec<String> = Vec::with_capacity(existing.len().max(names.len()));
        for &raw in names {
            let clean = sanitize_profile_name(raw);
            if !new_order.contains(&clean) {
                new_order.push(clean);
            }
        }
        for s in existing {
            if !new_order.contains(&s) {
                new_order.push(s);
            }
        }
        self.save_session_order(new_order.clone());
        new_order
    }

    /// Deletes a saved session from disk and removes it from `session_order`; a session live in the
    /// background ends with it. The active session is ended through `end_session` instead.
    pub fn delete_session(&mut self, name: &str) -> std::result::Result<String, String> {
        let target = sanitize_profile_name(name);
        if target == sanitize_profile_name(&self.config.history_session) {
            return Err(format!(
                "Cannot delete currently active session '{target}' (use :session kill, or switch first)"
            ));
        }
        if self.forget_session_everywhere(name) {
            Ok(target)
        } else {
            Err(format!("Session '{target}' not found"))
        }
    }

    /// Drops every trace of session `name`: its live background panes (ending their programs), its
    /// in-memory and on-disk layout and its `session_order` slot. `false` when nothing was there.
    pub(crate) fn forget_session_everywhere(&mut self, name: &str) -> bool {
        let target = sanitize_profile_name(name);
        let mut removed = self.layout_profiles_mem.remove(&target).is_some();
        removed |= self.window_manage.pending_restore.remove(&target).is_some();
        self.restore_forget_ended(&target);
        for key in [name, target.as_str()] {
            removed |= self.window_manage.background_sessions.remove(key).is_some();
        }
        if let Ok(dir) = self.resolve_session_dir() {
            let p = dir.join(format!("{target}.toml"));
            if p.is_file() && std::fs::remove_file(p).is_ok() {
                removed = true;
            }
        }
        self.daemon_state.session_panes.remove(&target);
        let mut order = self.load_session_order();
        if let Some(pos) = order.iter().position(|x| x == &target) {
            order.remove(pos);
            self.save_session_order(order);
            removed = true;
        }
        removed
    }

    /// Handles `:session new|blank|rename|switch|move|reorder|delete` subcommands.
    pub(super) fn execute_session_management_command(&mut self, subcmd: &str) -> bool {
        let parts: Vec<&str> = subcmd.split_whitespace().collect();
        let Some(&verb) = parts.first() else {
            return false;
        };
        match verb {
            "new" | "create" => {
                let blank = matches!(parts.get(1).copied(), Some("--blank" | "-B" | "blank"));
                let name_arg = if blank {
                    parts.get(2).copied()
                } else {
                    parts.get(1).copied()
                };
                let msg = match self.create_new_session(name_arg, blank) {
                    Ok(name) => format!(
                        "Created and switched to {}session '{name}' (1 pane)",
                        if blank { "blank " } else { "new " }
                    ),
                    Err(e) => format!("Session create error: {e}"),
                };
                self.active_pane_mut().set_status_message(Some(msg));
                true
            }
            "blank" | "clean" => {
                let name_arg = parts.get(1).copied();
                let msg = match self.create_new_session(name_arg, true) {
                    Ok(name) => format!("Started blank session '{name}' (clean 1-pane workspace)"),
                    Err(e) => format!("Blank session error: {e}"),
                };
                self.active_pane_mut().set_status_message(Some(msg));
                true
            }
            "rename" | "name" => {
                let res = if parts.len() >= 3 {
                    self.rename_session(parts.get(1).copied(), parts[2])
                } else if let Some(&new_n) = parts.get(1) {
                    self.rename_session(None, new_n)
                } else {
                    Err("Usage: :session rename [old_name] <new_name>".to_string())
                };
                let msg = match res {
                    Ok((old_n, new_n)) => format!("Renamed session '{old_n}' -> '{new_n}'"),
                    Err(e) => {
                        self.record_automation_error_msg(e.clone());
                        e
                    }
                };
                self.active_pane_mut().set_status_message(Some(msg));
                true
            }
            "switch" | "open" => {
                let Some(&name) = parts.get(1) else {
                    self.open_session_list();
                    return true;
                };
                let msg = match self.switch_or_create_session(name) {
                    Ok((sess, count, created)) => {
                        if created {
                            format!("Created and switched to new session '{sess}' ({count} pane)")
                        } else {
                            format!("Switched to session '{sess}' ({count} pane(s))")
                        }
                    }
                    Err(e) => format!("Session switch error: {e}"),
                };
                self.active_pane_mut().set_status_message(Some(msg));
                true
            }
            "move" => {
                let res = if parts.len() >= 3 {
                    self.move_session_in_order(parts.get(1).copied(), parts[2])
                } else if let Some(&dir) = parts.get(1) {
                    self.move_session_in_order(None, dir)
                } else {
                    Err("Usage: :session move [name] <up|down|top|bottom|1..N>".to_string())
                };
                let msg = match res {
                    Ok(order) => format!("Session order: {}", order.join(", ")),
                    Err(e) => {
                        self.record_automation_error_msg(e.clone());
                        e
                    }
                };
                self.active_pane_mut().set_status_message(Some(msg));
                true
            }
            "up" | "down" | "top" | "bottom" => {
                let sess_opt = parts.get(1).copied();
                let msg = match self.move_session_in_order(sess_opt, verb) {
                    Ok(order) => format!("Session order: {}", order.join(", ")),
                    Err(e) => e,
                };
                self.active_pane_mut().set_status_message(Some(msg));
                true
            }
            "reorder" | "order" => {
                if parts.len() < 2 {
                    let msg = "Usage: :session reorder <session1> <session2> ...".to_string();
                    self.record_automation_error_msg(msg.clone());
                    self.active_pane_mut().set_status_message(Some(msg));
                    return true;
                }
                let order = self.reorder_sessions(&parts[1..]);
                self.active_pane_mut()
                    .set_status_message(Some(format!("Session order: {}", order.join(", "))));
                true
            }
            "swap" => {
                let (Some(&a), Some(&b)) = (parts.get(1), parts.get(2)) else {
                    let msg = "Usage: :session swap <session1> <session2>".to_string();
                    self.record_automation_error_msg(msg.clone());
                    self.active_pane_mut().set_status_message(Some(msg));
                    return true;
                };
                let mut order = self.ordered_sessions_with_active();
                let clean_a = sanitize_profile_name(a);
                let clean_b = sanitize_profile_name(b);
                if !order.contains(&clean_a) {
                    order.push(clean_a.clone());
                }
                if !order.contains(&clean_b) {
                    order.push(clean_b.clone());
                }
                if let (Some(ia), Some(ib)) = (
                    order.iter().position(|x| x == &clean_a),
                    order.iter().position(|x| x == &clean_b),
                ) {
                    order.swap(ia, ib);
                    self.save_session_order(order.clone());
                }
                self.active_pane_mut()
                    .set_status_message(Some(format!("Session order: {}", order.join(", "))));
                true
            }
            "delete" | "rm" | "remove" | "kill" | "end" | "close" => {
                let name = parts.get(1).copied();
                let delete = matches!(verb, "delete" | "rm" | "remove");
                if delete && name.is_none() {
                    let msg = "Usage: :session delete <name>".to_string();
                    self.record_automation_error_msg(msg.clone());
                    self.active_pane_mut().set_status_message(Some(msg));
                    return true;
                }
                // The quit request of ending the last session is only honoured through `apply`.
                let _ = self.end_session_command(name, delete);
                true
            }
            _ => self.execute_session_pane_state_command(verb, &parts, subcmd),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::colon_command::{execute_wm_colon_command, parse_colon_command};
    use crate::input::handle_wm_mouse_event;
    use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    use ratatui::layout::Rect;

    #[test]
    fn session_new_rename_and_reorder_preserves_custom_order() {
        let mut wm = WindowManager::new_headless(24, 80);
        let dir = std::env::temp_dir().join(format!(
            "bilterm_session_mgr_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        wm.config_mut().session_dir = Some(dir.to_string_lossy().into_owned());

        execute_wm_colon_command(&mut wm, parse_colon_command(":session new alpha").unwrap().unwrap());
        assert_eq!(wm.config().history_session, "alpha");

        execute_wm_colon_command(&mut wm, parse_colon_command(":session new beta").unwrap().unwrap());
        assert_eq!(wm.config().history_session, "beta");

        execute_wm_colon_command(&mut wm, parse_colon_command(":session blank gamma").unwrap().unwrap());
        assert_eq!(wm.config().history_session, "gamma");
        assert_eq!(wm.pane_count(), 1);

        execute_wm_colon_command(&mut wm, parse_colon_command(":session rename gamma delta").unwrap().unwrap());
        assert_eq!(wm.config().history_session, "delta");

        execute_wm_colon_command(&mut wm, parse_colon_command(":session reorder delta alpha beta default").unwrap().unwrap());
        let ordered = wm.list_sessions();
        assert_eq!(ordered, vec!["delta", "alpha", "beta", "default"]);

        execute_wm_colon_command(&mut wm, parse_colon_command(":session move delta bottom").unwrap().unwrap());
        let ordered2 = wm.list_sessions();
        assert_eq!(ordered2, vec!["alpha", "beta", "default", "delta"]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn borland_menubar_help_and_modal_rows_are_clickable() {
        let mut wm = WindowManager::new_headless(24, 80);
        wm.config_mut().show_top_menubar = true;
        let screen = Rect::new(0, 0, 80, 24);

        // " Help " sits at category 6 (columns 45..51); " Daemon " sits at category 7 (columns 51..59)
        assert_eq!(crate::ui::modals::menubar_category_at_col(47), Some(6));
        assert_eq!(crate::ui::modals::menubar_category_at_col(54), Some(7));

        // 1. Click " Help " on the top menu bar -> opens category 6 dropdown
        let click_help_bar = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 47,
            row: 0,
            modifiers: KeyModifiers::NONE,
        };
        handle_wm_mouse_event(&mut wm, click_help_bar, screen).unwrap();
        assert_eq!(wm.menubar_open_category(), Some(6));

        // 2. Click item 0 ("Help Reference (F1)") inside the Help dropdown (row = workspace_area.y + 1 = 2)
        let dropdown = crate::ui::modals::menubar_dropdown_rect(6, Rect::new(0, 1, 80, 22));
        let click_dropdown_item0 = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: dropdown.x + 2,
            row: dropdown.y + 1,
            modifiers: KeyModifiers::NONE,
        };
        handle_wm_mouse_event(&mut wm, click_dropdown_item0, screen).unwrap();
        assert!(wm.is_help_visible());

        // 3. Click row 2 inside the open Help modal ("Ctrl+X ? / F1 / :help") -> closes Help modal
        let modal_rect = wm.active_modal_rect(Rect::new(0, 1, 80, 22)).unwrap();
        let inner = crate::wm::inset_window_frame(modal_rect);
        let click_help_row = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: inner.x + 2,
            row: inner.y + 2,
            modifiers: KeyModifiers::NONE,
        };
        handle_wm_mouse_event(&mut wm, click_help_row, screen).unwrap();
        assert!(!wm.is_help_visible());
    }

    #[test]
    fn rectangular_select_highlight_and_copy_via_colon_and_mouse() {
        let mut wm = WindowManager::new_headless(24, 80);
        wm.active_pane_mut().set_prompt_anchor(crate::pane::PromptAnchor::Bottom);
        wm.active_pane_mut().process_pty_output(b"ALPHA_111_END\r\nBETA__222_END\r\nGAMMA_333_END\r\n");

        // 1. Coordinate-based :rect <r1> <c1> <r2> <c2> highlights a 3x3 block (rows 1..=3, cols 7..=9)
        let cmd = parse_colon_command(":rect 1 7 3 9").unwrap().unwrap();
        wm.apply(cmd).unwrap();
        assert!(wm.active_pane().copy_mode().active);
        assert_eq!(wm.active_pane().copy_mode().selection_kind, crate::pane::CopySelectionKind::Block);
        assert_eq!(wm.active_pane().copy_mode().selection_dimensions(), Some((3, 3)));
        assert!(wm.active_pane().copy_mode().is_cell_selected(0, 6));
        assert!(!wm.active_pane().copy_mode().is_cell_selected(0, 5));

        // 2. :rect copy yanks the 3x3 block ("111\n222\n333") and emits OSC 52
        let copy_cmd = parse_colon_command(":rect copy").unwrap().unwrap();
        wm.apply(copy_cmd).unwrap();
        assert_eq!(wm.active_pane().prompt().yank_buffer, "111\n222\n333");
        assert!(wm.active_pane().last_osc52_sequence().is_some());

        // 3. :rect mode on enables plain LeftDrag rectangular block selection that keeps highlight on mouse-up
        let mode_cmd = parse_colon_command(":rect mode on").unwrap().unwrap();
        wm.apply(mode_cmd).unwrap();
        assert!(wm.active_pane().copy_mode().rect_mode);

        let screen = Rect::new(0, 0, 80, 24);
        for (kind, col, row) in [
            (MouseEventKind::Down(MouseButton::Left), 0, 0),
            (MouseEventKind::Drag(MouseButton::Left), 4, 1),
            (MouseEventKind::Up(MouseButton::Left), 4, 1),
        ] {
            handle_wm_mouse_event(&mut wm, MouseEvent { kind, column: col, row, modifiers: KeyModifiers::NONE }, screen).unwrap();
        }
        assert!(wm.active_pane().copy_mode().active);
        assert_eq!(wm.active_pane().copy_mode().selection_kind, crate::pane::CopySelectionKind::Block);
        assert_eq!(wm.active_pane().prompt().yank_buffer, "111\n222\n333");
        wm.apply(parse_colon_command(":rect copy").unwrap().unwrap()).unwrap();
        assert_eq!(wm.active_pane().prompt().yank_buffer, "ALPHA\nBETA_");
    }

    #[test]
    fn session_persists_and_restores_shell_running_commands_and_cwd_per_pane() {
        let tmp = tempfile::tempdir().unwrap();
        let mut wm = WindowManager::new_headless(24, 80);
        wm.config_mut().session_dir = Some(tmp.path().to_string_lossy().into_owned());
        wm.config_mut().history_session = "dev-stack".to_string();
        execute_wm_colon_command(&mut wm, parse_colon_command(":session shell /bin/zsh -l").unwrap().unwrap());
        wm.active_pane_mut().submit_command("cd /tmp/frontend").unwrap();
        wm.active_pane_mut().submit_command("npm run dev -- --port 3000").unwrap();
        assert!(wm.active_pane().resolve_cwd().to_string_lossy().replace('\\', "/").ends_with("/tmp/frontend"));
        assert_eq!(wm.active_pane().resolve_running_command().as_deref(), Some("npm run dev -- --port 3000"));
        let p2 = wm.split_focused(crate::wm::SplitDirection::Vertical).unwrap();
        assert_eq!(wm.active_pane_id(), p2);
        execute_wm_colon_command(&mut wm, parse_colon_command(":session shell /usr/bin/fish -i").unwrap().unwrap());
        execute_wm_colon_command(&mut wm, parse_colon_command(":session cwd /var/log/nginx").unwrap().unwrap());
        execute_wm_colon_command(&mut wm, parse_colon_command(":session cmd tail -f access.log").unwrap().unwrap());
        execute_wm_colon_command(&mut wm, parse_colon_command(":session save dev-stack").unwrap().unwrap());
        let mut wm2 = WindowManager::new_headless(24, 80);
        wm2.config_mut().session_dir = Some(tmp.path().to_string_lossy().into_owned());
        // Replaying typed commands is opt-in (off by default).
        assert!(!wm2.config().session_restore_processes);
        execute_wm_colon_command(&mut wm2, parse_colon_command(":session processes on").unwrap().unwrap());
        execute_wm_colon_command(&mut wm2, parse_colon_command(":session restore dev-stack").unwrap().unwrap());
        assert_eq!(wm2.pane_count(), 2);
        // Restore only enqueues: nothing is typed until the paced scheduler ticks.
        assert!(wm2.panes().values().all(|p| p.last_pty_write().is_empty()));
        for ms in (0..3_000).step_by(100) {
            wm2.restore_tick_ms(ms);
        }
        let pane1 = wm2.panes().get(&1).unwrap();
        assert_eq!(pane1.shell_program(), "/bin/zsh");
        assert_eq!(pane1.shell_args(), &["-l".to_string()]);
        assert!(pane1.resolve_cwd().to_string_lossy().replace('\\', "/").ends_with("/tmp/frontend"));
        assert_eq!(pane1.resolve_running_command().as_deref(), Some("npm run dev -- --port 3000"));
        assert_eq!(pane1.last_pty_write(), b"npm run dev -- --port 3000\n");

        let pane2 = wm2.panes().get(&p2).unwrap();
        assert_eq!(pane2.shell_program(), "/usr/bin/fish");
        assert_eq!(pane2.shell_args(), &["-i".to_string()]);
        assert_eq!(pane2.resolve_cwd(), std::path::PathBuf::from("/var/log/nginx"));
        assert_eq!(pane2.resolve_running_command().as_deref(), Some("tail -f access.log"));
        assert_eq!(pane2.last_pty_write(), b"tail -f access.log\n");

        // Verify :session processes off disables auto-relaunch until :session relaunch is called
        let mut wm3 = WindowManager::new_headless(24, 80);
        wm3.config_mut().session_dir = Some(tmp.path().to_string_lossy().into_owned());
        execute_wm_colon_command(&mut wm3, parse_colon_command(":session processes off").unwrap().unwrap());
        assert!(!wm3.config().session_restore_processes);
        execute_wm_colon_command(&mut wm3, parse_colon_command(":session restore dev-stack").unwrap().unwrap());
        for ms in (0..3_000).step_by(100) {
            wm3.restore_tick_ms(ms);
        }
        // `npm run dev` is an arbitrary command: parked (pre-typed), not run, with processes off.
        assert!(wm3.panes().get(&1).unwrap().last_pty_write().is_empty());
        assert_eq!(wm3.panes().get(&1).unwrap().prompt().text(), "npm run dev -- --port 3000");
        execute_wm_colon_command(&mut wm3, parse_colon_command(":session relaunch").unwrap().unwrap());
        for ms in (3_000..6_000).step_by(100) {
            wm3.restore_tick_ms(ms);
        }
        assert_eq!(wm3.panes().get(&1).unwrap().last_pty_write(), b"npm run dev -- --port 3000\n");
    }
}
