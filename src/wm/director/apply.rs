//! `WindowManager` encapsulated methods for `DirectorState` and `ToolRegistry`.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use super::op::DirectorOp;
use super::types::BlockerSnapshot;
use super::{DirectorState, ScanOutcome};
use crate::pane::{CompositePane, PaneId};
use crate::wm::tool_registry::op::ToolRegistryOp;
use crate::wm::{Modal, WindowManager};

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

impl WindowManager {
    pub fn director(&self) -> &DirectorState {
        &self.director
    }

    pub fn director_mut(&mut self) -> &mut DirectorState {
        &mut self.director
    }

    pub fn is_director_console_visible(&self) -> bool {
        matches!(self.modal, Modal::DirectorConsole)
    }

    pub fn director_on_pane_removed(&mut self, id: PaneId) {
        let session = self.config.history_session.clone();
        self.director.tools.remove_pane_in(&session, id);
        self.director.tools.remove_pane(id);
        let key = ("local".to_string(), session, id);
        self.director.snapshots.remove(&key);
        self.director.scanner.forget_key(&key);
        self.director.console.multi_select.remove(&key);
    }

    pub fn tick_director(&mut self, _now: Instant) -> bool {
        if !self.config.director.enabled {
            return false;
        }
        let now_ms = now_epoch_ms();
        let interval = self.config.director.sweep_interval_ms;
        let due = now_ms.saturating_sub(self.director.scanner.last_sweep_ms) >= interval;
        if !self.director.dirty_active && !due {
            return false;
        }
        let before = self.director.snapshots.len();
        self.refresh_director_snapshots(false);
        self.director.dirty_active = false;
        self.is_director_console_visible() && (due || self.director.snapshots.len() != before)
    }

    /// Scans active `self.panes` and a bounded batch (or all, when `force_all`) of parked
    /// `self.window_manage.background_sessions`.
    pub fn refresh_director_snapshots(&mut self, force_all: bool) {
        let now_ms = now_epoch_ms();
        let active_session = self.config.history_session.clone();
        let mut live_local = BTreeSet::new();

        for (&id, pane) in &self.panes {
            let key = ("local".to_string(), active_session.clone(), id);
            live_local.insert(key.clone());
            if !force_all && !self.director.scanner.stamp_changed(&key, pane) {
                continue;
            }
            let pk = self.pane_key(id).unwrap_or_default();
            let coords = self
                .coord_of(id)
                .and_then(|c| c.format(crate::wm::coordinates::CoordDisplayStyle::DaemonTuple))
                .unwrap_or_else(|| format!("D0:(W0,{active_session},Y{id},P{id})"));
            let prev = self.director.snapshots.get(&key);
            match self.director.scanner.scan_if_changed(
                &mut self.director.tools,
                key.clone(),
                pane,
                pk,
                coords,
                now_ms,
                prev,
            ) {
                ScanOutcome::Unchanged => {}
                ScanOutcome::Blocked(snap) => {
                    self.director.snapshots.insert(key, snap);
                }
                ScanOutcome::Cleared => {
                    self.director.snapshots.remove(&key);
                }
            }
        }

        let session_names: Vec<String> = self.window_manage.background_sessions.keys().cloned().collect();
        let range = if force_all {
            0..session_names.len()
        } else {
            self.director
                .scanner
                .next_parked_slice(session_names.len(), self.config.director.sweep_batch_sessions)
        };
        for s_name in &session_names[range] {
            let Some(bg) = self.window_manage.background_sessions.get(s_name) else { continue };
            for (&id, pane) in &bg.panes {
                let key = ("local".to_string(), s_name.clone(), id);
                live_local.insert(key.clone());
                if !force_all && !self.director.scanner.stamp_changed(&key, pane) {
                    continue;
                }
                let coords = format!("D0:(W0,{s_name},Y{id},P{id})");
                let prev = self.director.snapshots.get(&key);
                match self.director.scanner.scan_if_changed(
                    &mut self.director.tools,
                    key.clone(),
                    pane,
                    format!("parked.{s_name}.{id}"),
                    coords,
                    now_ms,
                    prev,
                ) {
                    ScanOutcome::Unchanged => {}
                    ScanOutcome::Blocked(snap) => {
                        self.director.snapshots.insert(key, snap);
                    }
                    ScanOutcome::Cleared => {
                        self.director.snapshots.remove(&key);
                    }
                }
            }
        }

        if force_all {
            self.director.snapshots.retain(|k, _| k.0 != "local" || live_local.contains(k));
            self.director.scanner.retain_origin_keys("local", &live_local);
        }
        self.director.scanner.last_sweep_ms = now_ms;
    }

