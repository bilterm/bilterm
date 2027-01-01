//! Multi-window selection, atomic bulk operations, and single-step topology undo (`SES-03`, `SES-04`).

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::time::Instant;

use crate::pane::{CompositePane, PaneId};
use crate::pty::PtyConfig;
use crate::wm::split_tree::{SplitDirection, SplitTree};
use crate::wm::{SavedWorkspaceSession, WindowManager, WorkspaceLayoutMode};

use super::{
    BackgroundSessionState, WindowBulkOp, WindowSelectTarget, WorkspaceTopologyUndo,
    disambiguate_name, validate_session_path, validate_window_name,
};

impl WindowManager {
    /// Updates window selection according to `target` (`SES-03`).
    pub fn select_window(&mut self, target: &WindowSelectTarget) -> Result<usize, String> {
        match target {
            WindowSelectTarget::Toggle(id) => {
                if !self.panes.contains_key(id) {
                    return Err(format!("Window {id} not found in active session"));
                }
                if self.window_manage.selected_windows.contains(id) {
                    self.window_manage.selected_windows.remove(id);
                } else {
                    self.window_manage.selected_windows.insert(*id);
                }
            }
            WindowSelectTarget::All => {
                for &id in self.panes.keys() {
                    self.window_manage.selected_windows.insert(id);
                }
            }
            WindowSelectTarget::None => {
                self.window_manage.selected_windows.clear();
            }
            WindowSelectTarget::Invert => {
                let mut inverted = BTreeSet::new();
                for &id in self.panes.keys() {
                    if !self.window_manage.selected_windows.contains(&id) {
                        inverted.insert(id);
                    }
                }
                self.window_manage.selected_windows = inverted;
            }
            WindowSelectTarget::Range { from, to } => {
                let order = self.z_stack.order();
                let pos_from = order.iter().position(|&x| x == *from);
                let pos_to = order.iter().position(|&x| x == *to);
                match (pos_from, pos_to) {
                    (Some(pf), Some(pt)) => {
                        let (start, end) = if pf <= pt { (pf, pt) } else { (pt, pf) };
                        for &id in &order[start..=end] {
                            self.window_manage.selected_windows.insert(id);
                        }
                    }
                    _ => {
                        let (min, max) = if from <= to { (*from, *to) } else { (*to, *from) };
                        for &id in self.panes.keys() {
                            if id >= min && id <= max {
                                self.window_manage.selected_windows.insert(id);
                            }
                        }
                    }
                }
            }
            WindowSelectTarget::Explicit(ids) => {
                self.window_manage.selected_windows.clear();
                for &id in ids {
                    if self.panes.contains_key(&id) {
                        self.window_manage.selected_windows.insert(id);
                    }
                }
            }
        }
        Ok(self.window_manage.selected_windows.len())
    }

