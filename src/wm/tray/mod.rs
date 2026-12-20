//! Minimize tray inside the session window (`TR1`, `docs/plans/milestone-minimize-tray.md`).
//!
//! A minimized window stays in `WindowManager::panes` (PTY, VT worker, agent tracking, group
//! membership and `pane_key` untouched) but is out of the layout: it leaves the split tree (the
//! sole root leaf stays as a hidden anchor) and the z order (its floating geometry is kept), so
//! focus cycling, tabs, the deck and hit testing skip it without further code. [`TrayState`] holds
//! the items with a [`RestoreHint`]; restore puts the window back where it was.
//!
//! Modules: [`op`] (the `TrayOp` vocabulary and its executor), [`geometry`] (the one strip layout
//! the renderers and the mouse read), [`slot`] (BSP restore slots), [`persist`] (session files,
//! parking, transfer).

pub mod geometry;
pub mod op;
pub mod persist;
pub mod slot;

use ratatui::layout::Rect;
use serde::{Deserialize, Serialize};

use crate::config::tray::TrayEdge;
use crate::pane::PaneId;
use crate::wm::WindowManager;
pub use op::{TrayOp, TrayTarget};
pub use slot::LeafSlot;
// TrayDrag, TrayMenu, TrayMenuEntry are defined directly in this module and already `pub`.

/// Rows of the strip.
pub const STRIP_ROWS: u16 = 1;

/// Where a window goes back to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreHint {
    /// Tiled slot in the split tree (`None` for the sole leaf).
    pub slot: Option<LeafSlot>,
    /// Index in the z order (float layer / deck) when minimized.
    pub z_index: usize,
    /// The window was zoomed.
    pub zoomed: bool,
    /// The window was in the per-window float layer (`BW2`).
    #[serde(default)]
    pub floated: bool,
}

/// One minimized window.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrayItem {
    pub target: TrayTarget,
    pub restore: RestoreHint,
    /// Monotonic minimize stamp (`restore last` takes the highest).
    pub seq: u64,
    /// `vt.total_bytes_processed()` recorded when this window entered the tray (`TR2` new-output `*`).
    #[serde(default, skip_serializing)]
    pub min_bytes: usize,
}

/// Active strip drag gesture (`TR2`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrayDrag {
    pub item: usize,
    pub moved: bool,
}

/// Entries in the tray chip right-click context menu (`TR2`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayMenuEntry {
    Restore,
    Close,
    MoveLeft,
    MoveRight,
    MinimizeOthers,
    RestoreAll,
}

impl TrayMenuEntry {
    pub const ALL: [Self; 6] = [
        Self::Restore,
        Self::Close,
        Self::MoveLeft,
        Self::MoveRight,
        Self::MinimizeOthers,
        Self::RestoreAll,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Restore => "Restore",
            Self::Close => "Close",
            Self::MoveLeft => "Move left",
            Self::MoveRight => "Move right",
            Self::MinimizeOthers => "Minimize others",
            Self::RestoreAll => "Restore all",
        }
    }
}

/// Open right-click menu on a tray chip (`TR2`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrayMenu {
    pub item: usize,
    pub anchor: Option<(u16, u16)>,
}

/// Per-session tray state; parked with the session.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrayState {
    pub items: Vec<TrayItem>,
    /// The tray owns the keyboard (`KeyboardOwner::Tray`).
    #[serde(skip)]
    pub focused: bool,
    /// Cursor item while focused.
    #[serde(skip)]
    pub cursor: usize,
    /// `:tray toggle` hid the strip (items are kept).
    #[serde(default)]
    pub hidden: bool,
    /// Open right-click context menu (`TR2`).
    #[serde(skip)]
    pub menu: Option<TrayMenu>,
    /// Active strip drag reorder (`TR2`).
    #[serde(skip)]
    pub drag: Option<TrayDrag>,
    next_seq: u64,
}

impl TrayState {
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn position_of(&self, id: PaneId) -> Option<usize> {
        self.items.iter().position(|i| i.target == TrayTarget::Window(id))
    }

    pub fn contains(&self, id: PaneId) -> bool {
        self.position_of(id).is_some()
    }

    pub fn position_of_quick(&self) -> Option<usize> {
        self.items.iter().position(|i| i.target == TrayTarget::QuickTerminal)
    }

    pub fn contains_quick(&self) -> bool {
        self.position_of_quick().is_some()
    }

    /// Item index of the most recently minimized window.
    pub fn last_index(&self) -> Option<usize> {
        self.items.iter().enumerate().max_by_key(|(_, i)| i.seq).map(|(i, _)| i)
    }

    fn push(&mut self, target: TrayTarget, restore: RestoreHint, min_bytes: usize) {
        self.next_seq += 1;
        let seq = self.next_seq;
        self.items.push(TrayItem { target, restore, seq, min_bytes });
    }

    pub(crate) fn clamp_cursor(&mut self) {
        self.cursor = self.cursor.min(self.items.len().saturating_sub(1));
    }
}

