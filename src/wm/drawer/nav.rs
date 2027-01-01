//! Drawer navigation operations (`FLT-01`, Phase 50 D-04/D-05).
//!
//! Every user-triggerable drawer navigation (leader chord, colon command, RPC) lowers to
//! [`DrawerNavOp`] inside [`crate::action::Action::DrawerNav`] and runs through
//! [`WindowManager::apply_drawer_nav`]. Later Phase 50 plans extend the enum.

use super::{CommsIndicator, DrawerRow, DrawerRowKind, DrawerStyle};
use crate::action::Action;
use crate::pane::PaneId;
use crate::wm::{SessionNodeKind, SplitDirection, WindowManager};
use crate::wm::agent_state::AgentState;
use crate::wm::agents_window::NodeKey;
use crate::wm::layout_profile::{names_a_profile, sanitize_profile_name};

/// Ticks (about 16 ms each) a Working-pane close stays armed for confirmation.
const CLOSE_CONFIRM_TICKS: usize = 300;

/// Two `Enter` presses on the same session row within this window count as a double-tap (switch).
pub const ENTER_DOUBLE_TAP_WINDOW: std::time::Duration = std::time::Duration::from_millis(400);

/// One drawer navigation operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DrawerNavOp {
    /// Focus the next pane that needs attention (blocked, then errored, then done).
    NextAttention,
    /// Fold or unfold the selected session (a pane row folds its enclosing session).
    Fold,
    /// Unfold the selected session; on one that is already open, step onto its first child row
    /// (`Right`). Only a session row with children reacts.
    Unfold,
    /// Fold the selected open session; on a window row, or a session that cannot fold, move up to the
    /// enclosing session row (`Left`).
    FoldUp,
    /// Select the highlighted row (the keyboard twin of a click): a pane, window or session row is
    /// switched to and that pane gets the keyboard; the drawer stays open.
    Activate,
    /// `Enter`: on a session row, fold/unfold it, and a second `Enter` on the same row within
    /// [`ENTER_DOUBLE_TAP_WINDOW`] switches to it; any other row behaves like [`Self::Activate`].
    Enter,
    /// Raise the highlighted row's pane (or switch to its session) and keep the keyboard in the
    /// drawer, to look at it while browsing on (`Space`).
    Raise,
    /// Move the selection to the next row (wraps).
    Next,
    /// Move the selection to the previous row (wraps).
    Prev,
    /// Mouse pointer moved over row `Some(i)` (or off every row: `None`); only changes the hover highlight.
    Hover(Option<usize>),
    /// Cancel an in-progress row drag-and-drop (`Esc`); nothing was rearranged.
    DragCancel,
    /// Select a row by 0-based index (clamped); the operation a mouse click applies.
    Row(usize),
    /// Move the selection by `n` rows (clamped).
    Scroll(i16),
    /// Grow (`n > 0`) or shrink (`n < 0`) the drawer along its docking axis (clamped).
    Widen(i16),
    /// Create a new session and switch to it.
    NewSession,
    /// Split the focused pane into a new window.
    NewPane,
    /// Open the command prompt prefilled with `:drawer rename `.
    RenamePrompt,
    /// Rename the selected session.
    Rename(String),
    /// Close the selected pane.
    Close,
    /// Delete a session (the named one, else the selected session row): ends its programs and removes
    /// its saved layout. Asks to repeat the command within a few seconds before it acts.
    DeleteSession(Option<String>),
    /// End the selected (or named) session and keep its saved layout, confirmed by a repeat.
    EndSession(Option<String>),
    /// Unfold every workspace and session; the selection stays on the same row.
    ExpandAll,
    /// Fold every workspace and session down to workspace rows (on an already fully folded tree it
    /// unfolds everything again, so the key toggles); the selection moves to its workspace row.
    CollapseAll,
    /// Add a window to the selected session (or the named one) and focus it. With a pane row selected
    /// that pane is the split target.
    AddWindow(Option<String>),
    /// Split the selected pane in the given direction and focus the new pane.
    AddPane(SplitDirection),
    /// Open the right-click context menu at a screen cell (`None`: at the selected row).
    MenuOpen(Option<(u16, u16)>),
    /// Dismiss the context menu.
    MenuClose,
    /// Run entry `n` (0-based, see [`super::menu::NavigatorMenuEntry::ALL`]) on the selected row and
    /// close the menu.
    MenuPick(usize),
    /// Open the agent traffic window on the selected pane row's conversation (its comms glyph).
    OpenComms,
    /// Give (`true`) or take away (`false`) keyboard focus of the selected row's comms glyph.
    CommsFocus(bool),
}