    /// Executes an atomic all-or-nothing bulk operation on selected windows (`SES-03`).
    pub fn apply_bulk_op(&mut self, op: &WindowBulkOp) -> Result<String, String> {
        let selected: Vec<PaneId> = self
            .window_manage
            .selected_windows
            .iter()
            .copied()
            .collect();
        if selected.is_empty() {
            return Err("No windows selected for bulk operation".to_string());
        }

        // Pre-validate all selected windows exist in current session
        for &id in &selected {
            if !self.panes.contains_key(&id) {
                return Err(format!(
                    "Selected window {id} does not exist in active session"
                ));
            }
        }

        match op {
            WindowBulkOp::Move { target_session } => {
                let target_clean = target_session.trim();
                validate_session_path(target_clean)?;
                let cur_session = self.config.history_session.trim().to_string();
                if target_clean == cur_session {
                    return Err(format!(
                        "Cannot bulk move to current active session '{cur_session}'"
                    ));
                }
                if !self.session_exists(target_clean) {
                    return Err(format!("Target session '{target_clean}' not found"));
                }
                // Everything that can refuse a move is checked before the first window leaves.
                if let Some(id) = selected.iter().find(|id| self.panes[*id].empty_placeholder) {
                    return Err(format!("Window {id} not found in active session"));
                }
                self.hydrate_saved_session(target_clean)?;

                self.capture_topology_undo(
                    &format!(
                        "bulk move {} window(s) to '{target_clean}'",
                        selected.len()
                    ),
                    vec![cur_session, target_clean.to_string()],
                );

                // The entry above covers the whole move: the ones each window records are dropped.
                let history = std::mem::take(&mut self.window_manage.undo_stack);
                let moved = selected
                    .iter()
                    .try_for_each(|&id| self.move_window_to_session(Some(id), target_clean, false).map(drop));
                self.window_manage.undo_stack = history;
                moved?;
                self.window_manage.selected_windows.clear();
                self.drawer.invalidate_saved_sessions();
                Ok(format!(
                    "Bulk moved {} window(s) to '{target_clean}'",
                    selected.len()
                ))
            }
            WindowBulkOp::Close => {
                // Check the entire selection before touching topology or arming a focused close.
                for &id in &selected {
                    if self.panes[&id].editor().is_some_and(|ed| ed.is_dirty()) {
                        return Err(format!(
                            "Window {id} has unsaved changes. Save first or use :window bulk close --force to discard."
                        ));
                    }
                }
                // Strictly honor ExitProtectionPolicy (SAFE-01)
                if self.config.exit_protection == crate::pane::ExitProtectionPolicy::Guard {
                    for &id in &selected {
                        if let Some(pane) = self.panes.get(&id)
                            && let Some(cmd) = pane.resolve_running_command()
                        {
                            return Err(format!(
                                "Cannot bulk close window {id}: active process '{cmd}' is protected by exit guard (use --force to override)"
                            ));
                        }
                    }
                }

                self.capture_topology_undo(
                    &format!("bulk close {} window(s)", selected.len()),
                    vec![self.config.history_session.clone()],
                );

                for &id in &selected {
                    if self.panes.len() <= 1 {
                        let (rows, cols) = self.default_size;
                        let next_id = self.next_pane_id;
                        self.next_pane_id += 1;
                        let mut fresh = if self.model_only_panes() {
                            CompositePane::new_headless(next_id, rows, cols)
                        } else {
                            CompositePane::spawn(
                                next_id,
                                PtyConfig {
                                    rows,
                                    cols,
                                    ..Default::default()
                                },
                            )
                            .unwrap_or_else(|_| CompositePane::new_headless(next_id, rows, cols))
                        };
                        fresh.set_scroll_mode_from_config(self.config.scroll_mode);
                        self.init_pane_prompt_mode(&mut fresh);
                        self.panes.insert(next_id, fresh);
                        self.split_tree = SplitTree::new(next_id);
                        self.z_stack.push(next_id);
                    }
                    self.remove_pane(id);
                }
                self.window_manage.selected_windows.clear();
                self.drawer.invalidate_saved_sessions();
                Ok(format!("Bulk closed {} window(s)", selected.len()))
            }
            WindowBulkOp::ForceClose => {
                self.capture_topology_undo(
                    &format!("force bulk close {} window(s)", selected.len()),
                    vec![self.config.history_session.clone()],
                );

                for &id in &selected {
                    if self.panes.len() <= 1 {
                        let (rows, cols) = self.default_size;
                        let next_id = self.next_pane_id;
                        self.next_pane_id += 1;
                        let mut fresh = if self.model_only_panes() {
                            CompositePane::new_headless(next_id, rows, cols)
                        } else {
                            CompositePane::spawn(
                                next_id,
                                PtyConfig {
                                    rows,
                                    cols,
                                    ..Default::default()
                                },
                            )
                            .unwrap_or_else(|_| CompositePane::new_headless(next_id, rows, cols))
                        };
                        fresh.set_scroll_mode_from_config(self.config.scroll_mode);
                        self.init_pane_prompt_mode(&mut fresh);
                        self.panes.insert(next_id, fresh);
                        self.split_tree = SplitTree::new(next_id);
                        self.z_stack.push(next_id);
                    }
                    self.remove_pane(id);
                }
                self.window_manage.selected_windows.clear();
                self.drawer.invalidate_saved_sessions();
                Ok(format!("Force bulk closed {} window(s)", selected.len()))
            }
            WindowBulkOp::RenamePrefix { prefix } => {
                let clean_prefix = prefix.trim();
                validate_window_name(clean_prefix)
                    .map_err(|e| format!("Invalid prefix '{clean_prefix}': {e}"))?;

                let selected_set: HashSet<PaneId> = selected.iter().copied().collect();
                let mut assigned: HashSet<String> = self
                    .panes
                    .iter()
                    .filter(|(id, _)| !selected_set.contains(id))
                    .map(|(_, p)| p.title().to_string())
                    .collect();
                let mut planned: Vec<(PaneId, String)> = Vec::with_capacity(selected.len());
                for &id in &selected {
                    if let Some(pane) = self.panes.get(&id) {
                        let candidate = format!("{clean_prefix}{}", pane.title());
                        validate_window_name(&candidate)?;
                        let final_name = disambiguate_name(&candidate, &assigned);
                        validate_window_name(&final_name)?;
                        assigned.insert(final_name.clone());
                        planned.push((id, final_name));
                    }
                }

                self.capture_topology_undo(
                    &format!(
                        "bulk rename-prefix '{clean_prefix}' on {} window(s)",
                        selected.len()
                    ),
                    vec![self.config.history_session.clone()],
                );

                for (id, final_name) in planned {
                    if let Some(pane) = self.panes.get_mut(&id) {
                        pane.set_custom_title(final_name);
                    }
                }
                self.drawer.invalidate_saved_sessions();
                Ok(format!(
                    "Prefixed {} window(s) with '{clean_prefix}'",
                    selected.len()
                ))
            }
            WindowBulkOp::Tile => {
                self.capture_topology_undo(
                    &format!("bulk tile {} window(s)", selected.len()),
                    vec![self.config.history_session.clone()],
                );

                if let Some(&first) = selected.first() {
                    for &id in &selected {
                        self.window_manage.float_layer.remove(id);
                    }
                    let mut new_tree = SplitTree::new(first);
                    let mut prev = first;
                    for (idx, &id) in selected.iter().skip(1).enumerate() {
                        let dir = if idx % 2 == 0 {
                            SplitDirection::Vertical
                        } else {
                            SplitDirection::Horizontal
                        };
                        new_tree.split_leaf(prev, id, dir);
                        prev = id;
                    }
                    self.split_tree = new_tree;
                    self.layout_mode = WorkspaceLayoutMode::Tiled;
                    self.reflow_default_viewport();
                }
                Ok(format!("Bulk tiled {} window(s)", selected.len()))
            }
            WindowBulkOp::Pin(opt) => {
                // Refuse a mixed selection before changing any pane or recording undo.
                if *opt != Some(true)
                    && selected.iter().filter_map(|id| self.panes.get(id)).any(CompositePane::api_unlock_denied)
                {
                    return Err("cannot remove read-only protection over the API".into());
                }
                self.capture_topology_undo(
                    &format!("bulk pin {} window(s)", selected.len()),
                    vec![self.config.history_session.clone()],
                );

                for &id in &selected {
                    if let Some(pane) = self.panes.get_mut(&id) {
                        let target = opt.unwrap_or(!pane.is_read_only());
                        pane.set_read_only(target);
                    }
                }
                Ok(format!(
                    "Updated pin status for {} window(s)",
                    selected.len()
                ))
            }
        }
    }

