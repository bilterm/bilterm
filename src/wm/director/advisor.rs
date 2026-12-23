//! Pluggable Advisor Agent payload builder, redactor, validator, and stale-hash rules (Spec 3).

use serde::{Deserialize, Serialize};

use crate::pane::redact::{scrub_lines, scrub_text};
use crate::pane::PaneId;

use super::{AdviceAction, AdviceProposal, BlockerSnapshot, PromptChoice, RiskClass};

pub const ADVICE_BUNDLE_VERSION: u32 = 1;
pub const MAX_RATIONALE_CHARS: usize = 200;
pub const MAX_ADVICE_PROPOSALS: usize = 8;
pub const MAX_ADVICE_PAYLOAD_BYTES: usize = 16 * 1024;
pub const REDACTED_ECHO_TAIL: &str = "[redacted: !ECHO password prompt]";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdviceTarget {
    pub origin: String,
    pub session: String,
    pub pane_id: PaneId,
    pub coords: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdviceRecentContext {
    pub last_command: Option<String>,
    pub cwd: Option<String>,
    pub git_branch: Option<String>,
}

/// Matching historical human decision from Spec 4's `RuleMemory` (`DirectorState::advice_precedents_for`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdvicePrecedent {
    pub blocker_kind: String,
    pub tool_id: Option<String>,
    pub action: AdviceAction,
    pub payload: String,
    pub rationale: String,
}

/// Bounded, secret-scrubbed input JSON sent to external MCP advisors or `[director] advisor_cmd`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdviceBundle {
    pub bundle_version: u32,
    pub target: AdviceTarget,
    pub tool_id: Option<String>,
    pub blocker_kind: String,
    pub password_locked: bool,
    pub read_only: bool,
    pub prompt_hash: u64,
    pub prompt_tail: Vec<String>,
    pub parsed_choices: Vec<PromptChoice>,
    pub recent_context: AdviceRecentContext,
    pub precedents: Vec<AdvicePrecedent>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AdvisorResponseEnvelope {
    proposals: Vec<AdviceProposal>,
}

/// Builds a redacted `AdviceBundle`, or returns `None` when `snapshot.password_locked` (`!ECHO`).
pub fn build_advice_bundle(
    snapshot: &BlockerSnapshot,
    recent_context: AdviceRecentContext,
    precedents: Vec<AdvicePrecedent>,
) -> Option<AdviceBundle> {
    if snapshot.password_locked {
        return None;
    }
    let scrubbed_choices = snapshot
        .parsed_choices
        .iter()
        .map(|c| PromptChoice {
            key: c.key.clone(),
            label: scrub_text(&c.label),
            payload: scrub_text(&c.payload),
            risk_hint: c.risk_hint.clone(),
        })
        .collect();
    let scrubbed_context = AdviceRecentContext {
        last_command: recent_context.last_command.as_deref().map(scrub_text),
        cwd: recent_context.cwd.as_deref().map(scrub_text),
        git_branch: recent_context.git_branch.as_deref().map(scrub_text),
    };
    let scrubbed_precedents = precedents
        .into_iter()
        .map(|p| AdvicePrecedent {
            blocker_kind: p.blocker_kind,
            tool_id: p.tool_id,
            action: p.action,
            payload: scrub_text(&p.payload),
            rationale: scrub_text(&p.rationale),
        })
        .collect();
    Some(AdviceBundle {
        bundle_version: ADVICE_BUNDLE_VERSION,
        target: AdviceTarget {
            origin: snapshot.origin.clone(),
            session: snapshot.session.clone(),
            pane_id: snapshot.pane_id,
            coords: snapshot.coords.clone(),
        },
        tool_id: snapshot.tool_id.clone(),
        blocker_kind: format!("{:?}", snapshot.blocker_kind),
        password_locked: false,
        read_only: snapshot.read_only,
        prompt_hash: snapshot.prompt_hash,
        prompt_tail: scrub_lines(&snapshot.prompt_tail),
        parsed_choices: scrubbed_choices,
        recent_context: scrubbed_context,
        precedents: scrubbed_precedents,
    })
}

