//! Director state: cached `BlockerSnapshot`s, `ToolRegistry`, federation health, and console UI state.

pub mod federation;
pub mod learner;
pub mod learning_ops;
pub mod learning_types;
pub mod policy;
pub mod op;
pub mod scanner;
pub mod types;
mod apply;

use std::collections::BTreeMap;

pub use learning_ops::{DirectorTab, LearningOp, LearningState};
pub use learning_types::{AutoBlockReason, DecisionEvent, LearnedRule, PolicyDecision, Precedent};
pub use scanner::{BlockerScanner, ScanOutcome};
pub use types::{
    AdviceAction, AdviceProposal, BlockerSnapshot, DaemonHealth, DirectorConsoleState,
    PaneTargetKey, PromptChoice,
};
pub use crate::wm::tool_registry::{BlockerKind, RiskClass};

use crate::wm::tool_registry::ToolRegistry;

#[derive(Clone, Debug, Default)]
pub struct DirectorState {
    pub(crate) tools: ToolRegistry,
    pub(crate) snapshots: BTreeMap<PaneTargetKey, BlockerSnapshot>,
    pub(crate) daemon_health: BTreeMap<String, DaemonHealth>,
    pub(crate) scanner: BlockerScanner,
    pub console: DirectorConsoleState,
    pub(crate) dirty_active: bool,
    pub(crate) learning: LearningState,
}

impl DirectorState {
    pub fn mark_active_dirty(&mut self) {
        self.dirty_active = true;
    }

    pub fn tools(&self) -> &ToolRegistry {
        &self.tools
    }

    pub fn tools_mut(&mut self) -> &mut ToolRegistry {
        &mut self.tools
    }

    pub fn snapshots(&self) -> &BTreeMap<PaneTargetKey, BlockerSnapshot> {
        &self.snapshots
    }

    pub fn daemon_health(&self) -> &BTreeMap<String, DaemonHealth> {
        &self.daemon_health
    }

    pub fn scanner(&self) -> &BlockerScanner {
        &self.scanner
    }

    pub fn scanner_mut(&mut self) -> &mut BlockerScanner {
        &mut self.scanner
    }

    pub fn queue_sorted(&self, filter: &str, now_ms: u64, include_snoozed: bool) -> Vec<&BlockerSnapshot> {
        let mut items: Vec<&BlockerSnapshot> = self
            .snapshots
            .values()
            .filter(|s| include_snoozed || !s.is_snoozed(now_ms))
            .filter(|s| matches_filter(s, filter))
            .collect();
        items.sort_by_key(|s| (s.priority_rank(), s.blocked_since_ms, s.origin.clone(), s.session.clone(), s.pane_id));
        items
    }

    pub fn set_advice(
        &mut self,
        key: &PaneTargetKey,
        prompt_hash: u64,
        proposals: Vec<AdviceProposal>,
    ) -> Result<(), String> {
        let snap = self
            .snapshots
            .get_mut(key)
            .ok_or_else(|| format!("no blocker snapshot for {}:{}:#{}", key.0, key.1, key.2))?;
        if snap.prompt_hash != prompt_hash {
            return Err("advice prompt_hash mismatch (stale proposal)".to_string());
        }
        snap.advice = proposals;
        snap.advice.sort_by_key(|a| a.rank);
        Ok(())
    }

    pub fn merge_daemon_snapshots(
        &mut self,
        daemon: &str,
        remote: Vec<BlockerSnapshot>,
        health: DaemonHealth,
    ) {
        let origin = format!("daemon:{daemon}");
        self.snapshots.retain(|k, _| k.0 != origin);
        for mut snap in remote {
            snap.origin = origin.clone();
            self.snapshots.insert(snap.target_key(), snap);
        }
        self.daemon_health.insert(daemon.to_string(), health);
    }
}

