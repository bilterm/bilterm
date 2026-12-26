//! Drag and drop of drawer rows (M4 of `docs/plans/drawer-session-model.md`).
//!
//! The pointer gesture only records a source row and the row under the pointer (the drop indicator);
//! nothing is rearranged while dragging. A release over a row lowers to the very Actions the keyboard,
//! colon, RPC and MCP use (`WindowManageOp::Reorder`/`Move`, `SessionManageOp::MoveOrder`) through
//! `WindowManager::apply`. `Esc` (`DrawerNavOp::DragCancel`) or a release outside the rows cancels.

use crate::action::Action;
use crate::pane::PaneId;
use crate::wm::WindowManager;
use crate::wm::drawer::{DrawerRow, DrawerRowKind, RowDrag, WorkspaceDrawer};
use crate::wm::window_manage::{SessionManageOp, WindowManageOp};

/// Feedback for the drawer row under a drag: what a release does, or why it does nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DropHint {
    pub ok: bool,
    pub text: String,
}

/// Why the quick terminal row cannot be dragged into another session.
pub const QUICK_TERMINAL_REFUSAL: &str = "the quick terminal belongs to its session";

impl WorkspaceDrawer {
    /// Row to draw the drop indicator on, only while a drag is in progress.
    pub fn drop_target_row(&self) -> Option<usize> {
        self.row_drag.as_ref().filter(|d| d.active).and_then(|d| d.target)
    }
}

/// Session header the row at `idx` belongs to (itself when it is a header).
fn session_of_row(rows: &[DrawerRow], idx: usize) -> Option<String> {
    rows.get(..=idx)?.iter().rev().find_map(|r| match &r.kind {
        DrawerRowKind::SessionHeader(s) => Some(s.clone()),
        _ => None,
    })
}

impl WindowManager {
    /// `true` while a row drag is in progress (past the press, pointer left the source row).
    pub fn drawer_drag_active(&self) -> bool {
        self.drawer.row_drag.as_ref().is_some_and(|d| d.active)
    }

    /// Records a press on drawer row `row`, keeping the session it belongs to.
    pub fn drawer_drag_begin_row(&mut self, row: usize) {
        let rows = self.drawer_rows();
        let Some(source) = rows.get(row).map(|r| r.kind.clone()) else { return };
        self.drawer_drag_begin(source);
        if let (Some(d), Some(session)) = (self.drawer.row_drag.as_mut(), session_of_row(&rows, row)) {
            d.session = session;
        }
        if let Some((DrawerRowKind::Pane(id), session)) =
            self.drawer.row_drag.as_ref().map(|d| (d.source.clone(), d.session.clone()))
        {
            let generation = self.window_generation(&session, id);
            if let Some(d) = self.drawer.row_drag.as_mut() {
                d.generation = generation;
            }
        }
    }

    /// Program identity of window `id` of the running session `session`.
    pub(crate) fn window_generation(&self, session: &str, id: PaneId) -> Option<u64> {
        let pane = if session == self.config.history_session {
            self.panes.get(&id)
        } else {
            self.window_manage.background_sessions.get(session)?.panes.get(&id)
        };
        pane.map(|p| p.spawn_generation())
    }

    /// Records a press on a draggable row (session header or window) of the active session;
    /// nothing is active yet.
    pub fn drawer_drag_begin(&mut self, source: DrawerRowKind) {
        // The quick terminal is recorded too, only so a drag attempt can say why it will not move.
        self.drawer.row_drag = matches!(
            source,
            DrawerRowKind::Pane(_) | DrawerRowKind::SessionHeader(_) | DrawerRowKind::QuickTerminal
        )
        .then(|| RowDrag {
            source,
            session: self.config.history_session.clone(),
            active: false,
            target: None,
            press: None,
            generation: None,
        });
    }

    /// Pointer over row `target` (or none). Returns `true` when the indicator changed.
    pub fn drawer_drag_update(&mut self, target: Option<usize>) -> bool {
        let rows = self.drawer_rows();
        let Some(d) = self.drawer.row_drag.as_mut() else { return false };
        let on_source = target.is_some_and(|t| {
            rows.get(t).is_some_and(|r| r.kind == d.source)
                && (!matches!(d.source, DrawerRowKind::Pane(_))
                    || session_of_row(&rows, t).as_ref() == Some(&d.session))
        });
        let was = (d.active, d.target);
        let mut refused = None;
        if !d.active && target.is_some() && !on_source {
            d.active = true;
            refused = match d.source {
                DrawerRowKind::QuickTerminal => Some(QUICK_TERMINAL_REFUSAL.to_string()),
                _ => None,
            };
        }
        d.target = target;
        let changed = was != (d.active, d.target);
        if let Some(text) = refused {
            self.active_pane_mut().set_status_toast(text, 3000);
        }
        changed
    }

    /// Source and drawer row under the pointer of the drag in progress (row drag, else window zone drag).
    fn drawer_drag_point(&self) -> Option<(DrawerRowKind, String, usize)> {
        if let Some(d) = self.drawer.row_drag.as_ref().filter(|d| d.active) {
            return Some((d.source.clone(), d.session.clone(), d.target?));
        }
        let (pane, row) = self.window_drag_drawer_row()?;
        Some((DrawerRowKind::Pane(pane), self.config.history_session.clone(), row))
    }

    /// What a release of `source` over drawer row `row` would do, as a label for the user.
    pub(crate) fn drop_hint_for(&self, source: &DrawerRowKind, row: usize) -> Option<DropHint> {
        self.drop_hint_from(source, &self.config.history_session, row)
    }