/// Attention tiers in priority order.
const ATTENTION_TIERS: [AgentState; 3] = [AgentState::Blocked, AgentState::Errored, AgentState::Done];

impl WindowManager {
    /// Applies one drawer navigation op; returns `true` when it changed focus or state.
    pub fn apply_drawer_nav(&mut self, op: DrawerNavOp) -> bool {
        let changed = self.apply_drawer_nav_op(op);
        // Comms focus follows the selection: once the selection leaves its row the focus is dropped.
        if !self.navigator_comms_focused() {
            self.drawer.navigator.comms_focus = None;
        }
        changed
    }

    /// Ends (`delete == false`) or deletes a session from the drawer. The first request arms it and
    /// says so in the status bar; the same request again within [`CLOSE_CONFIRM_TICKS`] runs it. The
    /// armed state records the verb, so an armed end never confirms a delete, and the reverse.
    fn drawer_end_session(&mut self, name: Option<&str>, delete: bool) -> bool {
        let verb = if delete { "delete" } else { "end" };
        let target = match name {
            Some(n) if !names_a_profile(n) => {
                let msg = format!("'{n}' is not a session name");
                self.record_automation_error_msg(msg.clone());
                self.active_pane_mut().set_status_message(Some(msg));
                return true;
            }
            Some(n) => n.to_string(),
            None => {
                let rows = self.drawer_rows();
                match rows.get(self.drawer.selected_index).map(|r| &r.kind) {
                    Some(DrawerRowKind::SessionHeader(n)) => n.clone(),
                    _ => {
                        self.active_pane_mut()
                            .set_status_message(Some(format!("Select a session row to {verb} it")));
                        return true;
                    }
                }
            }
        };
        // The drawer never ends bilterm. Ending the active session needs a session to move to: a
        // saved one that was ended earlier in this run does not count (`session_end_candidates`).
        let active = sanitize_profile_name(&target) == sanitize_profile_name(&self.config.history_session);
        let why = if self.ordered_sessions_with_active().len() <= 1 {
            Some("is the only session")
        } else if active && self.session_end_candidates(&target).is_empty() {
            Some("has no other session to move to")
        } else {
            None
        };
        if let Some(why) = why {
            let done = if delete { "deleted" } else { "ended" };
            self.active_pane_mut()
                .set_status_message(Some(format!("'{target}' {why}: it is not {done} (:quit leaves bilterm)")));
            return true;
        }
        if !delete && !self.session_is_running(&target) {
            // Nothing to arm: the executor changes nothing and says "not running".
            self.drawer.session_armed = None;
            let _ = self.end_session_command(Some(&target), false);
            return true;
        }
        let tick = self.drawer.spinner_tick();
        let armed = self
            .drawer
            .session_armed
            .as_ref()
            .is_some_and(|(n, d, t)| *n == target && *d == delete && tick.wrapping_sub(*t) <= CLOSE_CONFIRM_TICKS);
        if !armed {
            self.drawer.session_armed = Some((target.clone(), delete, tick));
            self.active_pane_mut().set_status_message(Some(if delete {
                format!("Delete session '{target}' and its saved layout? Repeat the delete to confirm (any other key cancels)")
            } else {
                format!("End session '{target}'? The windows of session '{target}' will close and the saved layout stays. Repeat to confirm (any other key cancels)")
            }));
            return true;
        }
        self.drawer.session_armed = None;
        if self.end_session_command(Some(&target), delete) {
            // No session could take over after all (a saved layout failed to load): the executor
            // ended the last session and said "quitting", so bilterm quits as `:session kill` does.
            self.request_quit();
        }
        let len = self.drawer_rows().len();
        if self.drawer.selected_index >= len && len > 0 {
            self.drawer.selected_index = len - 1;
        }
        true
    }