    /// Captures a snapshot of affected sessions and selection before a topology mutation (`SES-04`).
    pub fn capture_topology_undo(&mut self, desc: &str, affected_sessions: Vec<String>) {
        let mut snapshot_before = BTreeMap::new();
        let cur_session = self.config.history_session.clone();

        let active_snap = self.snapshot_session(&cur_session);
        snapshot_before.insert(cur_session.clone(), active_snap);

        for s in &affected_sessions {
            if s != &cur_session {
                if let Some(bg) = self.window_manage.background_sessions.get(s) {
                    let bg_empty = bg.panes.len() == 1 && bg.panes.values().all(|p| p.empty_placeholder);
                    let panes_vec: Vec<crate::wm::SavedPaneState> = bg
                        .panes
                        .values()
                        .filter(|p| !p.empty_placeholder)
                        .map(|p| {
                            let chrome = bg.pane_chrome.get(&p.id()).cloned().unwrap_or_default();
                            crate::wm::SavedPaneState {
                                id: p.id(),
                                title: p.title().to_string(),
                                cwd: p.saved_cwd().to_string_lossy().into_owned(),
                                shell: Some(p.shell_program().to_string()),
                                shell_args: p.shell_args().to_vec(),
                                running_command: p.resolve_running_command(),
                                remote_target: p.remote_target().map(ToOwned::to_owned),
                                prompt_anchor: p.prompt().anchor,
                                prompt_height: p.prompt().height,
                                prompt_width_cols: p.prompt().width_cols,
                                prompt_x_offset: p.prompt().x_offset,
                                prompt_input: p.prompt().text(),
                                prompt_api_typed: p.prompt().is_api_typed(),
                                raw_passthrough: Some(p.prompt().manual_raw_override),
                                font_scale_pct: p.font_options().scale_pct,
                                scroll_mode: Some(p.scroll_mode()),
                                scrollback_lines: Vec::new(),
                                read_only: p.is_read_only(),
                                history: crate::wm::session_checkpoint::bounded_history(&p.prompt().history, self.config.session_history_limit),
                                api_history: crate::wm::session_checkpoint::bounded_history(&p.prompt().api_history(), self.config.session_history_limit),
                                yank_history: Vec::new(),
                                api_yank_history: Vec::new(),
                                custom_name: Some(p.title().to_string()),
                                theme: chrome.theme_name,
                                outline: chrome.outline,
                                bold: chrome.bold,
                                colors: chrome.colors,
                                editor: Self::saved_editor(p),
                                agent_name: p.mail_name().map(|m| m.name.clone()),
                                agent_name_auto: p.mail_name().is_some_and(|m| m.auto),
                                browser: Self::saved_browser(p),
                                agent: p.saved_agent().cloned(),
                                alias: p.alias().map(str::to_string),
                                process: Some(p.activity().process.clone()).filter(|n| !n.is_empty()),
                                pid: p.child_pid(),
                            }
                        })
                        .collect();
                    let snap = SavedWorkspaceSession {
                        name: s.clone(),
                        format_version: crate::wm::session::SESSION_FORMAT_VERSION,
                        layout_mode: bg.layout_mode,
                        split_tree: crate::wm::tray::persist::full_view(&bg.split_tree, &bg.z_stack, &bg.tray).0,
                        z_order: crate::wm::tray::persist::full_view(&bg.split_tree, &bg.z_stack, &bg.tray).1.order().to_vec(),
                        z_geometries: bg.z_stack.geometries().iter().map(|(k, v)| (k.to_string(), *v)).collect(),
                        zoomed_pane: bg.zoomed_pane,
                        detached: false,
                        panes: panes_vec,
                        selected_windows: bg.selected_windows.clone(),
                        empty_session: bg_empty,
                        window_order: bg.ordered_window_ids(),
                        quick_terminal: None,
                        tray: bg.tray.saved_items(),
                        float_layer: if bg_empty { Vec::new() } else { bg.float_layer.order.clone() },
                        focus_window: bg.float_layer.focus,
                        quit_reason: None,
                        mid_wave: false,
                        held_pids: Vec::new(),
                        font: self.saved_font(),
                    };
                    snapshot_before.insert(s.clone(), snap);
                } else if let Some(snap) = self.layout_profiles_mem.get(s) {
                    snapshot_before.insert(s.clone(), snap.clone());
                }
            }
        }

        let windows = self.window_identities(&affected_sessions);
        let undo = WorkspaceTopologyUndo {
            windows,
            description: desc.to_string(),
            timestamp: Instant::now(),
            active_session: cur_session,
            affected_sessions,
            snapshot_before,
            selection_before: self.window_manage.selected_windows.clone(),
        };

        self.window_manage.undo_stack.push(undo);
        if self.window_manage.undo_stack.len() > 20 {
            self.window_manage.undo_stack.remove(0);
        }
    }

