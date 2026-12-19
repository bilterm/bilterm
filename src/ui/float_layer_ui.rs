//! Float-layer UI helpers (`BW2`, `milestone-browser-window.md` 3.3).
//!
//! Keeps floated windows strictly above tiled windows during `WorkspaceWidget::render`, preserving
//! ascending `float_layer.order` (topmost last) while letting the active tiled pane still sort last
//! among tiled peers.

use ratatui::layout::Rect;

use crate::pane::PaneId;
use crate::wm::{WindowManager, WorkspaceLayoutMode};

/// Orders `rects` in ascending painter's order (bottommost first, topmost last):
/// tiled panes first (active tiled pane last among tiles), then floated panes in `float_order`.
pub fn order_workspace_rects(
    wm: &WindowManager,
    rects: &mut [(PaneId, Rect)],
    qt_visible: bool,
    top_workspace_id: Option<PaneId>,
) {
    if wm.layout_mode() != WorkspaceLayoutMode::Tiled {
        return;
    }
    let float_order = wm.float_order();
    rects.sort_by_key(|(id, _)| {
        if let Some(pos) = float_order.iter().position(|&p| p == *id) {
            (1u8, pos)
        } else {
            let is_top_tiled = usize::from(!qt_visible && top_workspace_id == Some(*id));
            (0u8, is_top_tiled)
        }
    });
}
