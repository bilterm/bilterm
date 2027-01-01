//! `WindowManager` encapsulated methods for `DirectorState` and `ToolRegistry`.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use super::advisor;
use super::op::DirectorOp;
use super::types::{AdviceAction, BlockerSnapshot, PaneTargetKey};
use super::{DirectorState, RiskClass, ScanOutcome};
use crate::pane::{CompositePane, PaneId};
use crate::wm::tool_registry::op::ToolRegistryOp;
use crate::wm::{Modal, WindowManager};

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn validate_choice_input(choice: &str) -> Result<(), String> {
    if choice.contains(['\r', '\n', '\0']) {
        return Err("refused: choice contains forbidden control character".to_string());
    }
    Ok(())
}

fn resolve_choice_payload(snap: Option<&BlockerSnapshot>, choice: &str) -> Result<String, String> {
    validate_choice_input(choice)?;
    if let Some(s) = snap
        && let Some(m) = s
            .parsed_choices
            .iter()
            .find(|p| p.key.eq_ignore_ascii_case(choice))
    {
        return Ok(m.payload.clone());
    }
    Ok(format!("{choice}\r"))
}

fn scan_entry(
    director: &mut DirectorState,
    key: PaneTargetKey,
    pane: &CompositePane,
    pane_key: String,
    coords: String,
    now_ms: u64,
    force: bool,
) -> bool {
    if force {
        director.scanner.forget_key(&key);
    } else if !director.scanner.stamp_changed(&key, pane) {
        return false;
    }
    let prev = director.snapshots.get(&key);
    match director.scanner.scan_if_changed(
        &mut director.tools,
        key.clone(),
        pane,
        pane_key,
        coords,
        now_ms,
        prev,
    ) {
        ScanOutcome::Unchanged => false,
        ScanOutcome::Blocked(snap) => {
            let changed = director.snapshots.get(&key) != Some(&snap);
            director.upsert_snapshot(snap);
            changed
        }
        ScanOutcome::Cleared => {
            director.emitted_blockers.remove(&key);
            director.snapshots.remove(&key).is_some()
        }
    }
}

impl WindowManager {
    pub fn director(&self) -> &DirectorState {
        &self.director
    }

    pub fn director_mut(&mut self) -> &mut DirectorState {
        &mut self.director
    }

    pub fn is_director_console_visible(&self) -> bool {
        matches!(self.modal, Modal::DirectorConsole) || self.director.window.active
    }

    pub(crate) fn clear_director_reply(&mut self) {
        self.director.console.reply_open = false;
        self.director.console.reply_text.clear();
    }

    /// Returns true iff `key` refers to a local writable pane currently under `!ECHO LOCK`
    /// whose live prompt hash matches `expected_hash` (blocks stale password overrides).
    pub(crate) fn is_live_echo_lock_matching(&self, key: &PaneTargetKey, expected_hash: u64) -> bool {
        if key.0 != "local" {
            return false;
        }
        let pane = if key.1 == self.config.history_session {
            self.panes.get(&key.2)
        } else {
            self.window_manage
                .background_sessions
                .get(&key.1)
                .and_then(|bg| bg.panes.get(&key.2))
        };
        let Some(pane) = pane else {
            return false;
        };
        if pane.is_read_only() || !pane.is_injection_password_locked() {
            return false;
        }
        let (tail, _) = super::scanner::extract_prompt_tail(pane);
        super::scanner::fnv1a_prompt_hash(&tail, &crate::wm::tool_registry::BlockerKind::SudoPassword)
            == expected_hash
    }

    /// Merges `[agents.*]` and `[tools.*]` from `self.config` into `ToolRegistry`.
    pub fn director_sync_config(&mut self) -> Vec<String> {
        self.director
            .tools
            .merge_config(&self.config.agents, &self.config.tools)
    }

    pub fn director_on_pane_removed(&mut self, id: PaneId) {
        let session = self.config.history_session.clone();
        self.director.tools.remove_pane_in(&session, id);
        // Preserve empty-session ("", id) binding belonging to the real active session
        // when a parked session is temporarily activated.
        if !self.window_manage.borrowed_active {
            self.director.tools.remove_pane(id);
        }
        let key = ("local".to_string(), session, id);
        self.director.snapshots.remove(&key);
        self.director.emitted_blockers.remove(&key);
        self.director.scanner.forget_key(&key);
        self.director.advice_requests.remove(&key);
        self.director.console.multi_select.remove(&key);
    }

    pub fn take_director_blocker_events(&mut self) -> Vec<super::DirectorBlockerEvent> {
        std::mem::take(&mut self.director.pending_blocker_events)
    }