    /// Renames a session with path validation and topology undo (`SES-02`).
    pub fn rename_session_unified(
        &mut self,
        old_name: Option<&str>,
        new_name: &str,
    ) -> Result<(String, String), String> {
        let clean = new_name.trim();
        validate_session_path(clean)?;
        let cur_session = self.config.history_session.clone();
        let old = old_name.map(str::trim).unwrap_or(&cur_session);

        if old == clean {
            return Ok((old.to_string(), clean.to_string()));
        }
        self.refuse_live_session_name(old, clean)?;

        self.capture_topology_undo(
            &format!("rename session '{old}' to '{clean}'"),
            vec![old.to_string(), clean.to_string()],
        );

        let res = self.rename_session(Some(old), clean);
        self.drawer.invalidate_saved_sessions();
        res
    }

    /// Moves the active session's live panes, layout and per-window chrome into
    /// `background_sessions`, so whatever fills `self.panes` next cannot drop them: dropping a
    /// pane kills its program. Leaves `self.panes` empty, so the caller must install a session
    /// before returning. A no-op when the panes are already parked.
    pub(crate) fn park_active_session(&mut self) {
        if self.panes.is_empty() {
            return;
        }
        // Last line of defence: replacing a parked entry would end its programs.
        self.keep_parked_session_aside();
        // The menu belongs to a pane of the session that is leaving the screen.
        self.close_link_menu();
        let window_order = self.ordered_pane_ids();
        self.window_manage.window_order.clear();
        let pane_state = self.park_pane_state();
        let state = BackgroundSessionState {
            pane_state,
            window_order,
            panes: std::mem::take(&mut self.panes),
            split_tree: self.split_tree.clone(),
            z_stack: self.z_stack.clone(),
            zoomed_pane: self.zoomed_pane,
            selected_windows: self.window_manage.selected_windows.clone(),
            layout_mode: self.layout_mode,
            pane_chrome: std::mem::take(&mut self.pane_chrome),
            parked_seq: super::next_park_seq(),
            quick_terminal: self.take_quick_terminal_for_park(),
            tray: std::mem::take(&mut self.window_manage.tray),
            float_layer: std::mem::take(&mut self.window_manage.float_layer),
        };
        self.window_manage
            .background_sessions
            .insert(self.config.history_session.clone(), state);
    }