impl WindowManager {
    /// The tray state of the active session.
    pub fn tray(&self) -> &TrayState {
        &self.window_manage.tray
    }

    /// Mutable tray state of the active session (input drag/menu helpers).
    pub fn tray_mut(&mut self) -> &mut TrayState {
        &mut self.window_manage.tray
    }

    /// `true` when `[tray]` is active for the current look.
    pub fn tray_enabled(&self) -> bool {
        self.config.tray_enabled()
    }

    /// `true` when `id` sits in the tray.
    pub fn is_minimized(&self, id: PaneId) -> bool {
        self.window_manage.tray.contains(id)
    }

    /// `true` while the strip is drawn (enabled, not hidden, holds items or `always`).
    pub fn tray_strip_visible(&self) -> bool {
        self.tray_enabled()
            && !self.window_manage.tray.hidden
            && (!self.window_manage.tray.is_empty() || self.config.tray.always)
    }

    /// The area before the tray strip is carved (drawer and MCP push panels removed).
    pub(crate) fn pre_tray_area(&self, real_ws: Rect) -> Rect {
        let mut area = real_ws;
        if self.config.drawer.layout == crate::wm::DrawerLayoutMode::Push
            && let Some(dr) = self.drawer_rect(area)
        {
            area = crate::wm::panel_dock::subtract_edge(area, self.config.drawer.edge, dr);
        }
        if self.mcp_console.active
            && self.mcp_console.layout_mode == crate::wm::DrawerLayoutMode::Push
            && let Some(mr) = self.mcp_console.panel_rect(area)
        {
            area = crate::wm::panel_dock::subtract_edge(area, self.mcp_console.edge, mr);
        }
        area
    }

    /// The strip inside `area` (already without drawer/MCP), or `None`.
    fn strip_in(&self, area: Rect) -> Option<Rect> {
        if !self.tray_strip_visible() || area.height < 5 || area.width < 12 {
            return None;
        }
        Some(match self.config.tray.edge {
            TrayEdge::Bottom => Rect::new(area.x, area.y + area.height - STRIP_ROWS, area.width, STRIP_ROWS),
            TrayEdge::Top => Rect::new(area.x, area.y, area.width, STRIP_ROWS),
        })
    }

    /// Removes the strip from `area` (the carve step between the drawer and the docked panels).
    pub(crate) fn carve_tray(&self, area: Rect) -> Rect {
        match self.strip_in(area) {
            None => area,
            Some(s) => match self.config.tray.edge {
                TrayEdge::Bottom => Rect::new(area.x, area.y, area.width, area.height - s.height),
                TrayEdge::Top => Rect::new(area.x, area.y + s.height, area.width, area.height - s.height),
            },
        }
    }

    /// The strip rect for the real workspace area `real_ws` (what the renderers and the mouse use).
    pub fn tray_strip_rect(&self, real_ws: Rect) -> Option<Rect> {
        self.strip_in(self.pre_tray_area(real_ws))
    }

    /// Minimizes `id` into the tray; the window keeps running. `Err` carries the refusal reason.
    pub(crate) fn tray_minimize_window(&mut self, id: PaneId) -> Result<(), String> {
        self.tray_minimize_quiet(id)?;
        self.after_tray_change();
        Ok(())
    }

    /// [`Self::tray_minimize_window`] without reflow or autosave (session load).
    pub(crate) fn tray_minimize_quiet(&mut self, id: PaneId) -> Result<(), String> {
        match self.panes.get(&id) {
            None => return Err(format!("No window #{id}")),
            Some(p) if p.empty_placeholder => return Err("An empty session has no window to minimize".to_string()),
            Some(_) => {}
        }
        if self.is_minimized(id) {
            return Err(format!("Window #{id} is already minimized"));
        }
        let floated = self.is_floated(id);
        let hint = RestoreHint {
            slot: if floated {
                self.window_manage.float_layer.slots.get(&id).and_then(|s| s.clone())
            } else {
                slot::slot_of(&self.split_tree, id)
            },
            z_index: self.z_stack.order().iter().position(|&p| p == id).unwrap_or(0),
            zoomed: self.zoomed_pane == Some(id),
            floated,
        };
        if floated {
            self.window_manage.float_layer.remove(id);
        }
        if hint.zoomed {
            self.zoomed_pane = None;
        }
        let min_bytes = self
            .panes
            .get(&id)
            .map(|p| p.vt().total_bytes_processed())
            .unwrap_or(0);
        // The sole root leaf cannot leave the tree: it stays as the hidden anchor.
        self.split_tree.remove_leaf(id);
        self.z_stack.detach(id);
        self.window_manage.tray.push(TrayTarget::Window(id), hint, min_bytes);
        Ok(())
    }

