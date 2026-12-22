//! `attach.clients` RPC: read-only list of attach clients, lowered through
//! `Action::Daemon(DaemonSupervisorOp::AttachClients)` like `daemon.host_state`.

use super::json::JsonValue;
use super::rpc::AutomationControlPlane;
use crate::action::{Action, DaemonSupervisorOp};

impl AutomationControlPlane {
    pub(super) fn rpc_attach_clients(&mut self) -> Result<JsonValue, String> {
        self.apply_with_policy(Action::Daemon(DaemonSupervisorOp::AttachClients), super::rpc::SnapshotPolicy::Trusted)?;
        let data = self.wm.take_command_data().ok_or_else(|| "no attach data".to_string())?;
        JsonValue::parse(&data).ok_or_else(|| "invalid attach data".to_string())
    }
}

impl AutomationControlPlane {
    /// `attach.kick {client_id}` or `{ro: true}`: same trust level as `daemon.stop` (local control
    /// socket). Lowered through `Action::Daemon(DaemonSupervisorOp::AttachKick)`.
    pub(super) fn rpc_attach_kick(&mut self, params: &JsonValue) -> Result<JsonValue, String> {
        let client_id = match params.get("client_id") {
            None | Some(JsonValue::Null) => None,
            Some(v) => Some(v.as_i64().and_then(|n| u64::try_from(n).ok()).ok_or("client_id must be a non-negative integer")?),
        };
        let all_ro = params.get("ro").and_then(JsonValue::as_bool).unwrap_or(false);
        if client_id.is_some() == all_ro {
            return Err("attach.kick needs exactly one of client_id or ro".to_string());
        }
        self.apply_with_policy(Action::Daemon(DaemonSupervisorOp::AttachKick { client_id, all_ro }), super::rpc::SnapshotPolicy::Trusted)?;
        let data = self.wm.take_command_data().ok_or_else(|| "no attach data".to_string())?;
        JsonValue::parse(&data).ok_or_else(|| "invalid attach data".to_string())
    }
}

/// Most requests applied per tick, so a flood cannot starve PTY pumping (the queue is bounded too).
const MAX_REQUESTS_PER_TICK: usize = crate::attach::limits::IN_QUEUE_FRAMES;

impl AutomationControlPlane {
    /// Installs the receiving end of the attach request queue (`attach::host::start_attach`).
    pub fn set_attach_requests(&mut self, rx: tokio::sync::mpsc::Receiver<crate::attach::input::HostRequest>) {
        self.attach_requests = Some(rx);
    }

    /// Installs the streaming hub shared with attach connections (`attach::host::start_attach`).
    pub fn set_attach_hub(&mut self, hub: std::sync::Arc<crate::attach::hub::AttachHub>) {
        hub.set_catalog(self.wm.host_view().scope_catalog());
        self.attach_hub = Some(hub);
    }

    pub(super) fn attach_reply_pub(&self, client: u64, code: crate::attach::msg::ErrorCode, message: String) {
        self.attach_reply(client, code, message);
    }

    fn attach_reply(&self, client: u64, code: crate::attach::msg::ErrorCode, message: String) {
        if let Some(h) = &self.attach_hub {
            h.reply(client, code, message);
        }
    }