    /// Makes the parked session `name` the active one; `false` when no live session is parked
    /// under that name. The caller parks the outgoing session first.
    pub(crate) fn activate_parked_session(&mut self, name: &str) -> bool {
        let Some(bg) = self.window_manage.background_sessions.remove(name) else {
            return false;
        };
        let Some(&max_id) = bg.panes.keys().next_back() else {
            return false;
        };
        // Pane ids are per session: the counter must clear this session's ids, or the next split
        // would overwrite one of its live panes.
        self.next_pane_id = max_id + 1;
        self.window_manage.window_order = bg.window_order;
        self.panes = bg.panes;
        self.split_tree = bg.split_tree;
        self.z_stack = bg.z_stack;
        self.zoomed_pane = bg.zoomed_pane;
        self.window_manage.selected_windows = bg.selected_windows;
        self.layout_mode = bg.layout_mode;
        self.pane_chrome = bg.pane_chrome;
        if let Some(qt) = bg.quick_terminal {
            self.quick_terminal = qt;
        }
        self.window_manage.tray = bg.tray;
        self.window_manage.float_layer = bg.float_layer;
        self.config.history_session = name.to_string();
        self.config.active_layout_profile = name.to_string();
        self.activate_pane_state(bg.pane_state);
        true
    }

    /// Drains PTY output of parked sessions so their programs keep running instead of blocking
    /// on a full terminal buffer. Exited panes stay until their session is active again.
    pub(crate) fn poll_background_ptys(&mut self) {
        for bg in self.window_manage.background_sessions.values_mut() {
            for pane in bg.panes.values_mut() {
                pane.poll_pty_events();
            }
        }
    }

