//! Host-side compositor (thin-client plan PR 1): renders the whole workspace (panes, chrome,
//! drawer, modals, HUD, zoom) to a cell frame with the same `ui::renderer` the in-process TUI
//! uses, so a thin client only blits cells. Pure with respect to the workspace (`&self`): resize
//! the panes first ([`WindowManager::compose_frame`] does) and call it only when something changed.

use ratatui::buffer::{Buffer, Cell};
use ratatui::layout::Rect;
use ratatui::widgets::Widget;

use super::host_view::HostView;
use super::WindowManager;
use crate::ui::WorkspaceWidget;

/// Hard cap on a composed viewport (matches the attach resize clamp, 500x200).
pub const MAX_COMPOSE_COLS: u16 = 500;
pub const MAX_COMPOSE_ROWS: u16 = 200;

/// Which client surface a composed frame is for (one compose per distinct kind per tick).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ComposeSurface {
    Tui,
    Gui,
}

/// Where the focused pane wants the host-terminal cursor. Reserved: the TUI paints a software
/// caret into `cells` (the hardware cursor stays hidden), so this is `None` today.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ComposedCursor {
    pub col: u16,
    pub row: u16,
    pub visible: bool,
}

/// One composed screen: `cols * rows` cells in row-major order, plus cursor and window title.
#[derive(Clone, Debug)]
pub struct ComposedFrame {
    pub cols: u16,
    pub rows: u16,
    pub cells: Vec<Cell>,
    pub cursor: Option<ComposedCursor>,
    pub title: String,
}

impl ComposedFrame {
    /// The cell at `(col, row)`, `None` outside the frame.
    pub fn cell(&self, col: u16, row: u16) -> Option<&Cell> {
        (col < self.cols && row < self.rows).then(|| &self.cells[usize::from(row) * usize::from(self.cols) + usize::from(col)])
    }

    /// Rebuilds a ratatui `Buffer` (tests, parity checks, diffing against a direct render).
    pub fn to_buffer(&self) -> Buffer {
        let mut buf = Buffer::empty(Rect::new(0, 0, self.cols, self.rows));
        buf.content.clone_from(&self.cells);
        buf
    }
}

impl HostView<'_> {
    /// Composes the workspace at `cols` x `rows` (clamped to 1..=500 x 1..=200). Does not resize
    /// panes: use [`WindowManager::compose_frame`] when the viewport may have changed.
    pub fn compose(&self, cols: u16, rows: u16) -> ComposedFrame {
        self.compose_for(cols, rows, ComposeSurface::Tui)
    }

    /// Composes the variant for one client surface kind (thin-client 11c): a TUI frame has its
    /// Private Use Area glyphs sanitized for the client's terminal font and the `[TUI]` badge; a
    /// GUI frame keeps PUA glyphs (the GUI canvas draws them) and shows `[GUI]`.
    pub fn compose_for(&self, cols: u16, rows: u16, surface: ComposeSurface) -> ComposedFrame {
        let cols = cols.clamp(1, MAX_COMPOSE_COLS);
        let rows = rows.clamp(1, MAX_COMPOSE_ROWS);
        let area = Rect::new(0, 0, cols, rows);
        let mut buf = Buffer::empty(area);
        let gui = surface == ComposeSurface::Gui;
        WorkspaceWidget::new(self.wm).with_gui_badge(gui).render(area, &mut buf);
        if !gui {
            crate::ui::gui_font::geometric::sanitize_tui_pua_buffer(&mut buf, self.wm.config().glyphs);
        }
        let pane_title = self.wm.active_pane().title().trim();
        let title = if pane_title.is_empty() { "bilterm".to_string() } else { format!("{pane_title} - bilterm") };
        ComposedFrame { cols, rows, cells: buf.content, cursor: None, title }
    }
}

impl WindowManager {
    /// Host entry point: pin cell-grid geometry, size every pane for `cols` x `rows`, compose.
    pub fn compose_frame(&mut self, cols: u16, rows: u16) -> crate::error::Result<ComposedFrame> {
        let cols = cols.clamp(1, MAX_COMPOSE_COLS);
        let rows = rows.clamp(1, MAX_COMPOSE_ROWS);
        self.set_tui_cell_grid_mode(true);
        self.resize_all(Rect::new(0, 0, cols, rows))?;
        Ok(self.host_view().compose(cols, rows))
    }
}

#[path = "host_compose_scoped.rs"]
mod scoped;