    /// Builds `AdviceRecentContext` from the target pane's last OSC-133 command block (if local).
    pub fn director_recent_context(&self, target: &PaneTargetKey) -> advisor::AdviceRecentContext {
        if target.0 != "local" {
            return advisor::AdviceRecentContext::default();
        }
        let pane = if target.1 == self.config.history_session {
            self.panes.get(&target.2)
        } else {
            self.window_manage
                .background_sessions
                .get(&target.1)
                .and_then(|bg| bg.panes.get(&target.2))
        };
        let Some(pane) = pane else {
            return advisor::AdviceRecentContext::default();
        };
        let last_command = pane
            .vt()
            .command_blocks()
            .last()
            .map(|b| b.command.clone())
            .filter(|s| !s.is_empty());
        advisor::AdviceRecentContext {
            last_command,
            cwd: None,
            git_branch: None,
        }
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
        let changed = self.refresh_director_snapshots_inner(false, due);
        self.director.dirty_active = false;
        self.is_director_console_visible() && changed
    }

    /// Scans active `self.panes` and a bounded batch (or all, when `force_all`) of parked
    /// `self.window_manage.background_sessions`.
    pub fn refresh_director_snapshots(&mut self, force_all: bool) {
        let _ = self.refresh_director_snapshots_inner(force_all, true);
    }