    /// Whether `<session_dir>/<name>.toml` exists.
    pub(crate) fn session_file_exists(&self, name: &str) -> bool {
        self.resolve_session_dir()
            .map(|d| d.join(format!("{name}.toml")).is_file())
            .unwrap_or(false)
    }

    /// `:session restore <name>` / `session.restore`: restoring the active session reloads its
    /// layout in place, keeping running windows (rebound by id, the rest parked); any other saved session is switched to like `:session switch`, so the outgoing
    /// session's programs keep running in the background instead of being dropped (#93).
    pub fn restore_session_keeping_programs(&mut self, name: &str) -> crate::error::Result<usize> {
        let target = crate::wm::layout_profile::sanitize_profile_name(name);
        let live = !self.panes.is_empty()
            && !target.is_empty()
            && target != crate::wm::layout_profile::sanitize_profile_name(&self.config.history_session)
            && (self.window_manage.background_sessions.contains_key(&target)
                || self.window_manage.pending_restore.contains_key(&target)
                || self.session_file_exists(&target));
        if live {
            return self
                .switch_to_session_preserving_panes(&target)
                .map_err(crate::error::BiltermError::Config);
        }
        self.restore_session_impl(name, true)
    }

    /// Switches to session `target`, keeping the outgoing session's panes alive in
    /// [`BackgroundSessionState`] (`SES-01`). A target that is not live is restored from its saved
    /// layout, or created; if that fails the outgoing session becomes active again.
    pub fn switch_to_session_preserving_panes(
        &mut self,
        target: &str,
    ) -> Result<usize, String> {
        let cur_session = self.config.history_session.clone();
        if cur_session == target {
            return Ok(self.panes.len());
        }
        let cur_profile = self.config.active_layout_profile.clone();
        let target_is_live = self
            .window_manage
            .background_sessions
            .get(target)
            .is_some_and(|bg| !bg.panes.is_empty());
        if !target_is_live {
            // A session built below restarts its pane ids: names, queued prompts and fleet
            // references of the outgoing panes must not carry over to it.
            // Queued prompts stay with the outgoing session, which is parked, not replaced.
            let prompts = std::mem::take(&mut self.prompt_queue);
            self.forget_all_pane_ids_before_replace();
            self.prompt_queue = prompts;
        }
        self.park_active_session();

        if self.activate_parked_session(target) {
            self.sync_history_config();
            self.reflow_default_viewport();
            self.drawer.invalidate_saved_sessions();
            return Ok(self.panes.len());
        }

        self.config.history_session = target.to_string();
        self.config.active_layout_profile = target.to_string();
        let built = if self.window_manage.pending_restore.contains_key(target) {
            Ok(self.restore_materialize(target))
        } else if self
            .resolve_session_dir()
            .map(|d| d.join(format!("{target}.toml")).is_file())
            .unwrap_or(false)
        {
            self.restore_session(target).map_err(|e| e.to_string())
        } else if self.layout_profiles_mem.contains_key(target) {
            self.switch_layout_profile(target).map_err(|e| e.to_string())
        } else {
            self.create_new_session(Some(target), false)
                .map(|_| 1)
                .map_err(|e| e.to_string())
        };
        if self.panes.is_empty() {
            // Nothing replaced the panes (unreadable or newer-format session file): bring the
            // outgoing session back rather than leave the workspace without a pane.
            self.activate_parked_session(&cur_session);
            self.config.active_layout_profile = cur_profile;
            self.reflow_default_viewport();
            self.drawer.invalidate_saved_sessions();
            return Err(built.err().unwrap_or_else(|| format!("session '{target}' has no panes")));
        }
        self.drawer.invalidate_saved_sessions();
        built
    }
}
