//! Decision learning and auto-orchestration glue (Spec 4): `DirectorState` methods that unite the
//! `DecisionJournal`, `RuleMemory` and `AutoPolicyEngine`, plus the `LearningOp` actions reached as
//! `DirectorOp::Learning(..)`.
//!
//! Everything lives here (one `learning: LearningState` field on `DirectorState`, one op variant, one
//! `apply` arm) so the shared Director files stay small.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::learner::{DecisionJournal, MAX_MEMORY_EVENTS, RuleMemory};
use super::learning_types::{
    AutoBlockReason, DecisionEvent, LearnedRule, PolicyDecision, blocker_kind_label,
    compute_prompt_signature,
};
use super::policy::AutoPolicyEngine;
use super::advisor::AdvicePrecedent;
use super::{AdviceAction, AdviceProposal, BlockerSnapshot, DirectorState, PaneTargetKey};
use crate::api::playbook::AutomationEvent;
use crate::config::director_auto::{DirectorAutoConfig, RuleDecision};
use crate::wm::WindowManager;

/// Cap on queued `DirectorAutoUnblocked` events awaiting the RPC event ring.
const MAX_PENDING_EVENTS: usize = 64;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Which tab of `Modal::DirectorConsole` is showing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DirectorTab {
    #[default]
    Queue,
    Rules,
    History,
}

/// Learning, policy and console-tab state owned by `DirectorState` (single field, `learning`).
#[derive(Clone, Debug)]
pub struct LearningState {
    journal: Option<DecisionJournal>,
    memory: RuleMemory,
    policy: AutoPolicyEngine,
    pending_events: Vec<AutomationEvent>,
    /// Set while `AutoEvaluate` sends input so the send is journaled once, as `director:auto`.
    auto_sending: bool,
    pub tab: DirectorTab,
    pub history_auto_only: bool,
    pub rules_selected: usize,
}

impl Default for LearningState {
    fn default() -> Self {
        Self {
            journal: None,
            memory: RuleMemory::new(crate::config::director_auto::DEFAULT_RULE_PROMOTE_MIN_HITS),
            policy: AutoPolicyEngine::default(),
            pending_events: Vec::new(),
            auto_sending: false,
            tab: DirectorTab::Queue,
            history_auto_only: false,
            rules_selected: 0,
        }
    }
}

/// Learning actions reached as `DirectorOp::Learning(..)` (`:director policy|auto|history|rules ...`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "learning_op", rename_all = "snake_case")]
pub enum LearningOp {
    PolicyShow,
    AutoPause,
    AutoResume,
    AutoEvaluate,
    History { auto_only: bool, limit: usize },
    RulesList,
    RulesCandidates,
    RuleApprove { rule_id: String, decision: RuleDecision },
    RuleReject { rule_id: String },
}

impl LearningOp {
    pub fn colon_form(&self) -> String {
        match self {
            Self::PolicyShow => ":director policy".to_string(),
            Self::AutoPause => ":director auto pause".to_string(),
            Self::AutoResume => ":director auto resume".to_string(),
            Self::AutoEvaluate => ":director auto eval".to_string(),
            Self::History { auto_only, limit } => {
                format!(":director history{} --limit {limit}", if *auto_only { " --auto" } else { "" })
            }
            Self::RulesList => ":director rules".to_string(),
            Self::RulesCandidates => ":director rules candidates".to_string(),
            Self::RuleApprove { rule_id, decision } => {
                format!(":director rules approve {rule_id} {}", decision.as_str())
            }
            Self::RuleReject { rule_id } => format!(":director rules reject {rule_id}"),
        }
    }
}

/// `"choice:1"` / `"text"` label for a human unblock (free text is never recorded verbatim).
pub(crate) fn unblock_label(choice: Option<&str>, text: Option<&str>) -> String {
    match (text, choice) {
        (Some(_), _) => "text".to_string(),
        (None, Some(c)) => format!("choice:{c}"),
        (None, None) => "unknown".to_string(),
    }
}

fn advice_label(a: &AdviceProposal) -> String {
    match &a.action {
        AdviceAction::SendChoice(k) => format!("choice:{k}"),
        AdviceAction::SendText(_) => "text".to_string(),
        AdviceAction::Interrupt => "interrupt".to_string(),
        AdviceAction::EscalateHuman => "escalate".to_string(),
    }
}

