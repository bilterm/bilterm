//! Per-window float layer over a tiled session (`BW2`, `milestone-browser-window.md` 3.3).
//!
//! A floated window leaves the `SplitTree` (remembering its `LeafSlot` for `:window unfloat`) and
//! renders above all tiled windows in ascending `float_layer.order`, reusing `ZStack::geometries`
//! (`FloatingWindowGeometry`) for its custom position and size.

use std::collections::BTreeMap;

use ratatui::layout::Rect;
use serde::{Deserialize, Serialize};

use crate::pane::PaneId;
use crate::wm::split_tree::SplitTree;
use crate::wm::tray::slot::{self, LeafSlot};
use crate::wm::{WindowManager, WorkspaceLayoutMode};

/// Per-session float layer state: ordered floated panes (bottommost first, topmost last) plus
/// each pane's remembered tiled position so `:window unfloat` puts it back where it came from.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FloatLayer {
    pub order: Vec<PaneId>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub slots: BTreeMap<PaneId, Option<LeafSlot>>,
    /// The window popped out by `:window popout`, and where it goes back to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus: Option<super::focus_window::FocusWindow>,
}

impl FloatLayer {
    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    pub fn contains(&self, id: PaneId) -> bool {
        self.order.contains(&id)
    }

    pub fn push(&mut self, id: PaneId, slot: Option<LeafSlot>) {
        if !self.order.contains(&id) {
            self.order.push(id);
        }
        self.slots.insert(id, slot);
    }

    pub fn raise(&mut self, id: PaneId) -> bool {
        let Some(pos) = self.order.iter().position(|&p| p == id) else {
            return false;
        };
        if pos + 1 == self.order.len() {
            return false;
        }
        self.order.remove(pos);
        self.order.push(id);
        true
    }

    pub fn remove(&mut self, id: PaneId) -> Option<LeafSlot> {
        self.order.retain(|&p| p != id);
        self.slots.remove(&id).flatten()
    }

    pub fn clear(&mut self) {
        self.order.clear();
        self.slots.clear();
        self.focus = None;
    }
}

impl WindowManager {
    /// `true` when `id` is currently floated in this session's per-window float layer.
    pub fn is_floated(&self, id: PaneId) -> bool {
        self.window_manage.float_layer.contains(id)
    }

    /// `true` when at least one window in the active session is in the float layer.
    pub fn has_any_floated(&self) -> bool {
        !self.window_manage.float_layer.is_empty()
    }

    /// Floated window ids in ascending render order (topmost last).
    pub fn float_order(&self) -> &[PaneId] {
        &self.window_manage.float_layer.order
    }

    /// Computes rectangles for every floated window inside `area` in ascending z-order.
    pub fn compute_float_rects(&self, area: Rect) -> Vec<(PaneId, Rect)> {
        let order = &self.window_manage.float_layer.order;
        if order.is_empty() || area.width == 0 || area.height == 0 {
            return Vec::new();
        }
        let default_w = ((area.width * 3) / 4).max(20).min(area.width);
        let default_h = ((area.height * 3) / 4).max(6).min(area.height);
        let base_x = area.width.saturating_sub(default_w) / 2;
        let base_y = area.height.saturating_sub(default_h) / 2;
        let step_x = (area.width / 12).clamp(1, 3);
        let step_y = (area.height / 12).clamp(1, 2);
        let min_w = 16.min(area.width.max(1));
        let min_h = 5.min(area.height.max(1));
        let geoms = self.z_stack.geometries();

        order
            .iter()
            .enumerate()
            .filter(|(_, id)| self.panes.contains_key(id) && !self.is_minimized(**id))
            .map(|(idx, &id)| {
                let geom = geoms.get(&id).copied().unwrap_or_default();
                let w = geom.width.unwrap_or(default_w).clamp(min_w, area.width.max(1));
                let h = if geom.minimized {
                    3.min(area.height.max(1))
                } else {
                    geom.height.unwrap_or(default_h).clamp(min_h, area.height.max(1))
                };
                let def_rel_x = base_x.saturating_add((idx as u16) * step_x);
                let def_rel_y = base_y.saturating_add((idx as u16) * step_y);
                let rel_x = geom.x_offset.unwrap_or(def_rel_x).min(area.width.saturating_sub(w));
                let rel_y = geom.y_offset.unwrap_or(def_rel_y).min(area.height.saturating_sub(h));
                (id, Rect::new(area.x + rel_x, area.y + rel_y, w, h))
            })
            .collect()
    }

    /// Current floating rectangle for `id` inside `area`, or `None` if `id` is not floated.
    pub fn float_rect_for(&self, id: PaneId, area: Rect) -> Option<Rect> {
        self.compute_float_rects(area)
            .into_iter()
            .find_map(|(pid, r)| (pid == id).then_some(r))
    }