/// Returns a copy of `snapshot` safe for `director.inspect` API responses.
/// On `!ECHO` (`password_locked`) panes, replaces `prompt_tail` and drops choices/advice.
pub fn redact_inspect_snapshot(snapshot: &BlockerSnapshot) -> BlockerSnapshot {
    let mut copy = snapshot.clone();
    if copy.password_locked {
        copy.prompt_tail = vec![REDACTED_ECHO_TAIL.to_string()];
        copy.parsed_choices.clear();
        copy.advice.clear();
        return copy;
    }
    copy.prompt_tail = scrub_lines(&copy.prompt_tail);
    for choice in &mut copy.parsed_choices {
        choice.label = scrub_text(&choice.label);
        choice.payload = scrub_text(&choice.payload);
    }
    for prop in &mut copy.advice {
        match &mut prop.action {
            AdviceAction::SendChoice(c) => *c = scrub_text(c),
            AdviceAction::SendText(t) => *t = scrub_text(t),
            AdviceAction::Interrupt | AdviceAction::EscalateHuman => {}
        }
        prop.payload = scrub_text(&prop.payload);
        prop.rationale = scrub_text(&prop.rationale);
        prop.source = scrub_text(&prop.source);
    }
    copy
}

/// Builds the redacted `director.inspect` JSON object including `advice_bundle` (`null` on `!ECHO`).
pub fn redacted_inspect_json(
    snapshot: &BlockerSnapshot,
    ctx: AdviceRecentContext,
) -> serde_json::Value {
    let safe = redact_inspect_snapshot(snapshot);
    let mut obj = match serde_json::to_value(&safe) {
        Ok(serde_json::Value::Object(map)) => map,
        _ => serde_json::Map::new(),
    };
    let bundle = build_advice_bundle(snapshot, ctx, Vec::new())
        .and_then(|b| serde_json::to_value(&b).ok())
        .unwrap_or(serde_json::Value::Null);
    obj.insert("advice_bundle".to_string(), bundle);
    serde_json::Value::Object(obj)
}

/// Validates proposal fields, truncates `rationale` to 200 chars, fills default `source`/`created_at_ms`, and sorts by rank.
pub fn validate_and_normalize_proposals(
    raw: Vec<AdviceProposal>,
    default_source: &str,
    now_ms: u64,
) -> Result<Vec<AdviceProposal>, String> {
    if raw.len() > MAX_ADVICE_PROPOSALS {
        return Err(format!("too many advice proposals ({} > {MAX_ADVICE_PROPOSALS})", raw.len()));
    }
    let mut out = Vec::with_capacity(raw.len());
    for mut p in raw {
        if p.id.trim().is_empty() {
            return Err("advice proposal 'id' must not be empty".to_string());
        }
        if !p.confidence.is_finite() || !(0.0..=1.0).contains(&p.confidence) {
            return Err(format!("advice proposal '{}' confidence must be within 0.0..=1.0", p.id));
        }
        if p.payload.len() > MAX_ADVICE_PAYLOAD_BYTES {
            return Err(format!("advice proposal '{}' payload exceeds {MAX_ADVICE_PAYLOAD_BYTES} bytes", p.id));
        }
        if p.payload.contains('\0') {
            return Err(format!("advice proposal '{}' payload must not contain NUL bytes", p.id));
        }
        if let AdviceAction::SendChoice(ref k) = p.action
            && k.trim().is_empty()
        {
            return Err(format!("advice proposal '{}' send_choice key must not be empty", p.id));
        }
        p.rationale = p.rationale.chars().take(MAX_RATIONALE_CHARS).collect();
        if p.source.trim().is_empty() {
            p.source = default_source.to_string();
        }
        if p.created_at_ms == 0 {
            p.created_at_ms = now_ms;
        }
        out.push(p);
    }
    out.sort_by(|a, b| a.rank.cmp(&b.rank).then_with(|| a.id.cmp(&b.id)));
    Ok(out)
}

/// Strictly parses `{ "proposals": [...] }` returned on `advisor_cmd` stdout.
pub fn parse_advisor_response(
    raw_stdout: &[u8],
    default_source: &str,
    now_ms: u64,
) -> Result<Vec<AdviceProposal>, String> {
    let envelope: AdvisorResponseEnvelope = serde_json::from_slice(raw_stdout)
        .map_err(|e| format!("invalid advisor JSON response: {e}"))?;
    validate_and_normalize_proposals(envelope.proposals, default_source, now_ms)
}

/// Returns the primary (lowest `rank`) proposal attached to `snapshot`.
pub fn top_proposal(snapshot: &BlockerSnapshot) -> Option<&AdviceProposal> {
    snapshot.advice.iter().min_by_key(|p| p.rank)
}

/// True only when console `a` may execute `proposal` directly without manual reply-bar review.
pub fn can_auto_accept(snapshot: &BlockerSnapshot, proposal: &AdviceProposal) -> bool {
    !snapshot.password_locked
        && !snapshot.read_only
        && !matches!(
            proposal.risk_class,
            RiskClass::Destructive | RiskClass::SecretInput | RiskClass::Unknown
        )
        && !matches!(proposal.action, AdviceAction::EscalateHuman)
}