/// Inverse of [`unblock_label`]; free text was never journaled, so `text` maps to an empty payload,
/// and denials (`deny`, `snooze`, `escalate`, unknown) map to `EscalateHuman`.
fn precedent_action(label: &str) -> (AdviceAction, String) {
    if let Some(key) = label.strip_prefix("choice:") {
        return (AdviceAction::SendChoice(key.to_string()), key.to_string());
    }
    match label {
        "text" => (AdviceAction::SendText(String::new()), String::new()),
        "interrupt" => (AdviceAction::Interrupt, String::new()),
        _ => (AdviceAction::EscalateHuman, String::new()),
    }
}

fn rule_json(r: &LearnedRule) -> Value {
    json!({
        "id": r.id,
        "tool_id": r.tool_id,
        "blocker_kind": r.blocker_kind,
        "prompt_signature": r.prompt_signature,
        "summary": r.summary,
        "action": r.action,
        "hits": r.hits,
        "denials": r.denials,
        "approved": r.approved,
        "decision": r.decision.map(|d| d.as_str()),
    })
}

impl DirectorState {
    /// Attaches `<state_dir>/director/decisions.jsonl` (`0700`/`0600`) and replays history into `RuleMemory`.
    pub fn attach_journal(&mut self, state_dir: &Path, cfg: &DirectorAutoConfig) -> std::io::Result<()> {
        let journal = DecisionJournal::open(state_dir)?;
        let recent = journal.load_recent(false, MAX_MEMORY_EVENTS)?;
        let auto_count = self.learning.policy.auto_count();
        self.learning.memory = RuleMemory::from_events(&recent, cfg.rule_promote_min_hits, &cfg.rules);
        // A pause carried over from a restarted host outlives the attach.
        let paused = cfg.auto_paused || self.learning.policy.is_paused();
        self.learning.policy = AutoPolicyEngine::new(paused);
        for _ in 0..auto_count {
            self.learning.policy.record_auto_executed();
        }
        self.learning.journal = Some(journal);
        Ok(())
    }

    pub fn journal_attached(&self) -> bool {
        self.learning.journal.is_some()
    }

    pub fn learning(&self) -> &LearningState {
        &self.learning
    }

    pub fn learning_mut(&mut self) -> &mut LearningState {
        &mut self.learning
    }

    /// Test/seed helper: stores `snapshot` under `key`.
    pub fn insert_snapshot(&mut self, key: PaneTargetKey, snapshot: BlockerSnapshot) {
        self.snapshots.insert(key, snapshot);
    }

    pub fn snapshot(&self, key: &PaneTargetKey) -> Option<&BlockerSnapshot> {
        self.snapshots.get(key)
    }

    pub fn all_target_keys(&self) -> Vec<PaneTargetKey> {
        self.snapshots.keys().cloned().collect()
    }

    pub fn auto_count(&self) -> u64 {
        self.learning.policy.auto_count()
    }

    pub fn is_auto_paused(&self) -> bool {
        self.learning.policy.is_paused()
    }

    pub fn set_auto_paused(&mut self, paused: bool) {
        self.learning.policy.set_paused(paused);
    }

    /// Drains queued `DirectorAutoUnblocked` events for the RPC event ring.
    pub fn take_auto_events(&mut self) -> Vec<AutomationEvent> {
        std::mem::take(&mut self.learning.pending_events)
    }

    /// Records a human or auto decision into `RuleMemory` and (if attached) `decisions.jsonl`.
    pub fn record_decision(
        &mut self,
        snapshot: &BlockerSnapshot,
        cwd: Option<&str>,
        final_action: &str,
        accepted_advice: Option<bool>,
        source: &str,
        ts_ms: u64,
    ) {
        let event = DecisionEvent {
            ts_ms,
            origin: snapshot.origin.clone(),
            session: snapshot.session.clone(),
            tool_id: snapshot.tool_id.clone(),
            blocker_kind: blocker_kind_label(&snapshot.blocker_kind),
            prompt_signature: compute_prompt_signature(&snapshot.prompt_tail),
            cwd: cwd.map(str::to_string),
            proposed_action: snapshot.advice.first().map(advice_label),
            final_action: final_action.to_string(),
            accepted_advice,
            source: source.to_string(),
        };
        let sanitized = match self.learning.journal.as_mut() {
            Some(j) => match j.append(&event, snapshot.password_locked) {
                Ok(s) => s,
                Err(e) => {
                    tracing::warn!(error = %e, "failed to append director decision journal");
                    event
                }
            },
            None => event,
        };
        self.learning.memory.ingest(&sanitized);
    }