pub fn matches_filter(snap: &BlockerSnapshot, filter: &str) -> bool {
    let f = filter.trim().to_lowercase();
    if f.is_empty() {
        return true;
    }
    for tok in f.split_whitespace() {
        if let Some(v) = tok.strip_prefix("tool:") {
            if !snap.tool_id.as_deref().unwrap_or("").to_lowercase().contains(v) {
                return false;
            }
        } else if let Some(v) = tok.strip_prefix("session:") {
            if !snap.session.to_lowercase().contains(v) {
                return false;
            }
        } else if let Some(v) = tok.strip_prefix("daemon:") {
            if !snap.origin.to_lowercase().contains(v) {
                return false;
            }
        } else if let Some(v) = tok.strip_prefix("state:") {
            if v != "all" && snap.state.to_lowercase() != v {
                return false;
            }
        } else {
            let hay = format!(
                "{} {} {} {} {}",
                snap.origin,
                snap.session,
                snap.tool_id.as_deref().unwrap_or(""),
                snap.coords,
                snap.prompt_tail.join(" ")
            )
            .to_lowercase();
            if !hay.contains(tok) {
                return false;
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::director::DirectorConfig;
    use crate::pane::CompositePane;
    use crate::wm::director::scanner::{
        PROMPT_TAIL_MAX_BYTES, PROMPT_TAIL_ROWS, extract_prompt_tail, scan_pane,
    };
    use crate::wm::tool_registry::ToolRegistry;

    #[test]
    fn extract_prompt_tail_strips_ansi_redacts_secrets_and_caps_40_rows_8kb() {
        let mut pane = CompositePane::new_headless(1, 50, 120);
        for i in 0..45 {
            pane.process_pty_output(format!("\x1b[32mline {i}\x1b[0m\r\n").as_bytes());
        }
        pane.process_pty_output(b"export API_TOKEN=hunter2-super-secret\r\n");
        let (tail, redacted) = extract_prompt_tail(&pane);
        assert!(redacted);
        assert_eq!(tail.len(), PROMPT_TAIL_ROWS);
        let bytes: usize = tail.iter().map(|s| s.len() + 1).sum();
        assert!(bytes <= PROMPT_TAIL_MAX_BYTES);
        assert!(!tail.iter().any(|l| l.contains("hunter2")));
        assert!(tail.iter().any(|l| l == "[redacted]"));
        assert!(!tail.iter().any(|l| l.contains("\x1b[")));
    }

    #[test]
    fn scan_pane_detects_blocker_and_preserves_advice_while_hash_matches() {
        let mut tools = ToolRegistry::new_with_builtins();
        let mut pane = CompositePane::new_headless(7, 24, 80);
        pane.process_pty_output(b"Allow MCP tool read_file?\r\n1. Allow once\r\n2. Allow session\r\n");
        let snap = scan_pane(
            &mut tools,
            "local",
            "main",
            &pane,
            "inst.7.1".into(),
            "D0:(W0,main,Y7,P7)".into(),
            1000,
            None,
        )
        .expect("blocked snapshot");
        assert_eq!(snap.blocker_kind, BlockerKind::McpPermission);
        assert_eq!(snap.parsed_choices.len(), 3);

        let mut with_advice = snap.clone();
        with_advice.advice.push(AdviceProposal {
            id: "adv-1".into(),
            rank: 1,
            action: AdviceAction::SendChoice("1".into()),
            payload: "1".into(),
            confidence: 0.92,
            risk_class: RiskClass::SafeRead,
            rationale: "Read-only lookup".into(),
            source: "advisor".into(),
            created_at_ms: 1000,
        });

        let same = scan_pane(
            &mut tools,
            "local",
            "main",
            &pane,
            "inst.7.1".into(),
            "D0:(W0,main,Y7,P7)".into(),
            2000,
            Some(&with_advice),
        )
        .unwrap();
        assert_eq!(same.blocked_since_ms, 1000);
        assert_eq!(same.advice.len(), 1);

        pane.process_pty_output(b"\r\nDo you want to proceed? [y/N]\r\n");
        let changed = scan_pane(
            &mut tools,
            "local",
            "main",
            &pane,
            "inst.7.1".into(),
            "D0:(W0,main,Y7,P7)".into(),
            3000,
            Some(&with_advice),
        )
        .unwrap();
        assert_ne!(changed.prompt_hash, snap.prompt_hash);
        assert!(changed.advice.is_empty(), "stale advice must invalidate on prompt_hash change");
    }

    #[test]
    fn scanner_skips_unchanged_generations_for_320_panes_under_budget() {
        let mut tools = ToolRegistry::new_with_builtins();
        let mut scanner = BlockerScanner::default();
        let panes: Vec<CompositePane> = (1..=320)
            .map(|id| {
                let mut p = CompositePane::new_headless(id, 24, 80);
                p.process_pty_output(b"Do you want to proceed? [y/N]\r\n");
                p
            })
            .collect();
        let mut cache = BTreeMap::new();
        for p in &panes {
            let key = ("local".into(), "s".into(), p.id());
            if let ScanOutcome::Blocked(s) = scanner.scan_if_changed(&mut tools, key.clone(), p, "k".into(), "c".into(), 100, cache.get(&key)) {
                cache.insert(key, s);
            }
        }
        assert_eq!(cache.len(), 320);

        let t0 = std::time::Instant::now();
        let mut rescanned = 0usize;
        for p in &panes {
            let key = ("local".into(), "s".into(), p.id());
            if !matches!(
                scanner.scan_if_changed(&mut tools, key.clone(), p, "k".into(), "c".into(), 200, cache.get(&key)),
                ScanOutcome::Unchanged
            ) {
                rescanned += 1;
            }
        }
        let elapsed = t0.elapsed();
        assert_eq!(rescanned, 0, "unchanged VT generation must skip in O(1)");
        assert!(elapsed.as_millis() < 50, "320-pane O(1) sweep took {}ms", elapsed.as_millis());
    }

    #[test]
    fn scan_if_changed_transitions_blocked_unchanged_cleared() {
        let mut tools = ToolRegistry::new_with_builtins();
        let mut scanner = BlockerScanner::default();
        let mut pane = CompositePane::new_headless(9, 24, 80);
        let key: PaneTargetKey = ("local".into(), "alpha".into(), 9);

        pane.process_pty_output(b"Do you want to proceed? [y/N]\r\n");
        let first = scanner.scan_if_changed(&mut tools, key.clone(), &pane, "k9".into(), "c9".into(), 100, None);
        let ScanOutcome::Blocked(snap) = first else {
            panic!("expected Blocked, got {first:?}");
        };
        assert_eq!(snap.blocker_kind, BlockerKind::ToolApproval);

        let second = scanner.scan_if_changed(&mut tools, key.clone(), &pane, "k9".into(), "c9".into(), 200, Some(&snap));
        assert_eq!(second, ScanOutcome::Unchanged);

        pane.process_pty_output(b"\x1b[2J\x1b[Hdone\r\n");
        let third = scanner.scan_if_changed(&mut tools, key.clone(), &pane, "k9".into(), "c9".into(), 300, Some(&snap));
        assert_eq!(third, ScanOutcome::Cleared);

        let fourth = scanner.scan_if_changed(&mut tools, key, &pane, "k9".into(), "c9".into(), 400, None);
        assert_eq!(fourth, ScanOutcome::Unchanged);
    }

    #[test]
    fn scan_pane_isolates_tool_bindings_by_session() {
        let mut tools = ToolRegistry::new_with_builtins();
        tools.bind_pinned_in("sess-a", 1, "pi", "dispatch".into(), BTreeMap::new()).unwrap();
        let mut pane_a = CompositePane::new_headless(1, 24, 80);
        pane_a.process_pty_output(b"Do you want to proceed? [y/N]\r\n");
        let mut pane_b = CompositePane::new_headless(1, 24, 80);
        pane_b.process_pty_output(b"Do you want to proceed? [y/N]\r\n");

        let snap_a = scan_pane(&mut tools, "local", "sess-a", &pane_a, "ka".into(), "ca".into(), 100, None).unwrap();
        let snap_b = scan_pane(&mut tools, "local", "sess-b", &pane_b, "kb".into(), "cb".into(), 100, None).unwrap();
        assert_eq!(snap_a.tool_id.as_deref(), Some("pi"));
        assert_eq!(snap_a.binding_kind, "pinned");
        assert_eq!(snap_b.tool_id, None);
        assert_eq!(snap_b.binding_kind, "auto");
    }

    #[test]
    fn director_state_config_queue_advice_and_federation_merge() {
        let cfg = DirectorConfig::default();
        assert!(cfg.enabled);
        assert_eq!(cfg.sweep_batch_sessions, 16);
        assert_eq!(cfg.sweep_interval_ms, 100);
        assert_eq!(cfg.snooze_default_secs, 300);

        let mut tools = ToolRegistry::new_with_builtins();
        let mut pane = CompositePane::new_headless(2, 24, 80);
        pane.process_pty_output(b"Do you want to proceed? [y/N]\r\n");
        let blocked = scan_pane(&mut tools, "local", "alpha", &pane, "k2".into(), "c2".into(), 500, None).unwrap();
        let mut errored = blocked.clone();
        errored.session = "beta".into();
        errored.pane_id = 3;
        errored.state = "errored".into();
        errored.blocked_since_ms = 100;
        let mut snoozed = blocked.clone();
        snoozed.session = "gamma".into();
        snoozed.pane_id = 4;
        snoozed.snoozed_until_ms = Some(9000);

        let mut state = DirectorState::default();
        state.snapshots.insert(blocked.target_key(), blocked.clone());
        state.snapshots.insert(errored.target_key(), errored.clone());
        state.snapshots.insert(snoozed.target_key(), snoozed.clone());

        let q = state.queue_sorted("", 1000, false);
        assert_eq!(q.len(), 2);
        assert_eq!(q[0].session, "alpha");
        assert_eq!(q[1].session, "beta");
        assert_eq!(state.queue_sorted("session:beta state:errored", 1000, false).len(), 1);
        assert_eq!(state.queue_sorted("", 1000, true).len(), 3);

        let err = state.set_advice(&blocked.target_key(), blocked.prompt_hash.wrapping_add(1), vec![]).unwrap_err();
        assert!(err.contains("mismatch"), "{err}");

        state.merge_daemon_snapshots("node2", vec![blocked.clone()], DaemonHealth::Healthy);
        assert!(state.snapshots().contains_key(&("daemon:node2".into(), "alpha".into(), 2)));
        assert_eq!(state.daemon_health().get("node2"), Some(&DaemonHealth::Healthy));
    }
}