    /// Drops a pending close, end or delete confirm. The key handler calls it for every key that
    /// does not lead to the repeat, so the "any other key cancels" in the prompt holds.
    pub fn drawer_cancel_confirms(&mut self) {
        self.drawer.close_armed = None;
        self.drawer.session_armed = None;
    }

    /// Navigator close (`x`, `Delete`, footer `x`, menu `Close`): a pane whose agent is `Working` is
    /// only closed by a second close on the same pane within [`CLOSE_CONFIRM_TICKS`]; the first one
    /// arms it and says so in the status bar (WR-06). Idle, done, blocked and errored panes close at once.
    fn drawer_nav_close(&mut self) -> bool {
        if !self.selected_windows().is_empty() {
            let res = self.window_manage_apply(&crate::wm::window_manage::WindowManageOp::Bulk(
                crate::wm::window_manage::BulkWindowOp::Close,
            ));
            if let Err(e) = res {
                self.active_pane_mut().set_status_message(Some(e));
            }
            return true;
        }
        let Some(id) = self.selected_drawer_pane_id() else {
            return self.drawer_close_selected_pane();
        };
        let tick = self.drawer.spinner_tick();
        let armed = self
            .drawer
            .close_armed
            .is_some_and(|(p, t)| p == id && tick.wrapping_sub(t) <= CLOSE_CONFIRM_TICKS);
        if self.agent_state(id) == Some(AgentState::Working) && !armed {
            self.drawer.close_armed = Some((id, tick));
            self.active_pane_mut().set_status_message(Some(format!(
                "Pane #{id} is Working: close again to confirm (any other key cancels)"
            )));
            return true;
        }
        self.drawer.close_armed = None;
        self.drawer_close_selected_pane()
    }