    /// Up to 5 past human decisions for the advisor's `AdviceBundle.precedents`.
    pub fn advice_precedents_for(&self, snapshot: &BlockerSnapshot, cwd: Option<&str>) -> Vec<AdvicePrecedent> {
        self.learning
            .memory
            .precedents_for(snapshot, cwd)
            .into_iter()
            .map(|p| {
                let (action, payload) = precedent_action(&p.action);
                AdvicePrecedent {
                    blocker_kind: p.blocker_kind,
                    tool_id: p.tool_id,
                    action,
                    payload,
                    rationale: p.summary,
                }
            })
            .collect()
    }

    /// Policy verdict for `target` without side effects.
    pub fn auto_verdict(
        &self,
        target: &PaneTargetKey,
        cwd: Option<&str>,
        expected_prompt_hash: u64,
        host_ptys: bool,
        cfg: &DirectorAutoConfig,
    ) -> PolicyDecision {
        let Some(snapshot) = self.snapshots.get(target) else {
            return PolicyDecision::Escalate {
                reason: AutoBlockReason::PromptHashMismatch,
                detail: "target snapshot no longer present".to_string(),
            };
        };
        let approved = self.learning.memory.approved_rules();
        self.learning.policy.evaluate(
            snapshot,
            cwd,
            snapshot.advice.first(),
            expected_prompt_hash,
            host_ptys,
            &approved,
            cfg,
        )
    }

    /// Counts and journals an executed auto-unblock (`source = "director:auto"`) and queues the event.
    pub fn commit_auto_unblock(
        &mut self,
        target: &PaneTargetKey,
        cwd: Option<&str>,
        decision: &PolicyDecision,
    ) -> Option<AutomationEvent> {
        let PolicyDecision::Allow { action, rule_id, confidence_bps, reason } = decision else {
            return None;
        };
        let snapshot = self.snapshots.get(target)?.clone();
        self.learning.policy.record_auto_executed();
        self.record_decision(&snapshot, cwd, action, Some(true), "director:auto", now_ms());
        let event = AutomationEvent::DirectorAutoUnblocked {
            origin: snapshot.origin.clone(),
            session: snapshot.session.clone(),
            pane_id: snapshot.pane_id,
            tool_id: snapshot.tool_id.clone().unwrap_or_default(),
            blocker_kind: blocker_kind_label(&snapshot.blocker_kind),
            action: action.clone(),
            rule_id: rule_id.clone(),
            confidence_bps: *confidence_bps,
            reason: reason.clone(),
        };
        if self.learning.pending_events.len() >= MAX_PENDING_EVENTS {
            self.learning.pending_events.remove(0);
        }
        self.learning.pending_events.push(event.clone());
        Some(event)
    }

    /// Verdict plus, on `Allow`, [`Self::commit_auto_unblock`] (no input is sent here).
    pub fn evaluate_auto_unblock(
        &mut self,
        target: &PaneTargetKey,
        cwd: Option<&str>,
        expected_prompt_hash: u64,
        host_ptys: bool,
        cfg: &DirectorAutoConfig,
    ) -> (PolicyDecision, Option<AutomationEvent>) {
        let decision = self.auto_verdict(target, cwd, expected_prompt_hash, host_ptys, cfg);
        let event = self.commit_auto_unblock(target, cwd, &decision);
        (decision, event)
    }

    pub fn recent_history(&self, auto_only: bool, limit: usize) -> Vec<DecisionEvent> {
        self.learning
            .journal
            .as_ref()
            .and_then(|j| j.load_recent(auto_only, limit).ok())
            .unwrap_or_default()
    }

    pub fn candidate_rules(&self) -> Vec<LearnedRule> {
        self.learning.memory.candidates()
    }