    /// Puts `id` back where it was, focuses and raises it (without changing focus/layout if `quiet`).
    pub(crate) fn tray_restore_window(&mut self, id: PaneId) -> Result<(), String> {
        self.tray_restore_quiet(id)?;
        self.quick_terminal.visible = false;
        self.blur_floating_windows();
        self.window_manage.tray.focused = false;
        self.after_tray_change();
        self.sync_config_scale_from_active_pane();
        Ok(())
    }

    pub(crate) fn tray_restore_quiet(&mut self, id: PaneId) -> Result<(), String> {
        let Some(idx) = self.window_manage.tray.position_of(id) else {
            return Err(format!("Window #{id} is not minimized"));
        };
        let item = self.window_manage.tray.items.remove(idx);
        self.window_manage.tray.menu = None;
        self.window_manage.tray.drag = None;
        self.window_manage.tray.clamp_cursor();
        self.reinsert_window(id, &item.restore);
        if item.restore.floated {
            let _ = self.float_window_quiet(id);
        }
        self.z_stack.raise(id);
        if item.restore.zoomed {
            self.zoomed_pane = Some(id);
        }
        Ok(())
    }

    /// Minimizes the quick terminal into the tray without reflow or autosave (no-op if present).
    pub(crate) fn tray_minimize_quick_quiet(&mut self) {
        if self.window_manage.tray.contains_quick() {
            return;
        }
        let min_bytes = self.quick_terminal.pane.vt().total_bytes_processed();
        let hint = RestoreHint { slot: None, z_index: 0, zoomed: false, floated: false };
        self.window_manage.tray.push(TrayTarget::QuickTerminal, hint, min_bytes);
    }

    /// Removes the quick terminal from the tray without reflow or autosave; `true` if removed.
    pub(crate) fn tray_remove_quick_quiet(&mut self) -> bool {
        let Some(idx) = self.window_manage.tray.position_of_quick() else {
            return false;
        };
        self.window_manage.tray.items.remove(idx);
        self.window_manage.tray.menu = None;
        self.window_manage.tray.drag = None;
        self.window_manage.tray.clamp_cursor();
        true
    }

    /// Layout re-insertion shared by restore and the session-file full view.
    fn reinsert_window(&mut self, id: PaneId, hint: &RestoreHint) {
        persist::reinsert(&mut self.split_tree, &mut self.z_stack, id, hint);
    }

    /// Reflow, autosave and cursor upkeep after the item list or the layout changed.
    pub(crate) fn after_tray_change(&mut self) {
        self.window_manage.tray.clamp_cursor();
        if self.window_manage.tray.is_empty() {
            self.window_manage.tray.focused = false;
            self.window_manage.tray.menu = None;
            self.window_manage.tray.drag = None;
        }
        self.reflow_default_viewport();
        self.maybe_autosave_layout();
    }

    /// `remove_pane` hook: a closed window leaves the tray.
    pub(crate) fn tray_forget(&mut self, id: PaneId) {
        if let Some(i) = self.window_manage.tray.position_of(id) {
            self.window_manage.tray.items.remove(i);
            self.after_tray_change();
        }
    }

    /// Runs after every action and pointer event (`settle_keyboard_owner`): heals layout code that
    /// re-added a minimized window and keeps the keyboard off a window nobody can see.
    pub(crate) fn tray_settle(&mut self) {
        if self.window_manage.tray.is_empty() {
            self.window_manage.tray.focused = false;
            return;
        }
        let gone: Vec<PaneId> = self
            .window_manage
            .tray
            .items
            .iter()
            .filter_map(|i| match i.target {
                TrayTarget::Window(id) => (!self.panes.contains_key(&id)).then_some(id),
                TrayTarget::QuickTerminal => None,
            })
            .collect();
        for id in gone {
            self.tray_forget(id);
        }
        let ids: Vec<PaneId> = self
            .window_manage
            .tray
            .items
            .iter()
            .filter_map(|i| match i.target {
                TrayTarget::Window(id) => Some(id),
                TrayTarget::QuickTerminal => None,
            })
            .collect();
        for id in ids {
            self.z_stack.detach(id);
            if self.split_tree.leaves().len() > 1 {
                self.split_tree.remove_leaf(id);
            }
        }
        // No visible window: the tray is the only thing to type into.
        if self.z_stack.order().is_empty()
            && !self.window_manage.tray.is_empty()
            && self.keyboard_owner().is_pane()
        {
            self.take_keyboard(crate::wm::keyboard_focus::KeyboardOwner::Tray);
        }
    }

    /// Focus a window by id, restoring it first when it is minimized (`focus_and_raise` hook).
    pub(crate) fn tray_focus_minimized(&mut self, id: PaneId) -> bool {
        self.is_minimized(id) && self.tray_restore_window(id).is_ok()
    }

    /// `true` when the tray was asked for an operation but a window is not visible: the empty
    /// workspace shown while every window is minimized.
    pub fn all_windows_minimized(&self) -> bool {
        !self.window_manage.tray.is_empty() && self.z_stack.order().is_empty()
    }
}