    fn apply_drawer_nav_op(&mut self, op: DrawerNavOp) -> bool {
        // Close confirmation (WR-06) survives only an immediate repeat (or the menu that leads
        // to it); any other navigation disarms it.
        if !matches!(
            op,
            DrawerNavOp::Close | DrawerNavOp::DeleteSession(_) | DrawerNavOp::EndSession(_) | DrawerNavOp::Hover(_) | DrawerNavOp::DragCancel | DrawerNavOp::MenuOpen(_) | DrawerNavOp::MenuClose | DrawerNavOp::MenuPick(_)
        ) {
            self.drawer.close_armed = None;
        }
        if !matches!(op, DrawerNavOp::DeleteSession(_) | DrawerNavOp::EndSession(_) | DrawerNavOp::Hover(_) | DrawerNavOp::MenuOpen(_) | DrawerNavOp::MenuClose | DrawerNavOp::MenuPick(_)) {
            self.drawer.session_armed = None;
        }
        match op {
            DrawerNavOp::NextAttention => self.jump_next_attention().is_some(),
            DrawerNavOp::Fold => self.fold_selected_navigator_row(),
            DrawerNavOp::Unfold => self.unfold_selected_navigator_row(),
            DrawerNavOp::FoldUp => self.fold_up_selected_navigator_row(),
            DrawerNavOp::Activate => {
                self.drawer_jump_to_selected();
                true
            }
            DrawerNavOp::Enter => self.drawer_nav_enter(),
            DrawerNavOp::Raise => {
                self.drawer_activate_selected(false);
                true
            }
            DrawerNavOp::Next => {
                self.drawer_select_next();
                true
            }
            DrawerNavOp::Prev => {
                self.drawer_select_prev();
                true
            }
            DrawerNavOp::DragCancel => self.drawer_drag_cancel(),
            DrawerNavOp::Hover(row) => {
                let changed = self.drawer.hover_row != row;
                self.drawer.hover_row = row;
                changed
            }
            DrawerNavOp::Row(i) => {
                let len = self.drawer_rows().len();
                self.drawer.selected_index = i.min(len.saturating_sub(1));
                self.on_drawer_selection_changed(false);
                len > 0
            }
            DrawerNavOp::Scroll(n) => {
                self.drawer_scroll_by(isize::from(n));
                true
            }
            DrawerNavOp::Widen(n) => {
                let cfg = &self.config.drawer;
                let cur = if cfg.edge.is_vertical() { cfg.effective_width_cols() } else { cfg.height_rows };
                self.resize_drawer(i32::from(cur).saturating_add(i32::from(n)).clamp(0, 1000) as u16);
                true
            }
            DrawerNavOp::NewSession => self.drawer_new_session(),
            DrawerNavOp::NewPane => self.drawer_new_pane(SplitDirection::Horizontal),
            DrawerNavOp::RenamePrompt => {
                if self.refuse_api_prompt_fill() {
                    return false;
                }
                self.release_keyboard();
                let prompt = self.active_pane_mut().prompt_mut();
                prompt.manual_raw_override = false;
                prompt.force_command_prompt = true;
                prompt.set_text(":drawer rename ");
                self.open_drawer_rename_dialog();
                true
            }
            DrawerNavOp::Rename(name) => self.drawer_rename_selected(&name),
            DrawerNavOp::Close => self.drawer_nav_close(),
            DrawerNavOp::DeleteSession(name) => self.drawer_end_session(name.as_deref(), true),
            DrawerNavOp::EndSession(name) => self.drawer_end_session(name.as_deref(), false),
            DrawerNavOp::ExpandAll => self.expand_all_navigator_rows(),
            DrawerNavOp::CollapseAll => self.collapse_all_navigator_rows(),
            DrawerNavOp::AddWindow(session) => self.drawer_add_in_selected(SplitDirection::Horizontal, session),
            DrawerNavOp::AddPane(dir) => self.drawer_add_in_selected(dir, None),
            op @ (DrawerNavOp::MenuOpen(_) | DrawerNavOp::MenuClose | DrawerNavOp::MenuPick(_)) => {
                self.apply_navigator_menu(op)
            }
            DrawerNavOp::OpenComms => self.drawer_open_comms(),
            DrawerNavOp::CommsFocus(on) => self.drawer_comms_focus(on),
        }
    }

    /// `Enter`: a session row unfolds/folds, a double-tap on it switches; other rows activate.
    fn drawer_nav_enter(&mut self) -> bool {
        let rows = self.drawer_rows();
        let Some(DrawerRowKind::SessionHeader(name)) = rows.get(self.drawer.selected_index).map(|r| r.kind.clone())
        else {
            self.drawer.last_enter = None;
            return self.drawer_jump_to_selected();
        };
        let now = self.drawer.now();
        let tapped = self.drawer.last_enter.take().is_some_and(|(n, at)| {
            n == name && now.saturating_sub(at) <= ENTER_DOUBLE_TAP_WINDOW
        });
        if tapped {
            self.drawer_jump_to_selected();
            return true;
        }
        self.drawer.last_enter = Some((name, now));
        // A session without windows cannot fold: the single tap then has nothing to toggle.
        self.fold_selected_navigator_row();
        true
    }