    pub fn all_rules(&self) -> Vec<LearnedRule> {
        self.learning.memory.all_rules()
    }

    pub fn approve_rule(&mut self, rule_id: &str, decision: RuleDecision) -> Result<LearnedRule, String> {
        self.learning.memory.approve_rule(rule_id, decision)
    }

    pub fn reject_rule(&mut self, rule_id: &str) -> Result<LearnedRule, String> {
        self.learning.memory.reject_rule(rule_id)
    }

    pub fn policy_summary_json(&self, cfg: &DirectorAutoConfig) -> Value {
        json!({
            "auto_approve": cfg.auto_approve.as_str(),
            "auto_paused": self.learning.policy.is_paused() || cfg.auto_paused,
            "auto_count": self.learning.policy.auto_count(),
            "auto_min_confidence_bps": cfg.auto_min_confidence_bps,
            "rule_promote_min_hits": cfg.rule_promote_min_hits,
            "allowlist_count": cfg.allowlist.len(),
            "candidate_rules": self.learning.memory.candidates().len(),
            "approved_rules": self.learning.memory.approved_rules().len(),
            "journal_attached": self.learning.journal.is_some(),
        })
    }

    pub fn history_json(&self, auto_only: bool, limit: usize) -> Value {
        let events: Vec<Value> = self
            .recent_history(auto_only, limit)
            .into_iter()
            .map(|e| {
                json!({
                    "ts_ms": e.ts_ms,
                    "origin": e.origin,
                    "session": e.session,
                    "tool_id": e.tool_id,
                    "blocker_kind": e.blocker_kind,
                    "prompt_signature": e.prompt_signature,
                    "final_action": e.final_action,
                    "accepted_advice": e.accepted_advice,
                    "source": e.source,
                })
            })
            .collect();
        json!({ "auto_only": auto_only, "events": events })
    }

    pub fn rules_json(&self, candidates_only: bool) -> Value {
        let list = if candidates_only { self.candidate_rules() } else { self.all_rules() };
        json!({ "rules": list.iter().map(rule_json).collect::<Vec<_>>() })
    }
}

impl WindowManager {
    /// Attaches the durable decision journal once (in-process UI or PTY-owning host only; headless
    /// model-only workspaces and tests never touch the user's state directory).
    pub fn director_learning_attach(&mut self) {
        if self.director.journal_attached() || (self.headless_mode && !self.host_ptys) {
            return;
        }
        let root = match crate::wm::host_journal::HostJournalStore::durable_state_root() {
            Ok(r) => r,
            Err(e) => {
                tracing::warn!(error = %e, "director decision journal disabled: no durable state dir");
                return;
            }
        };
        if let Err(e) = self.director.attach_journal(&root, &self.config.director.auto) {
            tracing::warn!(error = %e, "director decision journal unavailable");
        }
    }

    /// Records a successful human unblock (`label` from [`unblock_label`]).
    pub(crate) fn learning_record_unblock(&mut self, key: &PaneTargetKey, label: &str) {
        if self.director.learning.auto_sending {
            return;
        }
        let Some(snap) = self.director.snapshots.get(key).cloned() else {
            return;
        };
        let accepted = snap.advice.first().map(|a| advice_label(a) == label);
        let source = if self.is_api_origin() { "human:rpc" } else { "human:console" };
        self.director.record_decision(&snap, None, label, accepted, source, now_ms());
    }

    pub(crate) fn director_learning_apply(&mut self, op: LearningOp) -> Result<String, String> {
        let cfg = self.config.director.auto.clone();
        let out = match op {
            LearningOp::PolicyShow => self.director.policy_summary_json(&cfg),
            LearningOp::AutoPause => {
                self.director.set_auto_paused(true);
                self.director.policy_summary_json(&cfg)
            }
            LearningOp::AutoResume => {
                if cfg.auto_paused {
                    return Err(
                        "auto-unblock is paused by `auto_paused = true` in config.toml; edit the file to resume"
                            .to_string(),
                    );
                }
                self.director.set_auto_paused(false);
                self.director.policy_summary_json(&cfg)
            }
            LearningOp::History { auto_only, limit } => self.director.history_json(auto_only, limit.clamp(1, 1000)),
            LearningOp::RulesList => self.director.rules_json(false),
            LearningOp::RulesCandidates => self.director.rules_json(true),
            LearningOp::RuleApprove { rule_id, decision } => {
                let rule = self.director.approve_rule(&rule_id, decision)?;
                json!({ "status": "approved", "decision": decision.as_str(), "rule": rule_json(&rule) })
            }
            LearningOp::RuleReject { rule_id } => {
                let rule = self.director.reject_rule(&rule_id)?;
                json!({ "status": "rejected", "rule": rule_json(&rule) })
            }
            LearningOp::AutoEvaluate => self.director_auto_evaluate(&cfg),
        };
        Ok(out.to_string())
    }

