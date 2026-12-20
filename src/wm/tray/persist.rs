//! Tray persistence (`TR1`): session files, parked sessions and live transfer.
//!
//! A saved session stores the *full view* of the layout (every minimized window put back in the
//! split tree and the z order) plus the tray item list, so an older build that ignores `tray`
//! still shows every window. Loading minimizes the listed windows again in their original order,
//! which recomputes the restore hints from the very layout they were taken from.

use serde::{Deserialize, Serialize};

use crate::pane::PaneId;
use crate::wm::WindowManager;
use crate::wm::split_tree::SplitTree;
use crate::wm::tray::{RestoreHint, TrayState, TrayTarget, slot};
use crate::wm::z_stack::ZStack;

/// One saved tray item.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedTrayItem {
    pub pane_id: PaneId,
    /// Minimize order (`restore last` takes the highest).
    pub seq: u64,
}

impl TrayState {
    /// The items in display order for a session file.
    pub fn saved_items(&self) -> Vec<SavedTrayItem> {
        self.items
            .iter()
            .filter_map(|i| match i.target {
                TrayTarget::Window(pane_id) => Some(SavedTrayItem { pane_id, seq: i.seq }),
                TrayTarget::QuickTerminal => None,
            })
            .collect()
    }
}

/// Puts one window back into `tree` / `z` (no focus change): the shared core of restore and the
/// session-file full view.
pub(crate) fn reinsert(tree: &mut SplitTree, z: &mut ZStack, id: PaneId, hint: &RestoreHint) {
    if z.order().is_empty() {
        // Every window was minimized: this one becomes the whole tiled layout.
        if !(tree.contains(id) && tree.leaves().len() == 1) {
            *tree = SplitTree::new(id);
        }
    } else {
        slot::restore_leaf(tree, id, hint.slot.as_ref(), z.top());
    }
    z.attach_at(id, hint.z_index);
}

/// The layout with every tray window put back, newest minimized first.
pub(crate) fn full_view(tree: &SplitTree, z: &ZStack, tray: &TrayState) -> (SplitTree, ZStack) {
    let mut t = tree.clone();
    let mut zz = z.clone();
    let mut items: Vec<_> = tray.items.iter().collect();
    items.sort_by_key(|i| std::cmp::Reverse(i.seq));
    for it in items {
        if let TrayTarget::Window(id) = it.target {
            reinsert(&mut t, &mut zz, id, &it.restore);
        }
    }
    (t, zz)
}

impl WindowManager {
    /// `(split tree, z order)` for a session file: the full view when windows are minimized or floated.
    pub(crate) fn tray_saved_layout(&self) -> (SplitTree, Vec<PaneId>) {
        let base_tree = self.float_layer_full_split_tree(&self.split_tree);
        if self.window_manage.tray.is_empty() {
            return (base_tree, self.z_stack.order().to_vec());
        }
        let (t, z) = full_view(&base_tree, &self.z_stack, &self.window_manage.tray);
        (t, z.order().to_vec())
    }

    /// Re-minimizes the windows of a loaded session file (no-op while the tray is disabled, so the
    /// windows simply stay visible).
    pub(crate) fn apply_saved_tray(&mut self, saved: &[SavedTrayItem]) {
        self.window_manage.tray = TrayState::default();
        if saved.is_empty() || !self.tray_enabled() {
            return;
        }
        let mut items: Vec<&SavedTrayItem> = saved.iter().collect();
        items.sort_by_key(|i| i.seq);
        let order: Vec<PaneId> = saved.iter().map(|i| i.pane_id).collect();
        for it in items {
            let _ = self.tray_minimize_quiet(it.pane_id);
        }
        // Display order = saved order.
        let tray = &mut self.window_manage.tray;
        tray.items.sort_by_key(|i| match i.target {
            TrayTarget::Window(id) => order.iter().position(|p| *p == id).unwrap_or(usize::MAX),
            TrayTarget::QuickTerminal => usize::MAX,
        });
    }
}