    fn drop_hint_from(&self, source: &DrawerRowKind, from: &str, row: usize) -> Option<DropHint> {
        let rows = self.drawer_rows();
        let tsess = session_of_row(&rows, row)?;
        let ssess = match source {
            DrawerRowKind::Pane(_) => Some(from.to_string()),
            _ => rows.iter().position(|r| r.kind == *source).and_then(|i| session_of_row(&rows, i)),
        };
        Some(match self.drawer_drop_action_from(source, from, row) {
            Some(Action::WindowManage(WindowManageOp::Move { target_session, .. })) => {
                DropHint { ok: true, text: format!("Drop to move into {target_session}") }
            }
            Some(_) => DropHint { ok: true, text: "Drop to reorder here".to_string() },
            None if ssess.as_deref() == Some(tsess.as_str()) => {
                DropHint { ok: false, text: format!("Already in {tsess}") }
            }
            None => DropHint { ok: false, text: "No drop here".to_string() },
        })
    }

    /// Drop feedback for drawer row `row` while a drag is over it (`None` for every other row or no drag).
    pub fn drawer_drop_hint(&self, row: usize) -> Option<DropHint> {
        let (source, from, target) = self.drawer_drag_point()?;
        (target == row).then(|| self.drop_hint_from(&source, &from, row)).flatten()
    }

    /// `(valid_row, invalid_row)` the drag currently hovers, for the row highlight.
    pub fn drawer_drop_marks(&self) -> (Option<usize>, Option<usize>) {
        let Some((_, _, row)) = self.drawer_drag_point() else { return (None, None) };
        match self.drawer_drop_hint(row) {
            Some(h) if h.ok => (Some(row), None),
            Some(_) => (None, Some(row)),
            None => (None, None),
        }
    }

    /// Drops the drag state without doing anything. `true` when a drag was in progress.
    /// Also cancels a window drag-and-drop in progress (`Esc` for both gestures).
    pub fn drawer_drag_cancel(&mut self) -> bool {
        let win = self.window_drag_cancel();
        if win {
            self.set_wm_mouse_drag(None);
        }
        self.drawer.row_drag.take().is_some_and(|d| d.active) || win
    }

    /// The Action a drop of `source` (from the active session) onto row `target` lowers to.
    pub fn drawer_drop_action(&self, source: &DrawerRowKind, target: usize) -> Option<Action> {
        self.drawer_drop_action_from(source, &self.config.history_session, target)
    }

    /// The Action a drop of `source` (belonging to `from` session) onto row `target` lowers to (`DW2`).
    pub fn drawer_drop_action_from(&self, source: &DrawerRowKind, from: &str, target: usize) -> Option<Action> {
        let rows = self.drawer_rows();
        let tsess = session_of_row(&rows, target)?;
        match source {
            DrawerRowKind::Pane(id) => {
                let active = self.config.history_session.trim();
                if tsess != from {
                    return Some(Action::WindowManage(WindowManageOp::Move {
                        window_id: Some(*id),
                        from_session: (from != active).then(|| from.to_string()),
                        target_session: tsess,
                        switch: false,
                    }));
                }
                if from != active {
                    return None;
                }
                let DrawerRowKind::Pane(other) = rows.get(target)?.kind else { return None };
                if other == *id {
                    return None;
                }
                let panes: Vec<PaneId> = rows
                    .iter()
                    .enumerate()
                    .filter(|(i, r)| matches!(r.kind, DrawerRowKind::Pane(_)) && session_of_row(&rows, *i).as_deref() == Some(active))
                    .filter_map(|(_, r)| if let DrawerRowKind::Pane(p) = r.kind { Some(p) } else { None })
                    .collect();
                let n = panes.iter().position(|&p| p == other)? + 1;
                Some(Action::WindowManage(WindowManageOp::Reorder { window_id: Some(*id), to: n.to_string() }))
            }
            DrawerRowKind::SessionHeader(name) => {
                if &tsess == name {
                    return None;
                }
                let order = self.ordered_sessions_with_active();
                let n = order.iter().position(|s| *s == tsess)? + 1;
                Some(Action::SessionManage(SessionManageOp::MoveOrder {
                    name: Some(name.clone()),
                    target_pos: n.to_string(),
                }))
            }
            _ => None,
        }
    }

    /// Ends the gesture on release: applies the drop when there is one, keeps the selection on the moved row.
    /// `true` when a drag was in progress (the event is consumed).
    pub fn drawer_drag_drop(&mut self) -> bool {
        let Some(d) = self.drawer.row_drag.take() else { return false };
        if !d.active {
            return false;
        }
        if let DrawerRowKind::Pane(id) = d.source
            && d.generation.is_some()
            && self.window_generation(&d.session, id) != d.generation
        {
            self.active_pane_mut().set_status_toast(format!("Window #{id} is gone; nothing was moved"), 3000);
            return true;
        }
        if let Some(action) = d.target.and_then(|t| self.drawer_drop_action_from(&d.source, &d.session, t)) {
            let landed = match &action {
                Action::WindowManage(WindowManageOp::Move { target_session, .. }) => target_session.clone(),
                _ => d.session.clone(),
            };
            let _ = self.apply(action);
            let rows = self.drawer_rows();
            let same_row = |i: usize| {
                rows[i].kind == d.source
                    && (!matches!(d.source, DrawerRowKind::Pane(_))
                        || session_of_row(&rows, i).as_ref() == Some(&landed))
            };
            if let Some(pos) = (0..rows.len()).find(|&i| same_row(i)) {
                self.drawer.selected_index = pos;
            }
        }
        true
    }
}

#[cfg(test)]
#[path = "drag_tests.rs"]
mod tests;