    /// Evaluates every cached blocker and sends the approved `choice:` for each `Allow` verdict.
    fn director_auto_evaluate(&mut self, cfg: &DirectorAutoConfig) -> Value {
        let host_ptys = !self.model_only_panes();
        let mut results = Vec::new();
        for key in self.director.all_target_keys() {
            let Some(hash) = self.director.snapshot(&key).map(|s| s.prompt_hash) else {
                continue;
            };
            let verdict = self.director.auto_verdict(&key, None, hash, host_ptys, cfg);
            let (status, detail) = match &verdict {
                PolicyDecision::Allow { action, rule_id, .. } => match action.strip_prefix("choice:") {
                    // Only a plain choice key is ever auto-sent; text and interrupts stay with the human.
                    Some(choice) => {
                        self.director.learning.auto_sending = true;
                        let sent = self.director_apply(super::op::DirectorOp::Unblock {
                            key: key.clone(),
                            choice: Some(choice.to_string()),
                            text: None,
                            force_echo_lock: false,
                        });
                        self.director.learning.auto_sending = false;
                        match sent {
                            Ok(_) => {
                                self.director.commit_auto_unblock(&key, None, &verdict);
                                ("allow", rule_id.clone())
                            }
                            Err(e) => ("error", e),
                        }
                    }
                    None => ("escalate", format!("action '{action}' is never auto-sent")),
                },
                PolicyDecision::Escalate { reason, .. } => ("escalate", reason.code().to_string()),
            };
            results.push(json!({
                "origin": key.0, "session": key.1, "pane_id": key.2,
                "status": status, "detail": detail,
            }));
        }
        json!({ "results": results })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::director_auto::{AllowlistRule, AutoApproveMode};
    use crate::wm::director::BlockerKind;
    use crate::wm::director::learning_types::fnv1a_64;

    fn make_snap(tool: &str, kind: BlockerKind, line: &str) -> BlockerSnapshot {
        BlockerSnapshot {
            origin: "local".to_string(),
            session: "dev".to_string(),
            pane_id: 1,
            pane_key: "local:dev:1".to_string(),
            coords: "D:(1,1,1,1)".to_string(),
            tool_id: Some(tool.to_string()),
            binding_kind: "pinned".to_string(),
            state: "blocked".to_string(),
            blocker_kind: kind,
            password_locked: false,
            read_only: false,
            prompt_tail: vec![line.to_string()],
            prompt_hash: fnv1a_64(line.as_bytes()),
            parsed_choices: Vec::new(),
            blocked_since_ms: 1000,
            snoozed_until_ms: None,
            advice: Vec::new(),
        }
    }

    fn allowlist_cfg() -> DirectorAutoConfig {
        DirectorAutoConfig {
            auto_approve: AutoApproveMode::Allowlist,
            allowlist: vec![AllowlistRule {
                id: "al-1".to_string(),
                tool: "grok-build".to_string(),
                blocker_kind: "YesNo".to_string(),
                command_prefix: "cargo test".to_string(),
                cwd_prefix: None,
            }],
            ..DirectorAutoConfig::default()
        }
    }

    #[test]
    fn evaluate_auto_unblock_emits_event_increments_counter_and_logs_auto_source() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = allowlist_cfg();
        let mut state = DirectorState::default();
        state.attach_journal(tmp.path(), &cfg).unwrap();

        let snap = make_snap("grok-build", BlockerKind::YesNo, "cargo test [y/N]");
        let key = ("local".to_string(), "dev".to_string(), snap.pane_id);
        let hash = snap.prompt_hash;
        state.insert_snapshot(key.clone(), snap);

        let (decision, ev) = state.evaluate_auto_unblock(&key, None, hash, true, &cfg);
        assert!(matches!(decision, PolicyDecision::Allow { .. }));
        assert!(matches!(ev, Some(AutomationEvent::DirectorAutoUnblocked { .. })));
        assert_eq!(state.auto_count(), 1);
        assert_eq!(state.take_auto_events().len(), 1);
        assert!(state.take_auto_events().is_empty());

        let auto_hist = state.recent_history(true, 10);
        assert_eq!(auto_hist.len(), 1);
        assert_eq!(auto_hist[0].source, "director:auto");
    }