    fn refresh_director_snapshots_inner(&mut self, force_all: bool, sweep_parked: bool) -> bool {
        let now_ms = now_epoch_ms();
        let active_session = self.config.history_session.clone();
        let mut live_local = BTreeSet::new();
        let mut changed = false;

        let active_ids: Vec<PaneId> = self.panes.keys().copied().collect();
        for id in active_ids {
            let key = ("local".to_string(), active_session.clone(), id);
            live_local.insert(key.clone());
            let pk = self.pane_key(id).unwrap_or_default();
            let coords = self
                .coord_of(id)
                .and_then(|c| c.format(crate::wm::coordinates::CoordDisplayStyle::DaemonTuple))
                .unwrap_or_else(|| format!("D0:(W0,{active_session},Y{id},P{id})"));
            if let Some(pane) = self.panes.get(&id) {
                changed |= scan_entry(&mut self.director, key, pane, pk, coords, now_ms, force_all);
            }
        }

        if sweep_parked || force_all {
            let session_names: Vec<String> = self
                .window_manage
                .background_sessions
                .keys()
                .cloned()
                .collect();
            let range = if force_all {
                0..session_names.len()
            } else {
                self.director
                    .scanner
                    .next_parked_slice(session_names.len(), self.config.director.sweep_batch_sessions)
            };
            for s_name in &session_names[range] {
                let Some(bg) = self.window_manage.background_sessions.get(s_name) else {
                    continue;
                };
                for (&id, pane) in &bg.panes {
                    let key = ("local".to_string(), s_name.clone(), id);
                    live_local.insert(key.clone());
                    let coords = format!("D0:(W0,{s_name},Y{id},P{id})");
                    changed |= scan_entry(
                        &mut self.director,
                        key,
                        pane,
                        format!("parked.{s_name}.{id}"),
                        coords,
                        now_ms,
                        force_all,
                    );
                }
            }
            self.director.scanner.last_sweep_ms = now_ms;
        }

        if force_all {
            self.director
                .snapshots
                .retain(|k, _| k.0 != "local" || live_local.contains(k));
            self.director
                .emitted_blockers
                .retain(|k, _| k.0 != "local" || live_local.contains(k));
            self.director
                .scanner
                .retain_origin_keys("local", &live_local);
        }
        changed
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
        // The console's keys call this directly, so the write gate is asked here too.
        if self.is_api_origin()
            && let Some(why) = self.config_write_denied(&crate::action::Action::Director(op.clone()))
        {
            return Err(why);
        }
        let now_ms = now_epoch_ms();
        let out = match op {
            DirectorOp::Open => {
                self.clear_director_reply();
                self.refresh_director_snapshots(true);
                if self.director.window.active {
                    self.director.window.focused = true;
                } else {
                    self.modal = Modal::DirectorConsole;
                }
                serde_json::json!({ "open": true, "floating": self.director.window.active }).to_string()
            }
            DirectorOp::Close => {
                self.clear_director_reply();
                if matches!(self.modal, Modal::DirectorConsole) {
                    self.modal = Modal::None;
                }
                self.close_director_window();
                serde_json::json!({ "open": false }).to_string()
            }
            DirectorOp::Toggle => {
                self.clear_director_reply();
                if self.is_director_console_visible() {
                    if matches!(self.modal, Modal::DirectorConsole) {
                        self.modal = Modal::None;
                    }
                    self.close_director_window();
                } else {
                    self.refresh_director_snapshots(true);
                    self.modal = Modal::DirectorConsole;
                }
                serde_json::json!({ "open": self.is_director_console_visible() }).to_string()
            }
            DirectorOp::Float => {
                self.clear_director_reply();
                self.refresh_director_snapshots(true);
                self.open_director_window();
                serde_json::json!({ "open": true, "floating": true }).to_string()
            }
            DirectorOp::Unfloat => {
                self.clear_director_reply();
                if self.director.window.active {
                    self.close_director_window();
                    self.modal = Modal::DirectorConsole;
                }
                serde_json::json!({ "open": self.is_director_console_visible(), "floating": false }).to_string()
            }
            DirectorOp::Move { pos } => {
                self.set_director_window_pos(pos);
                serde_json::json!({ "floating": self.director.window.active, "x": pos.map(|p| p[0]), "y": pos.map(|p| p[1]) })
                    .to_string()
            }
            DirectorOp::Size { size } => {
                self.set_director_window_size(size);
                serde_json::json!({ "floating": self.director.window.active, "w": size.map(|s| s[0]), "h": size.map(|s| s[1]) })
                    .to_string()
            }
            DirectorOp::Status => {
                let count = self.director.queue_sorted("", now_ms, false).len();
                serde_json::json!({
                    "open": self.is_director_console_visible(),
                    "floating": self.director.window.active,
                    "blocked_count": count,
                    "total_snapshots": self.director.snapshots.len(),
                    "daemons": self.director.daemon_health,
                })
                .to_string()
            }
            DirectorOp::Queue { filter, include_snoozed } => {
                self.refresh_director_snapshots(true);
                let f = filter.unwrap_or_default();
                let items: Vec<BlockerSnapshot> = self
                    .director
                    .queue_sorted(&f, now_ms, include_snoozed)
                    .into_iter()
                    .map(advisor::redact_inspect_snapshot)
                    .collect();
                serde_json::to_string(&serde_json::json!({
                    "items": items,
                    "daemons": self.director.daemon_health,
                }))
                .map_err(|e| e.to_string())?
            }
            DirectorOp::Inspect { key } => {
                let snap = self.director.snapshots.get(&key).ok_or_else(|| {
                    format!("snapshot not found for {}:{}:{}", key.0, key.1, key.2)
                })?;
                let ctx = self.director_recent_context(&key);
                let val = advisor::redacted_inspect_json(snap, ctx);
                serde_json::to_string(&val).map_err(|e| e.to_string())?
            }
            DirectorOp::Unblock { key, choice, text, force_echo_lock } => {
                let learn_label = super::learning_ops::unblock_label(choice.as_deref(), text.as_deref());
                let payload = match (text, choice) {
                    (Some(t), _) => {
                        if t.contains('\0') {
                            return Err("refused: text contains NUL byte".to_string());
                        }
                        format!("{t}\r")
                    }
                    (None, Some(c)) => {
                        resolve_choice_payload(self.director.snapshots.get(&key), &c)?
                    }
                    (None, None) => return Err("unblock requires 'choice' or 'text'".to_string()),
                };
                self.send_unblock_payload(&key, payload.as_bytes(), force_echo_lock)?;
                self.learning_record_unblock(&key, &learn_label);
                serde_json::json!({ "status": "sent", "origin": key.0, "session": key.1, "pane_id": key.2 }).to_string()
            }
            DirectorOp::BatchUnblock { keys, choice } => {
                validate_choice_input(&choice)?;
                let mut sent = Vec::new();
                let mut refused = Vec::new();
                for k in keys {
                    let Some(snap) = self.director.snapshots.get(&k) else {
                        refused.push(format!(
                            "{}:{}:{}: refused: no blocker snapshot",
                            k.0, k.1, k.2
                        ));
                        continue;
                    };
                    let payload = match resolve_choice_payload(Some(snap), &choice) {
                        Ok(p) => p,
                        Err(e) => {
                            refused.push(format!("{}:{}:{}: {e}", k.0, k.1, k.2));
                            continue;
                        }
                    };
                    match self.send_unblock_payload(&k, payload.as_bytes(), false) {
                        Ok(()) => {
                            self.learning_record_unblock(&k, &format!("choice:{choice}"));
                            sent.push(format!("{}:{}:{}", k.0, k.1, k.2));
                        }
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
                let snap = self.director.snapshots.get_mut(&key).ok_or_else(|| {
                    format!("snapshot not found for {}:{}:{}", key.0, key.1, key.2)
                })?;
                snap.snoozed_until_ms = Some(now_ms.saturating_add(dur.saturating_mul(1000)));
                serde_json::json!({ "status": "snoozed", "secs": dur }).to_string()
            }
            DirectorOp::SetAdvice { target, prompt_hash, proposals } => {
                let attached = self.director.set_advice(&target, prompt_hash, proposals)?;
                let (status, msg) = if attached {
                    ("advice_attached", "advice attached")
                } else {
                    ("stale_advice_ignored", "stale advice ignored")
                };
                self.director.console.last_message = Some(msg.to_string());
                serde_json::json!({ "status": status, "attached": attached }).to_string()
            }
            DirectorOp::ClearAdvice { target } => {
                self.director.clear_advice(&target)?;
                self.director.console.last_message = Some("advice cleared".to_string());
                serde_json::json!({ "status": "advice_cleared" }).to_string()
            }
            DirectorOp::RequestAdvice { target } => {
                let target = target
                    .or_else(|| self.director.selected_target())
                    .ok_or_else(|| "no blocker selected for advice request".to_string())?;
                let queued = self.director.request_advice(&target)?;
                let (status, msg) = if queued {
                    ("queued", "advice requested")
                } else {
                    ("skipped_echo_lock", "!ECHO locked: advice skipped")
                };
                self.director.console.last_message = Some(msg.to_string());
                serde_json::json!({ "status": status, "queued": queued }).to_string()
            }
            DirectorOp::AcceptTopAdvice => {
                let target = self
                    .director
                    .selected_target()
                    .ok_or_else(|| "no blocker selected".to_string())?;
                let snap = self.director.snapshots.get(&target).cloned().ok_or_else(|| {
                    format!("snapshot not found for {}:{}:{}", target.0, target.1, target.2)
                })?;
                let prop = advisor::top_proposal(&snap)
                    .cloned()
                    .ok_or_else(|| "no advice proposal attached".to_string())?;
                if advisor::can_auto_accept(&snap, &prop) {
                    match prop.action {
                        AdviceAction::SendChoice(ref choice) => {
                            let payload = resolve_choice_payload(Some(&snap), choice)?;
                            self.send_unblock_payload(&target, payload.as_bytes(), false)?;
                        }
                        AdviceAction::SendText(ref text) => {
                            if text.contains('\0') {
                                return Err("refused: text contains NUL byte".to_string());
                            }
                            let payload = format!("{text}\r");
                            self.send_unblock_payload(&target, payload.as_bytes(), false)?;
                        }
                        AdviceAction::Interrupt => {
                            self.send_unblock_payload(&target, b"\x03", false)?;
                        }
                        AdviceAction::EscalateHuman => unreachable!("excluded by can_auto_accept"),
                    }
                    self.director.console.last_message = Some("advice accepted".to_string());
                    serde_json::json!({ "status": "accepted", "id": prop.id }).to_string()
                } else {
                    let warning = if snap.password_locked {
                        "!ECHO locked"
                    } else if snap.read_only {
                        "read-only PROT"
                    } else if prop.risk_class == RiskClass::Destructive {
                        "warning: confirm manually (destructive)"
                    } else if prop.risk_class == RiskClass::SecretInput {
                        "warning: confirm manually (secret input)"
                    } else if prop.risk_class == RiskClass::Unknown {
                        "warning: confirm manually (unknown risk)"
                    } else {
                        "escalated to human"
                    };
                    self.director.console.reply_open = true;
                    self.director.console.reply_text = prop.payload.clone();
                    self.director.console.last_message = Some(warning.to_string());
                    serde_json::json!({ "status": "review_required", "warning": warning, "id": prop.id }).to_string()
                }
            }
            DirectorOp::CopyTopAdviceToReply => {
                let target = self
                    .director
                    .selected_target()
                    .ok_or_else(|| "no blocker selected".to_string())?;
                let snap = self.director.snapshots.get(&target).ok_or_else(|| {
                    format!("snapshot not found for {}:{}:{}", target.0, target.1, target.2)
                })?;
                let prop = advisor::top_proposal(snap)
                    .ok_or_else(|| "no advice proposal attached".to_string())?;
                let payload = prop.payload.clone();
                self.director.console.reply_open = true;
                self.director.console.reply_text = payload;
                self.director.console.last_message = Some("advice copied to reply".to_string());
                serde_json::json!({ "status": "copied" }).to_string()
            }
            DirectorOp::Learning(op) => self.director_learning_apply(op)?,
        };
        self.set_command_data(out.clone());
        Ok(out)
    }

    fn send_unblock_payload(
        &mut self,
        key: &PaneTargetKey,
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
        // `force_echo_lock` is this route's own override.
        let _echo = crate::pane::api_write::waive_echo_lock(key.2, force_echo_lock);
        pane.write_to_pty(bytes).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
#[path = "apply_tests.rs"]
mod tests;