    /// Opens the traffic window on the selected pane row: a pairing focuses the edge and filters the
    /// conversation to the pair, a fan-out selects the pane and filters to it, a quiet pane just selects it.
    fn drawer_open_comms(&mut self) -> bool {
        let rows = self.drawer_rows();
        let Some(row) = rows.get(self.drawer.selected_index) else { return false };
        let DrawerRowKind::Pane(id) = row.kind else { return false };
        let pane_key = NodeKey::pane(id);
        match row.navigator.as_ref().and_then(|m| m.comms.clone()) {
            Some(CommsIndicator::Pair { partner_key, .. }) => self.open_agents_window_on_edge(&partner_key, &pane_key),
            Some(CommsIndicator::FanOut { .. }) => {
                self.open_agents_window(Some(id));
                self.apply_agent_filter(&pane_key);
            }
            None => self.open_agents_window(Some(id)),
        }
        self.drawer.navigator.comms_focus = None;
        true
    }

    /// Sets comms focus on the selected row when it shows a comms glyph, or clears it.
    fn drawer_comms_focus(&mut self, on: bool) -> bool {
        if !on {
            return self.drawer.navigator.comms_focus.take().is_some();
        }
        let sel = self.drawer.selected_index;
        let has = self.drawer_rows().get(sel).and_then(|r| r.navigator.as_ref()).is_some_and(|m| m.comms.is_some());
        self.drawer.navigator.comms_focus = has.then_some(sel);
        has
    }

    /// Splits the selected pane (or, on a session row, the top pane of that session) in `dir`.
    ///
    /// A pane row makes that pane the split target; a session other than the active one is switched to
    /// first, so the new window never lands in the session that merely holds the keyboard focus.
    fn drawer_add_in_selected(&mut self, dir: SplitDirection, session: Option<String>) -> bool {
        let pane = if session.is_none() { self.selected_drawer_pane_id() } else { None };
        let target = session.unwrap_or_else(|| self.selected_drawer_session_name());
        if target != self.config.history_session {
            let known = self.daemon_state.session_tree.node(&target).is_some() || self.list_sessions().contains(&target);
            if !known || self.switch_or_create_session(&target).is_err() {
                self.active_pane_mut().set_status_message(Some(format!("No such session '{target}'")));
                return false;
            }
        }
        if let Some(id) = pane {
            self.focus_and_raise(id);
        }
        self.drawer_new_pane(dir)
    }

    /// Session name the selected row belongs to (its own name, or the enclosing session of a pane row).
    pub(crate) fn selected_navigator_session(&self, rows: &[DrawerRow]) -> Option<String> {
        let sel = self.drawer.selected_index;
        match rows.get(sel)?.kind {
            DrawerRowKind::SessionHeader(ref name) => Some(name.clone()),
            DrawerRowKind::Pane(_) | DrawerRowKind::LayoutGroup(_) => rows[..sel].iter().rev().find_map(|r| match &r.kind {
                DrawerRowKind::SessionHeader(name) => Some(name.clone()),
                _ => None,
            }),
            _ => None,
        }
    }

    /// Name of the workspace (session-tree root) containing `session`.
    fn navigator_workspace_of(&self, session: &str) -> String {
        let tree = &self.daemon_state.session_tree;
        let mut cur = session;
        for _ in 0..16 {
            match tree.node(cur).and_then(|n| n.parent.as_deref()).filter(|p| tree.node(p).is_some()) {
                Some(parent) => cur = parent,
                None => break,
            }
        }
        cur.to_string()
    }

    /// Unfolds every workspace and session and keeps the selection on the same logical row.
    fn expand_all_navigator_rows(&mut self) -> bool {
        let anchor = self.drawer_rows().get(self.drawer.selected_index).map(|r| r.kind.clone());
        for node in &mut self.daemon_state.session_tree.nodes {
            node.collapsed = false;
        }
        let saved = self.drawer.cached_saved_sessions(|| self.list_sessions());
        self.drawer.saved_expanded.extend(saved);
        self.reselect_navigator_row(anchor.as_ref());
        true
    }