    pub fn tool_registry_apply(&mut self, op: ToolRegistryOp) -> Result<String, String> {
        let out = match op {
            ToolRegistryOp::Register { tool } => {
                let id = tool.id.clone();
                self.director.tools.register_runtime(tool)?;
                serde_json::json!({ "status": "registered", "id": id }).to_string()
            }
            ToolRegistryOp::Unregister { id } => {
                let removed = self.director.tools.unregister_runtime(&id)?;
                serde_json::json!({ "status": if removed { "unregistered" } else { "not_found" }, "id": id }).to_string()
            }
            ToolRegistryOp::List => {
                let items: Vec<_> = self.director.tools.list().into_iter().cloned().collect();
                serde_json::to_string(&serde_json::json!({ "tools": items }))
                    .map_err(|e| e.to_string())?
            }
            ToolRegistryOp::Bind { pane_id, tool_id, registered_by } => {
                let pid = pane_id.unwrap_or_else(|| self.active_pane_id());
                let active_session = self.config.history_session.clone();
                self.director.tools.bind_pinned_in(
                    &active_session,
                    pid,
                    &tool_id,
                    registered_by,
                    BTreeMap::new(),
                )?;
                serde_json::json!({ "status": "bound", "pane_id": pid, "tool_id": tool_id }).to_string()
            }
            ToolRegistryOp::Unbind { pane_id } => {
                let pid = pane_id.unwrap_or_else(|| self.active_pane_id());
                let active_session = self.config.history_session.clone();
                let removed = self.director.tools.unbind_in(&active_session, pid);
                serde_json::json!({ "status": if removed { "unbound" } else { "not_bound" }, "pane_id": pid }).to_string()
            }
            ToolRegistryOp::Status => serde_json::json!({
                "total": self.director.tools.list().len(),
                "runtime": self.director.tools.runtime_count(),
            })
            .to_string(),
        };
        self.set_command_data(out.clone());
        Ok(out)
    }