    /// Applies queued attach-client input/`Act` through `WindowManager::apply`. Returns true if any ran.
    /// Pane-level refusals are answered to the originating client as `Error` messages.
    pub fn drain_attach_requests(&mut self) -> bool {
        use crate::attach::input::HostRequest;
        use crate::attach::msg::ErrorCode;
        let mut any = false;
        for _ in 0..MAX_REQUESTS_PER_TICK {
            let Some(req) = self.attach_requests.as_mut().and_then(|rx| rx.try_recv().ok()) else {
                break;
            };
            any = true;
            let is_act = matches!(req, HostRequest::Act { .. });
            let scope = self.attach_hub.as_ref().and_then(|h| match &req {
                HostRequest::PaneInput { client, .. } | HostRequest::Act { client, .. } => h.scope_of(*client),
            });
            let (client, action) = match req {
                HostRequest::PaneInput { client, pane, bytes } => {
                    if let Some(sc) = scope {
                        if !sc.allows_pane(pane) {
                            tracing::debug!(client, pane, session = %sc.session, "scoped attach input rejected");
                            self.attach_reply(client, ErrorCode::BadRequest, format!("pane #{pane} is outside attach scope"));
                            continue;
                        }
                        if let Err(why) = self.wm.pane_input_bytes_in_session(&sc.session, pane, &bytes) {
                            let code = if why.contains("read-only") { ErrorCode::ReadOnly } else { ErrorCode::BadRequest };
                            self.attach_reply(client, code, why);
                        }
                        continue;
                    }
                    if let Err(why) = self.wm.pane_input_allowed(pane) {
                        let code = if why.contains("read-only") { ErrorCode::ReadOnly } else { ErrorCode::BadRequest };
                        self.attach_reply(client, code, why);
                        continue;
                    }
                    (client, Action::PaneInputBytes { pane, bytes })
                }
                HostRequest::Act { client, action } => {
                    if let Some(sc) = scope {
                        if !sc.allows_action(&action) {
                            tracing::debug!(client, session = %sc.session, "scoped attach action rejected");
                            self.attach_reply(client, ErrorCode::BadRequest, "action is not permitted in scoped attach".into());
                            continue;
                        }
                        if sc.is_pane_scoped() {
                            tracing::debug!(client, session = %sc.session, "pane-scoped attach action rejected");
                            self.attach_reply(
                                client,
                                ErrorCode::BadRequest,
                                "actions are not supported for pane-scoped clients".into(),
                            );
                            continue;
                        }
                        if sc.session != self.wm.config().history_session {
                            tracing::debug!(client, session = %sc.session, "parked scoped attach action rejected");
                            self.attach_reply(
                                client,
                                ErrorCode::BadRequest,
                                format!("action not supported for background session '{}'", sc.session),
                            );
                            continue;
                        }
                    }
                    if let Some(why) = self.wm.config_write_denied(&action) {
                        tracing::debug!(client, why, "attach act refused");
                        self.attach_reply(client, ErrorCode::ReadOnly, format!("refused: {why}"));
                        continue;
                    }
                    (client, action)
                }
            };
            // A host never quits because a client asked; errors are surfaced in the status line.
            // The attach-origin flag makes `attach.kick` refuse anything an attach client sends.
            self.wm.set_attach_origin(is_act);
            let res = self.apply_with_policy(action, super::rpc::SnapshotPolicy::Confined);
            self.wm.set_attach_origin(false);
            if let Err(e) = res {
                tracing::debug!(error = %e, "attach request failed");
                self.attach_reply(client, ErrorCode::BadRequest, e);
            }
        }
        any
    }

    /// Applies the size owner's (debounced) resize via `Action::AttachResize`. Returns true if one ran.
    pub(super) fn attach_tick_pre(&mut self) -> bool {
        let Some(hub) = self.attach_hub.clone() else {
            return false;
        };
        let Some((cols, rows)) = hub.take_resize() else {
            return false;
        };
        if let Err(e) = self.apply_with_policy(Action::AttachResize { cols, rows }, super::rpc::SnapshotPolicy::Confined) {
            tracing::debug!(error = %e, "attach resize failed");
        }
        true
    }