    #[test]
    fn escalation_does_not_count_or_journal() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = allowlist_cfg();
        let mut state = DirectorState::default();
        state.attach_journal(tmp.path(), &cfg).unwrap();
        let snap = make_snap("grok-build", BlockerKind::YesNo, "cargo test [y/N]");
        let key = ("local".to_string(), "dev".to_string(), snap.pane_id);
        state.insert_snapshot(key.clone(), snap);
        let (d, ev) = state.evaluate_auto_unblock(&key, None, 1, true, &cfg);
        assert!(matches!(d, PolicyDecision::Escalate { reason: AutoBlockReason::PromptHashMismatch, .. }));
        assert!(ev.is_none());
        assert_eq!(state.auto_count(), 0);
        assert!(state.recent_history(false, 10).is_empty());
    }

    #[test]
    fn advice_precedents_come_from_rule_memory() {
        let mut state = DirectorState::default();
        let snap = make_snap("grok-build", BlockerKind::YesNo, "Allow cargo test?");
        for _ in 0..3 {
            state.record_decision(&snap, Some("/srv/app"), "choice:1", Some(true), "human:console", 100);
        }
        let prec = state.advice_precedents_for(&snap, Some("/srv/app"));
        assert_eq!(prec.len(), 1);
        assert_eq!(prec[0].action, AdviceAction::SendChoice("1".to_string()));
        assert_eq!(prec[0].payload, "1");
        assert_eq!(prec[0].tool_id.as_deref(), Some("grok-build"));
        assert!(prec[0].rationale.contains("3/3"), "{prec:?}");
    }

    #[test]
    fn precedent_action_maps_every_journal_label() {
        assert_eq!(precedent_action("choice:y"), (AdviceAction::SendChoice("y".into()), "y".into()));
        assert_eq!(precedent_action("text"), (AdviceAction::SendText(String::new()), String::new()));
        assert_eq!(precedent_action("interrupt"), (AdviceAction::Interrupt, String::new()));
        for label in ["deny", "snooze", "escalate", "unknown"] {
            assert_eq!(precedent_action(label), (AdviceAction::EscalateHuman, String::new()), "{label}");
        }
    }

    #[test]
    fn learning_op_serde_and_colon_forms_round_trip() {
        let op = super::super::op::DirectorOp::Learning(LearningOp::History { auto_only: true, limit: 9 });
        let s = serde_json::to_string(&op).unwrap();
        let back: super::super::op::DirectorOp = serde_json::from_str(&s).unwrap();
        assert_eq!(op, back);
        assert_eq!(op.colon_form(), ":director history --auto --limit 9");
        let p = super::super::op::DirectorOp::Learning(LearningOp::AutoPause);
        assert_eq!(serde_json::from_str::<super::super::op::DirectorOp>(&serde_json::to_string(&p).unwrap()).unwrap(), p);
    }

    #[test]
    fn wm_ops_pause_resume_and_human_unblock_is_not_double_recorded() {
        let mut wm = WindowManager::new_headless(24, 80);
        let out = wm.director_learning_apply(LearningOp::AutoPause).unwrap();
        assert!(out.contains("\"auto_paused\":true"), "{out}");
        assert!(wm.director().is_auto_paused());
        wm.director_learning_apply(LearningOp::AutoResume).unwrap();
        assert!(!wm.director().is_auto_paused());
        assert!(wm.director_learning_apply(LearningOp::RuleReject { rule_id: "nope".into() }).is_err());

        wm.config_mut().director.auto.auto_paused = true;
        assert!(wm.director_learning_apply(LearningOp::AutoResume).unwrap_err().contains("config.toml"));
    }
}