    pub fn director_apply(&mut self, op: DirectorOp) -> Result<String, String> {
        let now_ms = now_epoch_ms();
        let out = match op {
            DirectorOp::Open => {
                self.refresh_director_snapshots(true);
                self.modal = Modal::DirectorConsole;
                serde_json::json!({ "open": true }).to_string()
            }
            DirectorOp::Close => {
                if matches!(self.modal, Modal::DirectorConsole) {
                    self.modal = Modal::None;
                }
                serde_json::json!({ "open": false }).to_string()
            }
            DirectorOp::Toggle => {
                if self.is_director_console_visible() {
                    self.modal = Modal::None;
                } else {
                    self.refresh_director_snapshots(true);
                    self.modal = Modal::DirectorConsole;
                }
                serde_json::json!({ "open": self.is_director_console_visible() }).to_string()
            }
            DirectorOp::Status => {
                let count = self.director.queue_sorted("", now_ms, false).len();
                serde_json::json!({
                    "open": self.is_director_console_visible(),
                    "blocked_count": count,
                    "total_snapshots": self.director.snapshots.len(),
                    "daemons": self.director.daemon_health,
                })
                .to_string()
            }
            DirectorOp::Queue { filter, include_snoozed } => {
                self.refresh_director_snapshots(true);
                let f = filter.unwrap_or_default();
                let items: Vec<&BlockerSnapshot> = self.director.queue_sorted(&f, now_ms, include_snoozed);
                serde_json::to_string(&serde_json::json!({
                    "items": items,
                    "daemons": self.director.daemon_health,
                }))
                .map_err(|e| e.to_string())?
            }
            DirectorOp::Inspect { key } => {
                let snap = self
                    .director
                    .snapshots
                    .get(&key)
                    .ok_or_else(|| format!("snapshot not found for {}:{}:{}", key.0, key.1, key.2))?;
                serde_json::to_string(snap).map_err(|e| e.to_string())?
            }
            DirectorOp::Unblock { key, choice, text, force_echo_lock } => {
                let payload = match (text, choice) {
                    (Some(t), _) => format!("{t}\r"),
                    (None, Some(c)) => {
                        if let Some(snap) = self.director.snapshots.get(&key)
                            && let Some(m) = snap.parsed_choices.iter().find(|p| p.key.eq_ignore_ascii_case(&c))
                        {
                            m.payload.clone()
                        } else {
                            format!("{c}\r")
                        }
                    }
                    (None, None) => return Err("unblock requires 'choice' or 'text'".to_string()),
                };
                self.send_unblock_payload(&key, payload.as_bytes(), force_echo_lock)?;
                serde_json::json!({ "status": "sent", "origin": key.0, "session": key.1, "pane_id": key.2 }).to_string()
            }
            DirectorOp::BatchUnblock { keys, choice } => {
                let payload = format!("{choice}\r");
                let mut sent = Vec::new();
                let mut refused = Vec::new();
                for k in keys {
                    match self.send_unblock_payload(&k, payload.as_bytes(), false) {
                        Ok(()) => sent.push(format!("{}:{}:{}", k.0, k.1, k.2)),
                        Err(e) => refused.push(format!("{}:{}:{}: {e}", k.0, k.1, k.2)),
                    }
                }
                if !refused.is_empty() && sent.is_empty() {
                    return Err(format!("batch unblock refused: {}", refused.join("; ")));
                }
                serde_json::json!({ "sent": sent, "refused": refused }).to_string()
            }
            DirectorOp::Snooze { key, secs } => {
                let dur = secs.unwrap_or(self.config.director.snooze_default_secs);
                let snap = self
                    .director
                    .snapshots
                    .get_mut(&key)
                    .ok_or_else(|| format!("snapshot not found for {}:{}:{}", key.0, key.1, key.2))?;
                snap.snoozed_until_ms = Some(now_ms.saturating_add(dur.saturating_mul(1000)));
                serde_json::json!({ "status": "snoozed", "secs": dur }).to_string()
            }
            DirectorOp::SetAdvice { target, prompt_hash, proposals } => {
                self.director.set_advice(&target, prompt_hash, proposals)?;
                serde_json::json!({ "status": "advice_attached" }).to_string()
            }
        };
        self.set_command_data(out.clone());
        Ok(out)
    }