    /// Publishes the frames every attached client diffs against; free when nobody is attached.
    pub(super) fn attach_publish(&mut self) {
        let Some(hub) = self.attach_hub.clone() else { return };
        let catalog = self.wm.host_view().scope_catalog();
        hub.set_catalog(catalog);
        if !hub.has_clients() {
            return;
        }
        hub.publish(self.wm.host_view().frames());
        for entry in hub.scoped_clients(false) {
            let frames = self.wm.host_view().frames_scoped(&entry.scope);
            hub.publish_scoped_frames(entry.id, frames);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::attach::hub::AttachHub;
    use crate::attach::input::HostRequest;
    use crate::attach::msg::{ErrorCode, HostMsg};
    use crate::attach::scope::ResolvedScope;
    use crate::wm::SplitDirection;
    use std::collections::BTreeSet;
    use std::sync::Arc;

    #[test]
    fn scoped_requests_block_out_of_scope_panes_and_global_actions() {
        let mut plane = AutomationControlPlane::new_headless(24, 80);
        let parked = plane.wm.config().history_session.clone();
        let p2 = plane.wm.split_focused(SplitDirection::Vertical).unwrap();
        plane.wm.switch_or_create_session("front").unwrap();
        let hub = Arc::new(AttachHub::new());
        let (tx, rx) = tokio::sync::mpsc::channel(8);
        plane.set_attach_hub(hub.clone());
        plane.set_attach_requests(rx);
        let scope = ResolvedScope { session: parked, pane_filter: Some(BTreeSet::from([p2])) };
        let mut joined = hub.join_scoped(42, scope, false, 80, 24).unwrap();
        tx.try_send(HostRequest::PaneInput { client: 42, pane: 1, bytes: b"nope".to_vec() }).unwrap();
        tx.try_send(HostRequest::Act { client: 42, action: Action::Quit }).unwrap();
        plane.drain_attach_requests();
        assert!(matches!(joined.replies.try_recv(), Ok(HostMsg::Error { code: ErrorCode::BadRequest, .. })));
        assert!(matches!(joined.replies.try_recv(), Ok(HostMsg::Error { code: ErrorCode::BadRequest, .. })));
        assert_eq!(plane.wm.config().history_session, "front");
    }

    #[test]
    fn set_attach_hub_populates_catalog_and_attach_publish_streams_scoped_frames() {
        let mut plane = AutomationControlPlane::new_headless(24, 80);
        let parked = plane.wm.config().history_session.clone();
        let p2 = plane.wm.split_focused(SplitDirection::Vertical).unwrap();
        plane.wm.switch_or_create_session("front").unwrap();
        let hub = Arc::new(AttachHub::new());
        plane.set_attach_hub(hub.clone());
        let cat = hub.catalog();
        assert_eq!(cat.active_session, "front");
        assert!(cat.sessions.contains_key(&parked));
        let scope = ResolvedScope { session: parked, pane_filter: Some(BTreeSet::from([p2])) };
        let joined = hub.join_scoped(43, scope, false, 60, 20).unwrap();
        plane.attach_publish();
        let pub_frames = joined.frames.borrow();
        let ids: Vec<_> = pub_frames.frames.panes.keys().copied().collect();
        assert_eq!(ids, vec![p2]);
        assert_eq!(pub_frames.size, Some((60, 20)));
        assert_eq!(plane.wm.config().history_session, "front");
    }

    #[test]
    fn parked_scoped_action_is_rejected_and_readonly_pane_input_reports_readonly() {
        let mut plane = AutomationControlPlane::new_headless(24, 80);
        let parked = plane.wm.config().history_session.clone();
        let p2 = plane.wm.split_focused(SplitDirection::Vertical).unwrap();
        plane.wm.pane_mut(p2).unwrap().set_read_only(true);
        plane.wm.switch_or_create_session("front").unwrap();
        let front_active = plane.wm.active_pane_id();
        let hub = Arc::new(AttachHub::new());
        let (tx, rx) = tokio::sync::mpsc::channel(8);
        plane.set_attach_hub(hub.clone());
        plane.set_attach_requests(rx);
        let scope = ResolvedScope { session: parked, pane_filter: Some(BTreeSet::from([p2])) };
        let mut joined = hub.join_scoped(44, scope, false, 80, 24).unwrap();
        tx.try_send(HostRequest::Act { client: 44, action: Action::CopyModeToggle }).unwrap();
        tx.try_send(HostRequest::PaneInput { client: 44, pane: p2, bytes: b"hi".to_vec() }).unwrap();
        plane.drain_attach_requests();
        assert!(matches!(joined.replies.try_recv(), Ok(HostMsg::Error { code: ErrorCode::BadRequest, .. })));
        assert!(matches!(joined.replies.try_recv(), Ok(HostMsg::Error { code: ErrorCode::ReadOnly, .. })));
        assert_eq!(plane.wm.config().history_session, "front");
        assert_eq!(plane.wm.active_pane_id(), front_active);
    }

    #[test]
    fn active_session_pane_scoped_actions_are_rejected_without_mutating_focus() {
        let mut plane = AutomationControlPlane::new_headless(24, 80);
        let active_session = plane.wm.config().history_session.clone();
        let p2 = plane.wm.split_focused(SplitDirection::Vertical).unwrap();
        let _ = plane.wm.apply(Action::FocusPane(1));
        assert_eq!(plane.wm.active_pane_id(), 1);
        let hub = Arc::new(AttachHub::new());
        let (tx, rx) = tokio::sync::mpsc::channel(8);
        plane.set_attach_hub(hub.clone());
        plane.set_attach_requests(rx);
        let scope = ResolvedScope { session: active_session, pane_filter: Some(BTreeSet::from([p2])) };
        let mut joined = hub.join_scoped(46, scope, false, 80, 24).unwrap();
        for action in [Action::CopyModeToggle, Action::Clear, Action::FocusPane(p2)] {
            tx.try_send(HostRequest::Act { client: 46, action }).unwrap();
        }
        plane.drain_attach_requests();
        for _ in 0..3 {
            assert!(matches!(joined.replies.try_recv(), Ok(HostMsg::Error { code: ErrorCode::BadRequest, .. })));
        }
        assert_eq!(plane.wm.active_pane_id(), 1);
    }
}