/// Clears cached `advice` whenever a snapshot's `prompt_hash` changes.
pub fn invalidate_stale_advice(snapshot: &mut BlockerSnapshot, new_hash: u64) {
    if snapshot.prompt_hash != new_hash {
        snapshot.advice.clear();
        snapshot.prompt_hash = new_hash;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wm::director::BlockerKind;

    fn sample_snapshot(password_locked: bool, read_only: bool, prompt_hash: u64) -> BlockerSnapshot {
        BlockerSnapshot {
            origin: "local".to_string(),
            session: "main".to_string(),
            pane_id: 7,
            pane_key: "local:main:7".to_string(),
            coords: "D:(1,0,0,7)".to_string(),
            tool_id: Some("claude".to_string()),
            binding_kind: "auto".to_string(),
            state: "blocked".to_string(),
            blocker_kind: BlockerKind::ToolApproval,
            password_locked,
            read_only,
            prompt_tail: vec![
                "Allow bash tool?".to_string(),
                "API_KEY=hunter2secret123".to_string(),
                "1. Allow once".to_string(),
            ],
            prompt_hash,
            parsed_choices: vec![PromptChoice {
                key: "1".to_string(),
                label: "Allow TOKEN=abcdef123456".to_string(),
                payload: "1".to_string(),
                risk_hint: "safe_read".to_string(),
            }],
            blocked_since_ms: 1000,
            snoozed_until_ms: None,
            advice: Vec::new(),
        }
    }

    fn safe_proposal(rank: u8, risk_class: RiskClass, action: AdviceAction, payload: &str) -> AdviceProposal {
        AdviceProposal {
            id: format!("p{rank}"),
            rank,
            action,
            payload: payload.to_string(),
            confidence: 0.9,
            risk_class,
            rationale: "Read-only check".to_string(),
            source: "mcp:claude-advisor".to_string(),
            created_at_ms: 2000,
        }
    }

    #[test]
    fn excludes_password_locked_from_bundle_and_redacts_inspect() {
        let locked = sample_snapshot(true, false, 42);
        let ctx = AdviceRecentContext {
            last_command: Some("sudo ls".to_string()),
            cwd: Some("/tmp".to_string()),
            git_branch: Some("main".to_string()),
        };
        assert!(build_advice_bundle(&locked, ctx, Vec::new()).is_none());

        let redacted = redact_inspect_snapshot(&locked);
        assert_eq!(redacted.prompt_tail, vec![REDACTED_ECHO_TAIL.to_string()]);
        assert!(redacted.parsed_choices.is_empty());
        assert!(redacted.advice.is_empty());

        let mut with_secret_advice = sample_snapshot(false, false, 43);
        with_secret_advice.advice.push(AdviceProposal {
            id: "s1".to_string(),
            rank: 1,
            action: AdviceAction::SendText("echo ok".to_string()),
            payload: "API_KEY=hunter2secret123".to_string(),
            confidence: 0.9,
            risk_class: RiskClass::SafeRead,
            rationale: "TOKEN=abcdef123456".to_string(),
            source: "PASSWORD=topsecret".to_string(),
            created_at_ms: 1000,
        });
        let safe = redact_inspect_snapshot(&with_secret_advice);
        assert_eq!(safe.advice[0].payload, "[redacted]");
        assert_eq!(safe.advice[0].rationale, "[redacted]");
        assert_eq!(safe.advice[0].source, "[redacted]");
    }

    #[test]
    fn scrubs_all_text_fields_in_advice_bundle() {
        let snap = sample_snapshot(false, false, 99);
        let ctx = AdviceRecentContext {
            last_command: Some("curl -H 'Authorization: Bearer tok_1234567890'".to_string()),
            cwd: Some("/home/u/repo".to_string()),
            git_branch: Some("feat/director".to_string()),
        };
        let bundle = build_advice_bundle(&snap, ctx, Vec::new()).expect("bundle");
        assert_eq!(bundle.bundle_version, 1);
        assert_eq!(bundle.prompt_tail[1], "[redacted]");
        assert_eq!(bundle.parsed_choices[0].label, "[redacted]");
        assert_eq!(bundle.recent_context.last_command.as_deref(), Some("[redacted]"));
        assert_eq!(bundle.recent_context.cwd.as_deref(), Some("/home/u/repo"));
        assert!(bundle.precedents.is_empty());
    }

    #[test]
    fn parses_strict_json_and_truncates_rationale() {
        let long_rationale = "r".repeat(250);
        let raw = serde_json::json!({
            "proposals": [{
                "id": "a1",
                "rank": 1,
                "action": { "send_choice": "1" },
                "payload": "1",
                "confidence": 0.85,
                "risk_class": "safe_read",
                "rationale": long_rationale,
                "source": "",
                "created_at_ms": 0
            }]
        })
        .to_string();
        let out = parse_advisor_response(raw.as_bytes(), "cmd:claude", 5555).unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].rationale.chars().count(), MAX_RATIONALE_CHARS);
        assert_eq!(out[0].source, "cmd:claude");
        assert_eq!(out[0].created_at_ms, 5555);

        let unknown_field = r#"{"proposals":[],"extra":1}"#;
        assert!(parse_advisor_response(unknown_field.as_bytes(), "cmd:claude", 1).is_err());
    }

    #[test]
    fn stale_hash_invalidates_advice_and_auto_accept_enforces_safety() {
        let mut snap = sample_snapshot(false, false, 10);
        snap.advice = vec![safe_proposal(1, RiskClass::SafeRead, AdviceAction::SendChoice("1".into()), "1")];
        assert!(can_auto_accept(&snap, top_proposal(&snap).unwrap()));

        invalidate_stale_advice(&mut snap, 10);
        assert_eq!(snap.advice.len(), 1);

        invalidate_stale_advice(&mut snap, 11);
        assert!(snap.advice.is_empty());
        assert_eq!(snap.prompt_hash, 11);

        let destr = safe_proposal(1, RiskClass::Destructive, AdviceAction::SendText("rm -rf /".into()), "rm -rf /");
        assert!(!can_auto_accept(&snap, &destr));

        let secret = safe_proposal(1, RiskClass::SecretInput, AdviceAction::SendText("token".into()), "token");
        assert!(!can_auto_accept(&snap, &secret));

        let unknown = safe_proposal(1, RiskClass::Unknown, AdviceAction::SendText("cmd".into()), "cmd");
        assert!(!can_auto_accept(&snap, &unknown));

        let esc = safe_proposal(1, RiskClass::SafeRead, AdviceAction::EscalateHuman, "");
        assert!(!can_auto_accept(&snap, &esc));

        let locked = sample_snapshot(true, false, 11);
        let safe = safe_proposal(1, RiskClass::SafeRead, AdviceAction::SendChoice("y".into()), "y");
        assert!(!can_auto_accept(&locked, &safe));

        let ro = sample_snapshot(false, true, 11);
        assert!(!can_auto_accept(&ro, &safe));
    }

    #[test]
    fn director_state_advice_lifecycle_and_upsert_invalidation() {
        let mut state = crate::wm::director::DirectorState::default();
        let mut snap = sample_snapshot(false, false, 100);
        let key = snap.target_key();
        state.upsert_snapshot(snap.clone());

        let prop = safe_proposal(1, RiskClass::SafeRead, AdviceAction::SendChoice("1".into()), "1");
        assert!(!state.set_advice(&key, 999, vec![prop.clone()]).unwrap());
        assert!(state.snapshots().get(&key).unwrap().advice.is_empty());

        assert!(state.set_advice(&key, 100, vec![prop.clone()]).unwrap());
        assert_eq!(state.snapshots().get(&key).unwrap().advice.len(), 1);

        // Same prompt_hash preserves attached advice.
        state.upsert_snapshot(snap.clone());
        assert_eq!(state.snapshots().get(&key).unwrap().advice.len(), 1);

        // Changed prompt_hash clears stale advice even if incoming snapshot carried advice.
        snap.prompt_hash = 101;
        snap.advice = vec![prop.clone()];
        state.upsert_snapshot(snap.clone());
        assert!(state.snapshots().get(&key).unwrap().advice.is_empty());

        // Request/drain queue skips password_locked panes.
        assert!(state.request_advice(&key).unwrap());
        assert_eq!(state.take_advice_requests(), vec![key.clone()]);
        assert!(state.take_advice_requests().is_empty());

        assert!(state.set_advice(&key, 101, vec![prop]).unwrap());
        state.clear_advice(&key).unwrap();
        assert!(state.snapshots().get(&key).unwrap().advice.is_empty());

        let mut locked = sample_snapshot(true, false, 200);
        locked.pane_id = 8;
        let lkey = locked.target_key();
        state.upsert_snapshot(locked);
        assert!(!state.request_advice(&lkey).unwrap());
        assert!(state.take_advice_requests().is_empty());
        assert!(!state.set_advice(&lkey, 200, vec![]).unwrap());
    }
}