    /// Folds every workspace and session; a fully folded tree unfolds instead (toggle).
    fn collapse_all_navigator_rows(&mut self) -> bool {
        let rows = self.drawer_rows();
        let fully_collapsed =
            rows.iter().all(|r| r.navigator.as_ref().is_none_or(|m| !m.has_children || m.collapsed));
        if fully_collapsed {
            return self.expand_all_navigator_rows();
        }
        let root = self.selected_navigator_session(&rows).map(|s| self.navigator_workspace_of(&s));
        let active = self.config.history_session.clone();
        if self.daemon_state.session_tree.node(&active).is_none() {
            self.daemon_state.session_tree.upsert_session(&active, SessionNodeKind::Independent, None);
        }
        for node in &mut self.daemon_state.session_tree.nodes {
            node.collapsed = true;
        }
        self.drawer.saved_expanded.clear();
        self.reselect_navigator_row(root.map(DrawerRowKind::SessionHeader).as_ref());
        true
    }

    /// Selects the row of `kind` when it is still listed, else clamps the selection.
    fn reselect_navigator_row(&mut self, kind: Option<&DrawerRowKind>) {
        if let Some(pos) = kind.and_then(|k| self.drawer_rows().iter().position(|r| &r.kind == k)) {
            self.drawer.selected_index = pos;
        }
        self.clamp_drawer_selection();
    }

    /// Creates a new session, switches to it and selects its active pane (classic `N`).
    fn drawer_new_session(&mut self) -> bool {
        let Ok(name) = self.create_new_session(None, false) else { return false };
        self.sync_drawer_selection_to_active_pane();
        self.active_pane_mut().set_status_message(Some(format!("Created new session '{name}'")));
        true
    }

    /// Splits the focused pane in `dir` and selects the new pane (classic `n`).
    fn drawer_new_pane(&mut self, dir: SplitDirection) -> bool {
        let Ok(id) = self.split_focused(dir) else { return false };
        self.sync_drawer_selection_to_active_pane();
        let kind = if dir == SplitDirection::Vertical { "vertical window" } else { "window" };
        self.active_pane_mut().set_status_message(Some(format!("Created new {kind} #{id}")));
        true
    }

    /// Renames the selected window (when a pane row is selected) or session (`:drawer rename <name>`).
    fn drawer_rename_selected(&mut self, name: &str) -> bool {
        self.window_manage.rename_dialog = None;
        self.window_manage.inline_rename = None;
        let trimmed = name.trim();
        if trimmed.is_empty() || trimmed.chars().any(char::is_whitespace) {
            self.active_pane_mut().set_status_message(Some("Usage: :drawer rename <name>".to_string()));
            return false;
        }
        let rows = self.drawer_rows();
        if let Some(DrawerRow {
            kind: DrawerRowKind::Pane(pane_id),
            ..
        }) = rows.get(self.drawer.selected_index)
        {
            let session = self.selected_navigator_session(&rows);
            return match self.rename_window_in_session(Some(*pane_id), session.as_deref(), trimmed) {
                Ok(msg) => {
                    self.active_pane_mut().set_status_message(Some(msg));
                    true
                }
                Err(err) => {
                    self.record_automation_error(err.clone());
                    self.active_pane_mut().set_status_message(Some(err));
                    false
                }
            };
        }
        let target = self.selected_drawer_session_name();
        self.apply(Action::SessionTreeCommand(format!("rename {target} {trimmed}"))).is_ok()
    }