    /// Floats `id` without reflow/focus side effects (session restore & quiet helpers).
    pub(crate) fn float_window_quiet(&mut self, id: PaneId) -> Result<bool, String> {
        match self.panes.get(&id) {
            None => return Err(format!("No window #{id}")),
            Some(p) if p.empty_placeholder => {
                return Err("An empty session has no window to float".to_string());
            }
            Some(_) => {}
        }
        if self.is_minimized(id) {
            return Err(format!("Window #{id} is minimized"));
        }
        if self.window_manage.float_layer.contains(id) {
            self.window_manage.float_layer.raise(id);
            return Ok(false);
        }
        let remembered = slot::slot_of(&self.split_tree, id);
        self.split_tree.remove_leaf(id);
        self.window_manage.float_layer.push(id, remembered);
        if self.zoomed_pane == Some(id) {
            self.zoomed_pane = None;
        }
        Ok(true)
    }

    /// Unfloats `id` back into `split_tree` without reflow/focus side effects.
    pub(crate) fn unfloat_window_quiet(&mut self, id: PaneId) -> Result<bool, String> {
        if !self.panes.contains_key(&id) {
            return Err(format!("No window #{id}"));
        }
        if !self.window_manage.float_layer.contains(id) {
            return Ok(false);
        }
        let remembered = self.window_manage.float_layer.remove(id);
        let has_tiled_peer = self
            .split_tree
            .leaves()
            .iter()
            .any(|&l| l != id && !self.is_floated(l) && !self.is_minimized(l));
        if !has_tiled_peer {
            self.split_tree = SplitTree::new(id);
        } else if !self.split_tree.contains(id) {
            let anchor_focus = self
                .z_stack
                .order()
                .iter()
                .rev()
                .copied()
                .find(|&l| l != id && !self.is_floated(l) && self.split_tree.contains(l));
            slot::restore_leaf(&mut self.split_tree, id, remembered.as_ref(), anchor_focus);
        }
        if self.panes.len() == 1 && self.layout_mode == WorkspaceLayoutMode::Tiled {
            self.z_stack.clear_geometry(id);
        }
        Ok(true)
    }

    /// Floats `id` over the tiled session, focuses/raises it, reflows, and autosaves.
    pub fn float_window(&mut self, id: PaneId) -> Result<String, String> {
        let changed = self.float_window_quiet(id)?;
        self.focus_and_raise(id);
        self.reflow_default_viewport();
        self.maybe_autosave_layout();
        let msg = if changed {
            format!("Window #{id} floated")
        } else {
            format!("Window #{id} raised in float layer")
        };
        self.active_pane_mut().set_status_message(Some(msg.clone()));
        Ok(msg)
    }

    /// Unfloats `id` back into its remembered tiled split slot, focuses/raises it, reflows, and autosaves.
    pub fn unfloat_window(&mut self, id: PaneId) -> Result<String, String> {
        let changed = self.unfloat_window_quiet(id)?;
        self.focus_window_forget(id);
        self.focus_and_raise(id);
        self.reflow_default_viewport();
        self.maybe_autosave_layout();
        let msg = if changed {
            format!("Window #{id} unfloated to tiled layout")
        } else {
            format!("Window #{id} is not floated")
        };
        self.active_pane_mut().set_status_message(Some(msg.clone()));
        Ok(msg)
    }

    /// Floats, unfloats, or toggles float for `window_id` (defaults to active pane).
    pub fn toggle_float_window(
        &mut self,
        window_id: Option<PaneId>,
        on: Option<bool>,
    ) -> Result<String, String> {
        let id = window_id.unwrap_or_else(|| self.active_pane_id());
        let want_float = on.unwrap_or_else(|| !self.is_floated(id));
        if want_float {
            self.float_window(id)
        } else {
            self.unfloat_window(id)
        }
    }

    /// `remove_pane` / `move_window_to_session` cleanup hook.
    pub(crate) fn float_layer_forget(&mut self, id: PaneId) {
        self.window_manage.float_layer.remove(id);
        self.focus_window_forget(id);
    }

    /// Raises `id` inside `float_layer` if it is floated.
    pub(crate) fn float_layer_raise(&mut self, id: PaneId) {
        self.window_manage.float_layer.raise(id);
    }

    /// Returns a `SplitTree` with all floated windows reinserted at their remembered slots,
    /// so saved session files remain backward-compatible with builds that ignore `float_layer`.
    pub(crate) fn float_layer_full_split_tree(&self, base: &SplitTree) -> SplitTree {
        if self.window_manage.float_layer.is_empty() {
            return base.clone();
        }
        let mut tree = base.clone();
        for &id in self.window_manage.float_layer.order.iter().rev() {
            if !self.panes.contains_key(&id) || self.is_minimized(id) {
                continue;
            }
            if !tree.contains(id) {
                let slot_hint = self.window_manage.float_layer.slots.get(&id).and_then(|s| s.as_ref());
                let fallback = self.z_stack.order().iter().rev().copied().find(|l| tree.contains(*l));
                slot::restore_leaf(&mut tree, id, slot_hint, fallback);
            }
        }
        tree
    }

    /// Re-floats windows listed in `SavedWorkspaceSession::float_layer` on load.
    pub(crate) fn apply_saved_float_layer(&mut self, saved: &[PaneId]) {
        self.window_manage.float_layer.clear();
        for &id in saved {
            let _ = self.float_window_quiet(id);
        }
    }
}
