//! Read-only export of host state for attach clients (plan section 7, T-A4). Lives next to
//! `host_mode.rs` so `WindowManager`/`CompositePane` fields stay private (ARCH-R02). Works for
//! every pane kind: each `CompositePane` owns a `VtParser`, tmux-backed panes included.

use super::{PaneId, WindowManager};
use crate::attach::diff::PaneFrame;
use crate::attach::layout::{clamp_title, WireLayout, WirePaneInfo};
use crate::attach::limits::MAX_PANE_FILTER;
use crate::attach::session::HostFrames;
use crate::vt::snapshot::GridSnapshot;

/// Borrowed, read-only view of a host workspace.
pub struct HostView<'a> {
    pub(super) wm: &'a WindowManager,
}

impl WindowManager {
    pub fn host_view(&self) -> HostView<'_> {
        HostView { wm: self }
    }
}

impl HostView<'_> {
    pub fn pane_ids(&self) -> Vec<PaneId> {
        self.wm.panes.keys().copied().collect()
    }

    /// Window/pane tree description (capped at `MAX_PANE_FILTER` panes, titles clamped).
    pub fn layout(&self) -> WireLayout {
        let panes: Vec<WirePaneInfo> = self
            .wm
            .panes
            .iter()
            .take(MAX_PANE_FILTER)
            .map(|(&id, p)| {
                let (rows, cols) = p.vt().size();
                WirePaneInfo { id, title: clamp_title(p.title()), rows, cols, read_only: p.is_read_only() }
            })
            .collect();
        let z_order = self.wm.z_stack.order().iter().copied().filter(|id| panes.iter().any(|p| p.id == *id)).collect();
        WireLayout { panes, z_order, active: self.wm.active_pane_id() }
    }

    /// Cloned point-in-time grid of one pane (`None` if the pane does not exist).
    pub fn pane_snapshot(&self, id: PaneId) -> Option<GridSnapshot> {
        self.wm.panes.get(&id).map(|p| p.vt().snapshot())
    }

    /// One tick's export, shared by every attached client.
    pub fn frames(&self) -> HostFrames {
        let layout = self.layout();
        let panes = layout
            .panes
            .iter()
            .filter_map(|p| self.pane_snapshot(p.id).map(|s| (p.id, PaneFrame::new(s))))
            .collect();
        HostFrames { layout, panes }
    }

    /// Live snapshot of active and parked sessions for handshake scope resolution.
    pub fn scope_catalog(&self) -> crate::attach::scope::ScopeCatalog {
        use crate::attach::scope::{ScopeCatalog, SessionCatalog};
        let active_session = self.wm.config.history_session.clone();
        let mut sessions = std::collections::BTreeMap::new();
        sessions.insert(
            active_session.clone(),
            SessionCatalog {
                name: active_session.clone(),
                active: true,
                panes: self.wm.panes.keys().copied().collect(),
                window_order: self.wm.ordered_pane_ids(),
            },
        );
        for (name, bg) in &self.wm.window_manage.background_sessions {
            sessions.insert(
                name.clone(),
                SessionCatalog {
                    name: name.clone(),
                    active: false,
                    panes: bg.panes.keys().copied().collect(),
                    window_order: bg.ordered_window_ids(),
                },
            );
        }
        ScopeCatalog { active_session, sessions }
    }

    fn session_parts(
        &self,
        session: &str,
    ) -> Option<(&std::collections::BTreeMap<PaneId, crate::pane::CompositePane>, &[PaneId], PaneId)> {
        if session == self.wm.config.history_session {
            return Some((&self.wm.panes, self.wm.z_stack.order(), self.wm.active_pane_id()));
        }
        let bg = self.wm.window_manage.background_sessions.get(session)?;
        let active = bg.z_stack.top().or_else(|| bg.panes.keys().next().copied()).unwrap_or(0);
        Some((&bg.panes, bg.z_stack.order(), active))
    }

    /// Scoped layout for `scope` (reads active or parked session without switching host UI).
    pub fn layout_scoped(&self, scope: &crate::attach::scope::ResolvedScope) -> WireLayout {
        let Some((panes_map, z_order_raw, active_raw)) = self.session_parts(&scope.session) else {
            return WireLayout::default();
        };
        let panes: Vec<WirePaneInfo> = panes_map
            .iter()
            .filter(|(id, _)| scope.allows_pane(**id))
            .take(MAX_PANE_FILTER)
            .map(|(&id, p)| {
                let (rows, cols) = p.vt().size();
                WirePaneInfo { id, title: clamp_title(p.title()), rows, cols, read_only: p.is_read_only() }
            })
            .collect();
        let z_order: Vec<PaneId> =
            z_order_raw.iter().copied().filter(|id| panes.iter().any(|p| p.id == *id)).collect();
        let active = if panes.iter().any(|p| p.id == active_raw) {
            active_raw
        } else {
            panes.first().map_or(0, |p| p.id)
        };
        WireLayout { panes, z_order, active }
    }

    /// One tick's scoped export containing only panes allowed by `scope`.
    pub fn frames_scoped(&self, scope: &crate::attach::scope::ResolvedScope) -> HostFrames {
        let layout = self.layout_scoped(scope);
        let Some((panes_map, _, _)) = self.session_parts(&scope.session) else {
            return HostFrames::default();
        };
        let panes = layout
            .panes
            .iter()
            .filter_map(|p| panes_map.get(&p.id).map(|pane| (p.id, PaneFrame::new(pane.vt().snapshot()))))
            .collect();
        HostFrames { layout, panes }
    }
}

#[cfg(test)]
#[path = "host_view_tests.rs"]
mod host_view_tests;
