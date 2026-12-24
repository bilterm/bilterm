//! Moving one window of the active session into a parked session.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use crate::pane::{CompositePane, PaneId};
use crate::pty::PtyConfig;
use crate::wm::WindowManager;
use crate::wm::split_tree::{SplitDirection, SplitTree};
use crate::wm::z_stack::ZStack;

use super::{BackgroundSessionState, next_park_seq};

impl WindowManager {
    /// Moves window `target_id` of the active session into the parked session `target_clean`,
    /// as window `wanted` when that number is free there.
    pub(super) fn move_active_window_into_bg(
        &mut self,
        target_id: PaneId,
        wanted: PaneId,
        target_clean: &str,
        switch: bool,
    ) -> Result<String, String> {
        // Each pane carries its own agent name; bring those copies up to date first.
        self.sync_pane_names();

        // Ensure source session is never left empty
        if self.panes.len() <= 1 {
            let next_id = self.next_pane_id;
            self.next_pane_id += 1;
            let (rows, cols) = self.default_size;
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

        // A float and a custom position belong to the window and move with it.
        let floated = self.is_floated(target_id);
        let geometry = self.z_stack.geometries().get(&target_id).copied();

        // Detach live CompositePane from active session
        let mut pane = self.panes.remove(&target_id).expect("pane exists");
        let chrome = self.pane_chrome.remove(&target_id);
        self.float_layer_forget(target_id);
        self.z_stack.remove(target_id);
        self.detach_leaf(target_id);
        self.window_manage.window_order.retain(|&i| i != target_id);
        if self.zoomed_pane == Some(target_id) {
            self.zoomed_pane = None;
        }
        self.window_manage.selected_windows.remove(&target_id);
        self.reflow_default_viewport();

        // Attach live CompositePane into target background session
        let layout_mode = self.layout_mode;
        let bg = self
            .window_manage
            .background_sessions
            .entry(target_clean.to_string())
            .or_insert_with(|| {
                let snap = self.layout_profiles_mem.get(target_clean);
                let split_tree = snap
                    .map(|s| s.split_tree.clone())
                    .unwrap_or_else(|| SplitTree::new(target_id));
                let z_stack = snap
                    .map(|s| {
                        ZStack::from_order_and_geometries(s.z_order.clone(), BTreeMap::new())
                    })
                    .unwrap_or_else(|| ZStack::new(target_id));
                BackgroundSessionState {
                    panes: BTreeMap::new(),
                    split_tree,
                    z_stack,
                    zoomed_pane: None,
                    selected_windows: BTreeSet::new(),
                    layout_mode: snap.map_or(layout_mode, |s| s.layout_mode),
                    pane_chrome: BTreeMap::new(),
                    parked_seq: next_park_seq(),
                    window_order: Vec::new(),
                    quick_terminal: None,
                    tray: Default::default(),
                    float_layer: Default::default(),
                    pane_state: Default::default(),
                }
            });

        // Pane ids are only unique inside one session: a window already living under this id in
        // the target must not be overwritten (dropping it would kill its program).
        let landed_id = if bg.panes.contains_key(&wanted) {
            bg.panes.keys().next_back().map_or(1, |max| max + 1)
        } else {
            wanted
        };
        pane.set_id(landed_id);

        if bg.panes.is_empty() {
            bg.split_tree = SplitTree::new(landed_id);
            bg.z_stack = ZStack::new(landed_id);
        } else if floated {
            let _ = bg.split_tree.remove_leaf(landed_id);
            bg.z_stack.push(landed_id);
        } else {
            // Floated windows are in the z order but not in the split tree: anchor on a tiled one.
            let tiled = |id: &PaneId| {
                *id != landed_id && bg.panes.contains_key(id) && !bg.float_layer.contains(*id)
            };
            let leaves = bg.split_tree.leaves();
            let anchor = bg
                .z_stack
                .order()
                .iter()
                .rev()
                .copied()
                .find(|id| tiled(id) && leaves.contains(id))
                .or_else(|| leaves.iter().copied().find(tiled));
            match anchor {
                Some(anchor) => {
                    let _ = bg.split_tree.remove_leaf(landed_id);
                    bg.split_tree.split_leaf(anchor, landed_id, SplitDirection::Horizontal);
                }
                None => bg.split_tree = SplitTree::new(landed_id),
            }
            bg.z_stack.push(landed_id);
        }
        if floated {
            bg.float_layer.push(landed_id, None);
        }
        bg.z_stack.set_geometry(landed_id, geometry);
        bg.panes.insert(landed_id, pane);
        bg.append_window(landed_id);
        if let Some(style) = chrome {
            bg.pane_chrome.insert(landed_id, style);
        }
        self.move_pane_state(target_id, target_clean, landed_id);
        self.window_manage.last_move = Some((target_id, landed_id));
        // The source lost a window: what `remove_pane` does about that, short of ending anything.
        self.rebalance_scrollback(Instant::now());
        self.maybe_autosave_layout();

        if switch {
            self.switch_to_session_preserving_panes(target_clean)?;
        }

        self.drawer.invalidate_saved_sessions();
        if landed_id == target_id {
            Ok(format!("Moved window {target_id} to session '{target_clean}'"))
        } else {
            Ok(format!(
                "Moved window {target_id} to session '{target_clean}' as window {landed_id} (id {target_id} was taken there)"
            ))
        }
    }

    /// Takes window `gone` out of the split tree. The last leaf cannot be removed: a floated or
    /// minimized window takes its place, so the layout never names a window that left.
    pub(in crate::wm) fn detach_leaf(&mut self, gone: PaneId) {
        if self.split_tree.remove_leaf(gone) || !self.split_tree.contains(gone) {
            return;
        }
        let top = self.z_stack.order().iter().rev().copied().find(|&id| id != gone);
        if let Some(stand_in) = top.or_else(|| self.panes.keys().copied().find(|&id| id != gone)) {
            self.split_tree = SplitTree::new(stand_in);
        }
    }
}