    fn send_unblock_payload(
        &mut self,
        key: &super::types::PaneTargetKey,
        bytes: &[u8],
        force_echo_lock: bool,
    ) -> Result<(), String> {
        if key.0 != "local" {
            return Err(format!(
                "federated unblock for '{}' requires daemon RPC forwarding",
                key.0
            ));
        }
        let active_session = self.config.history_session.clone();
        let pane: &mut CompositePane = if key.1 == active_session {
            self.panes
                .get_mut(&key.2)
                .ok_or_else(|| format!("pane #{} not found in active session", key.2))?
        } else {
            self.window_manage
                .background_sessions
                .get_mut(&key.1)
                .and_then(|bg| bg.panes.get_mut(&key.2))
                .ok_or_else(|| format!("parked pane {}:{} not found", key.1, key.2))?
        };
        if pane.is_read_only() {
            return Err("refused: pane is read-only (PROT)".to_string());
        }
        if pane.is_injection_password_locked() && !force_echo_lock {
            return Err("refused: pane is password-locked (!ECHO LOCK)".to_string());
        }
        pane.write_to_pty(bytes).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::Action;
    use crate::wm::director::types::{AdviceAction, AdviceProposal};
    use crate::wm::tool_registry::{BlockerKind, RiskClass, ToolDescriptor, ToolKind};

    #[test]
    fn batch_unblock_refuses_password_locked_and_read_only_panes() {
        let mut wm = WindowManager::new_headless(24, 80);
        let id = wm.active_pane_id();
        wm.pane_mut(id)
            .unwrap()
            .process_pty_output(b"[sudo] password for root:\r\n");
        wm.pane_mut(id).unwrap().set_read_only(true);
        wm.refresh_director_snapshots(true);

        let session = wm.config().history_session.clone();
        let pane_key = wm.pane_key(id).unwrap_or_default();
        let key = ("local".to_string(), session.clone(), id);
        wm.director_mut().snapshots.insert(
            key.clone(),
            BlockerSnapshot {
                origin: "local".into(),
                session,
                pane_id: id,
                pane_key,
                coords: "D0:(W0,main,Y1,P1)".into(),
                tool_id: None,
                binding_kind: "auto".into(),
                state: "blocked".into(),
                blocker_kind: BlockerKind::SudoPassword,
                password_locked: true,
                read_only: true,
                prompt_tail: vec!["[sudo] password for root:".into()],
                prompt_hash: 1,
                parsed_choices: vec![],
                blocked_since_ms: 1,
                snoozed_until_ms: None,
                advice: vec![],
            },
        );

        let err = wm
            .director_apply(DirectorOp::BatchUnblock {
                keys: vec![key.clone()],
                choice: "y".into(),
            })
            .unwrap_err();
        assert!(err.contains("refused"), "{err}");

        let err_single = wm
            .director_apply(DirectorOp::Unblock {
                key: key.clone(),
                choice: Some("y".into()),
                text: None,
                force_echo_lock: false,
            })
            .unwrap_err();
        assert!(
            err_single.contains("PROT") || err_single.contains("ECHO"),
            "{err_single}"
        );

        let err_force_ro = wm
            .director_apply(DirectorOp::Unblock {
                key,
                choice: Some("y".into()),
                text: None,
                force_echo_lock: true,
            })
            .unwrap_err();
        assert!(err_force_ro.contains("PROT"), "{err_force_ro}");
    }

    #[test]
    fn modal_director_console_toggle_is_mutually_exclusive() {
        let mut wm = WindowManager::new_headless(24, 80);
        wm.apply(Action::HelpToggle).unwrap();
        assert!(wm.is_help_visible());
        wm.apply(Action::Director(DirectorOp::Open)).unwrap();
        assert!(wm.is_director_console_visible());
        assert!(
            !wm.is_help_visible(),
            "Modal::DirectorConsole must replace Help"
        );
        wm.apply(Action::Director(DirectorOp::Toggle)).unwrap();
        assert!(!wm.is_director_console_visible());
    }

    #[test]
    fn tool_registry_bind_uses_active_session_and_removal_cleans_state() {
        let mut wm = WindowManager::new_headless(24, 80);
        let id = wm.active_pane_id();
        let session = wm.config().history_session.clone();
        wm.tool_registry_apply(ToolRegistryOp::Bind {
            pane_id: Some(id),
            tool_id: "pi".into(),
            registered_by: "test".into(),
        })
        .unwrap();
        assert_eq!(
            wm.director().tools().binding_in(&session, id).map(|b| b.kind_str()),
            Some("pinned")
        );
        wm.pane_mut(id)
            .unwrap()
            .process_pty_output(b"Do you want to proceed? [y/N]\r\n");
        wm.refresh_director_snapshots(true);
        let key = ("local".to_string(), session.clone(), id);
        let snap = wm.director().snapshots().get(&key).expect("blocked snapshot");
        assert_eq!(snap.tool_id.as_deref(), Some("pi"));
        assert_eq!(snap.binding_kind, "pinned");

        wm.director_mut().console.multi_select.insert(key.clone());
        wm.director_on_pane_removed(id);
        assert!(wm.director().tools().binding_in(&session, id).is_none());
        assert!(!wm.director().snapshots().contains_key(&key));
        assert!(!wm.director().console.multi_select.contains(&key));
    }

    #[test]
    fn tick_director_respects_enabled_and_dirty_flag() {
        let mut wm = WindowManager::new_headless(24, 80);
        let id = wm.active_pane_id();
        let now = Instant::now();
        wm.config_mut().director.enabled = false;
        wm.director_mut().mark_active_dirty();
        assert!(!wm.tick_director(now));

        wm.config_mut().director.enabled = true;
        wm.pane_mut(id)
            .unwrap()
            .process_pty_output(b"Do you want to proceed? [y/N]\r\n");
        wm.director_mut().mark_active_dirty();
        wm.apply(Action::Director(DirectorOp::Open)).unwrap();
        assert!(wm.is_director_console_visible());
        wm.director_mut().snapshots.clear();
        let key = ("local".into(), wm.config().history_session.clone(), id);
        wm.director_mut().scanner.forget_key(&key);
        wm.director_mut().mark_active_dirty();
        assert!(wm.tick_director(now));
        assert!(!wm.director().dirty_active);
    }

    #[test]
    fn director_ops_and_tool_crud_round_trip() {
        let mut wm = WindowManager::new_headless(24, 80);
        let id = wm.active_pane_id();
        let session = wm.config().history_session.clone();
        let key = ("local".to_string(), session.clone(), id);

        let tool = ToolDescriptor {
            id: "my-tool".into(),
            label: "My Tool".into(),
            kind: ToolKind::Custom,
            match_argv: vec!["my-tool".into()],
            match_titles: vec![],
            match_env: vec![],
            working_patterns: vec![],
            blocked_patterns: vec![],
            error_patterns: vec![],
            approval_rules: vec![],
            supports_osc133: false,
            supports_resume: false,
        };
        wm.tool_registry_apply(ToolRegistryOp::Register { tool }).unwrap();
        wm.tool_registry_apply(ToolRegistryOp::Bind {
            pane_id: None,
            tool_id: "my-tool".into(),
            registered_by: "rpc".into(),
        })
        .unwrap();
        assert!(wm.tool_registry_apply(ToolRegistryOp::List).unwrap().contains("my-tool"));
        assert!(wm.tool_registry_apply(ToolRegistryOp::Status).unwrap().contains("\"runtime\":1"));
        wm.tool_registry_apply(ToolRegistryOp::Unbind { pane_id: None }).unwrap();
        wm.tool_registry_apply(ToolRegistryOp::Unregister { id: "my-tool".into() }).unwrap();

        wm.pane_mut(id)
            .unwrap()
            .process_pty_output(b"Do you want to proceed? [y/N]\r\n");
        let q = wm
            .director_apply(DirectorOp::Queue { filter: None, include_snoozed: false })
            .unwrap();
        assert!(q.contains("proceed"));
        let inspected = wm.director_apply(DirectorOp::Inspect { key: key.clone() }).unwrap();
        let hash = wm.director().snapshots().get(&key).unwrap().prompt_hash;
        assert!(inspected.contains("proceed"));

        let op = DirectorOp::SetAdvice {
            target: key.clone(),
            prompt_hash: hash,
            proposals: vec![AdviceProposal {
                id: "p1".into(),
                rank: 1,
                action: AdviceAction::SendChoice("y".into()),
                payload: "y".into(),
                confidence: 0.9,
                risk_class: RiskClass::SafeRead,
                rationale: "ok".into(),
                source: "test".into(),
                created_at_ms: 1,
            }],
        };
        assert_eq!(op, op.clone());
        wm.director_apply(op).unwrap();
        wm.director_apply(DirectorOp::Snooze { key, secs: Some(60) }).unwrap();
        let st = wm.director_apply(DirectorOp::Status).unwrap();
        assert!(st.contains("\"blocked_count\":0"));
    }
}
