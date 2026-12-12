//! Click on a pane's restore chip (`⏸ parked`, `⏳ #3 queued`, `✖ failed`, ...) launches the pane.
//!
//! The chip is drawn on the top border by `ui::pane_frame` and shares `restore_chip_span` with this
//! hit test. The gesture lowers to `Action::RestoreNow(Some(pane))`, the same action as
//! `:restore now <pane>`, the `session.restore.now` RPC and the MCP tool.

use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use crate::action::Action;
use crate::wm::WindowManager;

/// Pane whose restore chip is under the pointer at `(col, row)`, if any.
pub fn chip_pane_at(wm: &WindowManager, workspace: Rect, col: u16, row: u16) -> Option<crate::pane::PaneId> {
    if !wm.is_framed() {
        return None;
    }
    let glyphs = wm.config().glyph_set();
    // Topmost frame under the pointer decides; panes covered by it never get the click.
    let (id, outer) = wm
        .compute_workspace_rects(workspace)
        .into_iter()
        .rev()
        .find(|(_, r)| col >= r.x && col < r.x + r.width && row >= r.y && row < r.y + r.height)?;
    if row != outer.y || !wm.restore_launchable(id) {
        return None;
    }
    let label = wm.restore_tile_label(id)?;
    let (start, end) = crate::ui::pane_frame::restore_chip_span(outer, &label, &glyphs)?;
    (col >= start && col < end).then_some(id)
}

/// Handles a left press on a restore chip. Returns `true` when the event was consumed.
pub fn handle_restore_chip_click(wm: &mut WindowManager, mouse: MouseEvent, workspace: Rect) -> bool {
    if !matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left)) {
        return false;
    }
    let Some(id) = chip_pane_at(wm, workspace, mouse.column, mouse.row) else { return false };
    let _ = wm.apply(Action::RestoreNow(Some(id)));
    true
}
