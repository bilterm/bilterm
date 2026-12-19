//! Scoped host-side compositor (Spec 5): renders one active or parked session (optionally filtered
//! to explicit `PaneId`s) at the scoped client's own viewport size without mutating `WindowManager`
//! or switching the host's active session.

use std::collections::BTreeMap;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::widgets::Widget;

use super::{ComposeSurface, ComposedFrame, MAX_COMPOSE_COLS, MAX_COMPOSE_ROWS};
use crate::attach::scope::ResolvedScope;
use crate::pane::{CompositePane, PaneId};
use crate::ui::CompositePaneWidget;
use crate::wm::chrome_style::PaneChromeStyle;
use crate::wm::host_view::HostView;
use crate::wm::split_tree::SplitTree;
use crate::wm::z_stack::ZStack;
use crate::wm::WorkspaceLayoutMode;

struct ScopedSource<'a> {
    panes: &'a BTreeMap<PaneId, CompositePane>,
    split_tree: &'a SplitTree,
    layout_mode: WorkspaceLayoutMode,
    pane_chrome: &'a BTreeMap<PaneId, PaneChromeStyle>,
    z_stack: &'a ZStack,
}

impl HostView<'_> {
    fn scoped_source(&self, session: &str) -> Option<ScopedSource<'_>> {
        if session == self.wm.config.history_session {
            return Some(ScopedSource {
                panes: &self.wm.panes,
                split_tree: &self.wm.split_tree,
                layout_mode: self.wm.layout_mode,
                pane_chrome: &self.wm.pane_chrome,
                z_stack: &self.wm.z_stack,
            });
        }
        let bg = self.wm.window_manage.background_sessions.get(session)?;
        Some(ScopedSource {
            panes: &bg.panes,
            split_tree: &bg.split_tree,
            layout_mode: bg.layout_mode,
            pane_chrome: &bg.pane_chrome,
            z_stack: &bg.z_stack,
        })
    }

    /// Composes strictly `scope` at `(cols, rows)` clamped to `1..=500 x 1..=200`. Never calls
    /// `switch_or_create_session` and never mutates the host workspace.
    pub fn compose_scoped(&self, scope: &ResolvedScope, cols: u16, rows: u16, surface: ComposeSurface) -> ComposedFrame {
        let cols = cols.clamp(1, MAX_COMPOSE_COLS);
        let rows = rows.clamp(1, MAX_COMPOSE_ROWS);
        let area = Rect::new(0, 0, cols, rows);
        let mut buf = Buffer::empty(area);
        let gui = surface == ComposeSurface::Gui;
        let cfg = self.wm.config();

        let Some(src) = self.scoped_source(&scope.session) else {
            return ComposedFrame { cols, rows, cells: buf.content, cursor: None, title: format!("[{}] bilterm", scope.session) };
        };

        let mut visible: Vec<(PaneId, Rect)> = match src.layout_mode {
            WorkspaceLayoutMode::Tiled => src.split_tree.compute_rects(area),
            WorkspaceLayoutMode::Stacked => src.z_stack.compute_cascade_rects(area),
            WorkspaceLayoutMode::Tabbed => {
                // Render in ascending z-order so the topmost allowed tab paints last and is visible.
                let mut ordered: Vec<PaneId> = src.z_stack.order().to_vec();
                for &id in src.panes.keys() {
                    if !ordered.contains(&id) {
                        ordered.push(id);
                    }
                }
                ordered.into_iter().map(|id| (id, area)).collect()
            }
        }
        .into_iter()
        .filter(|(id, _)| scope.allows_pane(*id) && src.panes.contains_key(id))
        .collect();

        // Single-pane scoped attach fills the entire client viewport cleanly.
        if visible.len() == 1 {
            visible[0].1 = area;
        } else if visible.is_empty() {
            let ids: Vec<PaneId> = src.panes.keys().copied().filter(|id| scope.allows_pane(*id)).collect();
            if let Some(&first) = ids.first() {
                visible.push((first, area));
            }
        }

        let active_id = src.z_stack.top().filter(|id| visible.iter().any(|(v, _)| v == id)).or_else(|| visible.first().map(|(id, _)| *id));
        let mut title = format!("[{}] bilterm", scope.session);
        for (id, rect) in visible {
            let Some(pane) = src.panes.get(&id) else { continue };
            let is_active = Some(id) == active_id;
            let palette = src.pane_chrome.get(&id).map(|s| s.resolve_palette(cfg));
            CompositePaneWidget::with_config(pane, is_active, cfg)
                .with_palette(palette)
                .with_surface_badge(gui)
                .render(rect, &mut buf);
            if is_active {
                let t = pane.title().trim();
                if !t.is_empty() {
                    title = format!("{t} [{}] - bilterm", scope.session);
                }
            }
        }
        if !gui {
            crate::ui::gui_font::geometric::sanitize_tui_pua_buffer(&mut buf, cfg.glyphs);
        }
        ComposedFrame { cols, rows, cells: buf.content, cursor: None, title }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wm::{SplitDirection, WindowManager};
    use std::collections::BTreeSet;

    fn frame_text(f: &ComposedFrame) -> String {
        f.cells.iter().map(|c| c.symbol()).collect()
    }

    #[test]
    fn compose_scoped_renders_parked_session_without_switching_host() {
        let mut wm = WindowManager::new_headless(24, 80);
        let parked = wm.config().history_session.clone();
        wm.pane_mut(1).unwrap().process_pty_output(b"\x1b[6;1HPARKED_ONE_TAG");
        let p2 = wm.split_focused(SplitDirection::Vertical).unwrap();
        wm.pane_mut(p2).unwrap().process_pty_output(b"\x1b[6;1HPARKED_TWO_TAG");
        wm.switch_or_create_session("front").unwrap();
        wm.pane_mut(1).unwrap().process_pty_output(b"\x1b[6;1HFRONT_ONLY_TAG");
        let front_active = wm.active_pane_id();
        let front_pane_count = wm.pane_count();

        let scope = ResolvedScope { session: parked.clone(), pane_filter: Some(BTreeSet::from([p2])) };
        let f = wm.host_view().compose_scoped(&scope, 80, 24, ComposeSurface::Tui);
        let txt = frame_text(&f);
        assert!(txt.contains("PARKED_TWO_TAG"), "missing scoped pane content");
        assert!(!txt.contains("PARKED_ONE_TAG"), "excluded pane leaked into scoped compose");
        assert!(!txt.contains("FRONT_ONLY_TAG"), "active host session leaked into scoped compose");
        assert_eq!(f.cols, 80);
        assert_eq!(f.rows, 24);
        assert_eq!(wm.config().history_session, "front", "host active session must never switch");
        assert_eq!(wm.active_pane_id(), front_active, "host active pane must never change");
        assert_eq!(wm.pane_count(), front_pane_count, "host panes must never change");
    }

    #[test]
    fn compose_scoped_renders_active_session_and_whole_session_scope() {
        let mut wm = WindowManager::new_headless(24, 80);
        let active = wm.config().history_session.clone();
        wm.pane_mut(1).unwrap().process_pty_output(b"\x1b]0;build-pane\x07\x1b[6;1HACTIVE_ONE_TAG");
        let p2 = wm.split_focused(SplitDirection::Horizontal).unwrap();
        wm.pane_mut(p2).unwrap().process_pty_output(b"\x1b]0;logs-pane\x07\x1b[6;1HACTIVE_TWO_TAG");

        let scope = ResolvedScope { session: active.clone(), pane_filter: None };
        let f = wm.host_view().compose_scoped(&scope, 80, 24, ComposeSurface::Gui);
        let txt = frame_text(&f);
        assert!(txt.contains("ACTIVE_ONE_TAG"), "missing first pane in session scope");
        assert!(txt.contains("ACTIVE_TWO_TAG"), "missing second pane in session scope");
        let expected_title = format!("{} [{active}] - bilterm", wm.pane(p2).unwrap().title().trim());
        assert_eq!(f.title, expected_title);
    }

    #[test]
    fn compose_scoped_unknown_session_returns_blank_clamped_frame() {
        let wm = WindowManager::new_headless(24, 80);
        let scope = ResolvedScope { session: "missing".into(), pane_filter: None };

        let small = wm.host_view().compose_scoped(&scope, 0, 0, ComposeSurface::Tui);
        assert_eq!((small.cols, small.rows), (1, 1));
        assert_eq!(small.cells.len(), 1);
        assert_eq!(small.title, "[missing] bilterm");

        let large = wm.host_view().compose_scoped(&scope, 999, 999, ComposeSurface::Tui);
        assert_eq!((large.cols, large.rows), (MAX_COMPOSE_COLS, MAX_COMPOSE_ROWS));
        assert_eq!(large.cells.len(), usize::from(MAX_COMPOSE_COLS) * usize::from(MAX_COMPOSE_ROWS));
        assert_eq!(large.title, "[missing] bilterm");
    }

    #[test]
    fn compose_scoped_single_pane_fills_full_viewport() {
        let mut wm = WindowManager::new_headless(24, 80);
        let sess = wm.config().history_session.clone();
        let p2 = wm.split_focused(SplitDirection::Vertical).unwrap();
        let wide_line = "01234567890123456789012345678901234567890123456789_WIDE_END";
        wm.pane_mut(p2).unwrap().resize_viewport(Rect::new(0, 0, 100, 24)).unwrap();
        wm.pane_mut(p2).unwrap().process_pty_output(b"\x1b[6;1H");
        wm.pane_mut(p2).unwrap().process_pty_output(wide_line.as_bytes());

        let scope = ResolvedScope { session: sess, pane_filter: Some(BTreeSet::from([p2])) };
        let f = wm.host_view().compose_scoped(&scope, 80, 24, ComposeSurface::Tui);
        let txt = frame_text(&f);
        assert!(txt.contains("WIDE_END"), "single scoped pane did not expand to full client width: {txt}");
    }

    #[test]
    fn compose_scoped_respects_tabbed_and_stacked_top_pane() {
        let mut wm = WindowManager::new_headless(24, 80);
        let sess = wm.config().history_session.clone();
        wm.pane_mut(1).unwrap().process_pty_output(b"\x1b[6;1HTAB_FIRST_TAG");
        let p2 = wm.split_focused(SplitDirection::Vertical).unwrap();
        wm.pane_mut(p2).unwrap().process_pty_output(b"\x1b[6;1HTAB_SECOND_TAG");
        wm.set_layout_mode(WorkspaceLayoutMode::Tabbed);
        // Focus pane 1 (not the highest PaneId) so z_stack.top() is 1.
        wm.focus_and_raise(1);
        wm.switch_or_create_session("other").unwrap();

        let scope = ResolvedScope { session: sess.clone(), pane_filter: None };
        let f = wm.host_view().compose_scoped(&scope, 80, 24, ComposeSurface::Tui);
        let txt = frame_text(&f);
        assert!(txt.contains("TAB_FIRST_TAG"), "top tab should be rendered in Tabbed mode");
        assert!(!txt.contains("TAB_SECOND_TAG"), "hidden tab should not overwrite top tab");

        // Also verify Stacked mode renders without mutating host.
        wm.switch_or_create_session(&sess).unwrap();
        wm.set_layout_mode(WorkspaceLayoutMode::Stacked);
        wm.switch_or_create_session("other").unwrap();
        let f_stacked = wm.host_view().compose_scoped(&scope, 80, 24, ComposeSurface::Tui);
        assert!(frame_text(&f_stacked).contains("TAB_FIRST_TAG"), "top stacked window should be visible");
    }
}
