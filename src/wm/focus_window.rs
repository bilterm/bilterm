//! Focus window (`:window popout`, `Ctrl+F5`): lifts one window out of the layout, centred over the
//! others at about 70% of the workspace, and puts it back exactly where it was on the same key.
//!
//! It is an ordinary floated window while it is out (`float_layer.rs`), so dragging and resizing are
//! the float layer's own. This module only remembers where the window came from. One per session.

use ratatui::layout::Rect;
use serde::{Deserialize, Serialize};

use crate::pane::PaneId;
use crate::wm::z_stack::FloatingWindowGeometry;
use crate::wm::{WindowManager, WorkspaceLayoutMode};

/// Side length per mille of the workspace side; squared this is 70% of its area.
const SIDE_PER_MILLE: u32 = 837;

/// The popped-out window and what to restore when it goes back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FocusWindow {
    pub id: PaneId,
    /// Layout it was popped from. Tabbed shows one window at a time, so it is tiled meanwhile.
    pub layout_mode: WorkspaceLayoutMode,
    #[serde(default)]
    pub was_floated: bool,
    #[serde(default)]
    pub was_zoomed: bool,
    /// Its own position and size before, if it had one (Stacked or already floated).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub geometry: Option<FloatingWindowGeometry>,
}

/// The centred starting rectangle inside `area`.
pub fn focus_rect(area: Rect) -> Rect {
    let side = |v: u16| ((u32::from(v) * SIDE_PER_MILLE + 500) / 1000) as u16;
    let w = side(area.width).max(16).min(area.width);
    let h = side(area.height).max(5).min(area.height);
    Rect::new(area.x + (area.width - w) / 2, area.y + (area.height - h) / 2, w, h)
}

impl WindowManager {
    /// The window that is popped out in the active session. A record that no longer holds (the
    /// window was tiled again by a bulk operation or a layout load) does not count.
    pub fn focus_window(&self) -> Option<PaneId> {
        self.focus_window_record().map(|f| f.id)
    }

    fn focus_window_record(&self) -> Option<FocusWindow> {
        self.window_manage.float_layer.focus.filter(|f| {
            self.panes.contains_key(&f.id)
                && (f.layout_mode == WorkspaceLayoutMode::Stacked || self.is_floated(f.id) || self.is_minimized(f.id))
        })
    }

    /// Pops a window out, or puts it back. Without `on`, a popped-out window goes back whichever
    /// window has the keyboard, unless `window_id` names a different one.
    pub fn toggle_focus_window(&mut self, window_id: Option<PaneId>, on: Option<bool>) -> Result<String, String> {
        let out = self.focus_window();
        let back = on.map_or_else(|| out.is_some() && (window_id.is_none() || window_id == out), |v| !v);
        if back {
            return match out {
                Some(id) if window_id.is_none_or(|w| w == id) => self.put_focus_window_back(),
                _ => Err("No window is popped out".to_string()),
            };
        }
        let id = window_id.unwrap_or_else(|| self.active_pane_id());
        self.pop_window_out(id)
    }

    fn pop_window_out(&mut self, id: PaneId) -> Result<String, String> {
        if crate::ui::shell::effective_display_mode(&self.config) == crate::ui::design::DisplayMode::Zen {
            return Err("Zen already shows only the focused window".to_string());
        }
        match self.panes.get(&id) {
            None => return Err(format!("No window #{id}")),
            Some(p) if p.empty_placeholder => return Err("An empty session has no window to pop out".to_string()),
            Some(_) if self.is_minimized(id) => return Err(format!("Window #{id} is minimized")),
            Some(_) => {}
        }
        match self.focus_window() {
            Some(cur) if cur == id => {
                self.focus_and_raise(id);
                return Ok(format!("Window #{id} is already popped out"));
            }
            Some(_) => {
                self.put_focus_window_back()?;
            }
            None => {}
        }
        let record = FocusWindow {
            id,
            layout_mode: self.layout_mode,
            was_floated: self.is_floated(id),
            was_zoomed: self.zoomed_pane.is_some(),
            geometry: self.z_stack.geometries().get(&id).copied(),
        };
        self.zoomed_pane = None;
        if self.layout_mode == WorkspaceLayoutMode::Tabbed {
            self.layout_mode = WorkspaceLayoutMode::Tiled;
        }
        if self.layout_mode == WorkspaceLayoutMode::Tiled {
            self.float_window_quiet(id)?;
        }
        self.window_manage.float_layer.focus = Some(record);
        let (_, area) = self.current_workspace_area();
        self.z_stack.set_window_rect(id, focus_rect(area), area);
        Ok(self.finish_focus_change(id, format!("Window #{id} popped out; the same key puts it back")))
    }

    fn put_focus_window_back(&mut self) -> Result<String, String> {
        let Some(rec) = self.focus_window_record() else {
            return Err("No window is popped out".to_string());
        };
        let id = rec.id;
        if self.is_minimized(id) {
            self.tray_restore_window(id)?;
        }
        if !rec.was_floated {
            self.unfloat_window_quiet(id)?;
        }
        self.window_manage.float_layer.focus = None;
        self.z_stack.set_geometry(id, rec.geometry);
        self.restore_focus_layout(rec);
        if rec.was_zoomed {
            self.zoomed_pane = Some(id);
        }
        Ok(self.finish_focus_change(id, format!("Window #{id} is back in place")))
    }

    fn finish_focus_change(&mut self, id: PaneId, msg: String) -> String {
        self.focus_and_raise(id);
        self.reflow_default_viewport();
        self.maybe_autosave_layout();
        self.active_pane_mut().set_status_message(Some(msg.clone()));
        msg
    }

    /// Tabbed was switched to Tiled only for the focus window; a layout chosen since then stays.
    fn restore_focus_layout(&mut self, rec: FocusWindow) {
        if rec.layout_mode == WorkspaceLayoutMode::Tabbed && self.layout_mode == WorkspaceLayoutMode::Tiled {
            self.layout_mode = WorkspaceLayoutMode::Tabbed;
        }
    }

    /// `id` left the session or was unfloated by hand: it is no longer the focus window.
    pub(crate) fn focus_window_forget(&mut self, id: PaneId) {
        if let Some(rec) = self.window_manage.float_layer.focus.filter(|f| f.id == id) {
            self.window_manage.float_layer.focus = None;
            self.restore_focus_layout(rec);
        }
    }
}