    /// Folds or unfolds one session row: a saved-only session toggles its drawer-only flag, any
    /// other one its session-tree node (created first when the active session has none yet).
    fn toggle_navigator_fold(&mut self, name: &str) {
        if self.is_saved_only_session(name) {
            let open = !self.drawer.saved_expanded.remove(name);
            if open {
                self.drawer.saved_expanded.insert(name.to_string());
            }
            if let Some(node) = self.daemon_state.session_tree.node_mut(name) {
                node.collapsed = !open;
            }
            return;
        }
        if self.daemon_state.session_tree.node(name).is_none() {
            self.daemon_state.session_tree.upsert_session(name, SessionNodeKind::Independent, None);
        }
        self.daemon_state.session_tree.toggle_fold(name);
    }

    /// Folds the selected session row; a pane (or other nested) row folds its enclosing session row and
    /// moves the selection onto it. Returns `false` when the selection has nothing to fold.
    fn fold_selected_navigator_row(&mut self) -> bool {
        let rows = self.drawer_rows();
        let Some(sel) = Some(self.drawer.selected_index).filter(|&i| i < rows.len()) else {
            return false;
        };
        let target = match rows[sel].kind {
            DrawerRowKind::SessionHeader(_) => Some(sel),
            DrawerRowKind::Pane(_) | DrawerRowKind::LayoutGroup(_) | DrawerRowKind::SavedWindow { .. } => {
                let depth = rows[sel].navigator.as_ref().map_or(0, |m| m.depth);
                (0..sel).rev().find(|&i| {
                    matches!(rows[i].kind, DrawerRowKind::SessionHeader(_))
                        && rows[i].navigator.as_ref().is_some_and(|m| m.depth < depth)
                })
            }
            _ => None,
        };
        let Some(idx) = target else { return false };
        let DrawerRowKind::SessionHeader(name) = rows[idx].kind.clone() else { return false };
        if rows[idx].navigator.as_ref().is_some_and(|m| !m.has_children) {
            return false;
        }
        self.toggle_navigator_fold(&name);
        self.drawer.selected_index = idx;
        self.clamp_drawer_selection();
        true
    }

    /// `Right` on a session row: unfolds it, or (already open) selects its first child row.
    fn unfold_selected_navigator_row(&mut self) -> bool {
        let rows = self.drawer_rows();
        let sel = self.drawer.selected_index;
        let Some(DrawerRow { kind: DrawerRowKind::SessionHeader(name), navigator: Some(meta), .. }) = rows.get(sel) else {
            return false;
        };
        if !meta.has_children {
            return false;
        }
        if meta.collapsed {
            let name = name.clone();
            self.toggle_navigator_fold(&name);
            self.clamp_drawer_selection();
            return true;
        }
        if rows.get(sel + 1).and_then(|r| r.navigator.as_ref()).is_some_and(|m| m.depth > meta.depth) {
            self.drawer.selected_index = sel + 1;
            self.on_drawer_selection_changed(true);
            return true;
        }
        false
    }

    /// `Left`: folds an open session row; on a window row (or a session that cannot fold) selects the
    /// enclosing session row.
    fn fold_up_selected_navigator_row(&mut self) -> bool {
        let rows = self.drawer_rows();
        let sel = self.drawer.selected_index;
        let Some(row) = rows.get(sel) else { return false };
        let depth = row.navigator.as_ref().map_or(0, |m| m.depth);
        if matches!(row.kind, DrawerRowKind::SessionHeader(_))
            && row.navigator.as_ref().is_some_and(|m| m.has_children && !m.collapsed)
        {
            return self.fold_selected_navigator_row();
        }
        let parent = (0..sel).rev().find(|&i| {
            matches!(rows[i].kind, DrawerRowKind::SessionHeader(_))
                && rows[i].navigator.as_ref().is_some_and(|m| m.depth < depth)
        });
        let Some(idx) = parent else { return false };
        self.drawer.selected_index = idx;
        self.on_drawer_selection_changed(true);
        true
    }

    /// Keeps `selected_index` inside the current row list.
    pub(crate) fn clamp_drawer_selection(&mut self) {
        let len = self.drawer_rows().len();
        if self.drawer.selected_index >= len {
            self.drawer.selected_index = len.saturating_sub(1);
        }
    }

    /// Focuses the next pane needing attention and returns its id (`None` plus a status message
    /// when no pane needs attention).
    ///
    /// Picks the highest non-empty tier (Blocked > Errored > Done) in the active session; inside
    /// the tier the search cycles in [`WindowManager::ordered_pane_ids`] order starting after the
    /// active pane and wraps. Falls back to any active-session pane with unread mail/bell/prompt
    /// (`pane_needs_attention`), and finally to any parked background session needing attention.
    pub fn jump_next_attention(&mut self) -> Option<PaneId> {
        let ids = self.ordered_pane_ids();
        let active = self.active_pane_id();
        let start = ids.iter().position(|&id| id == active).map_or(0, |i| i + 1);
        let target = ATTENTION_TIERS.iter().find_map(|&tier| {
            (0..ids.len())
                .map(|off| ids[(start + off) % ids.len()])
                .find(|&id| self.agent_state(id) == Some(tier))
                .map(|id| (id, tier.as_str()))
        }).or_else(|| {
            (0..ids.len())
                .map(|off| ids[(start + off) % ids.len()])
                .find(|&id| id != active && self.pane_needs_attention(id))
                .map(|id| (id, "attention"))
        });
        if let Some((id, label)) = target {
            self.focus_and_raise(id);
            self.sync_drawer_selection_to_active_pane();
            self.active_pane_mut().set_status_message(Some(format!("Attention: #{id} {label}")));
            return Some(id);
        }
        let bg_target = self
            .window_manage
            .background_sessions
            .iter()
            .find_map(|(name, bg)| {
                bg.ordered_window_ids()
                    .into_iter()
                    .find(|id| bg.panes.get(id).is_some_and(Self::background_pane_needs_attention))
                    .map(|id| (name.clone(), id))
            });
        if let Some((sess_name, id)) = bg_target
            && self.switch_or_create_session(&sess_name).is_ok()
        {
            self.focus_and_raise(id);
            self.sync_drawer_selection_to_active_pane();
            self.active_pane_mut()
                .set_status_message(Some(format!("Attention: session '{sess_name}' #{id}")));
            return Some(id);
        }
        self.active_pane_mut().set_status_message(Some("No pane needs attention".to_string()));
        None
    }

    /// Sets the lines per drawer row for the active style (`drawer.row_lines` in Navigator,
    /// `drawer.classic_row_lines` in Classic): `1` is the compact single-line layout, anything else `2`.
    pub fn set_drawer_row_lines(&mut self, lines: u8) -> u8 {
        let lines = if lines == 1 { 1 } else { 2 };
        let msg = match self.config.drawer.style {
            DrawerStyle::Navigator => {
                self.config.drawer.row_lines = lines;
                format!("Drawer rows: {lines} (navigator style)")
            }
            DrawerStyle::Classic => {
                self.config.drawer.classic_row_lines = lines;
                if self.config.drawer.edge.is_vertical() {
                    format!("Drawer rows: {lines} (classic style)")
                } else {
                    format!(
                        "Drawer rows: {lines} (classic style) - horizontal drawers show one line"
                    )
                }
            }
        };
        self.active_pane_mut().set_status_message(Some(msg));
        lines
    }

    /// Sets (`Some`) or toggles (`None`) the drawer style, reflows the workspace and returns the new style.
    pub fn set_drawer_style(&mut self, style: Option<DrawerStyle>) -> DrawerStyle {
        let new = style.unwrap_or_else(|| self.config.drawer.style.toggle());
        self.config.drawer.style = new;
        let len = self.drawer_rows().len();
        if self.drawer.selected_index >= len {
            self.drawer.selected_index = len.saturating_sub(1);
        }
        self.reflow_default_viewport();
        self.active_pane_mut().set_status_message(Some(format!("Drawer style: {}", new.label())));
        new
    }
}
