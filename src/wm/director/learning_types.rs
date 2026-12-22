//! Shared contracts for Spec 4 decision learning (`learner.rs`) and policy auto-orchestration (`policy.rs`).

use serde::{Deserialize, Serialize};

use super::BlockerKind;
use crate::config::director_auto::RuleDecision;
use crate::pane::redact::{Exclusion, classify};

/// Recorded human or Director decision appended to `<state_dir>/director/decisions.jsonl`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionEvent {
    pub ts_ms: u64,
    pub origin: String,
    pub session: String,
    pub tool_id: Option<String>,
    pub blocker_kind: String,
    /// Normalized hash + redacted pattern summary (`"<16-hex>:<summary>"`).
    pub prompt_signature: String,
    pub cwd: Option<String>,
    /// Rank-1 `AdviceProposal` action string if present when the decision ran.
    pub proposed_action: Option<String>,
    /// Executed action, e.g. `"choice:1"`, `"text:..."`, `"deny"`, `"interrupt"`, `"snooze"`.
    pub final_action: String,
    /// `Some(true)` if rank-1 advice used verbatim, `Some(false)` if overridden/edited, `None` if no advice.
    pub accepted_advice: Option<bool>,
    /// `"human:console"` | `"human:rpc"` | `"director:auto"`.
    pub source: String,
}

/// Candidate or operator-approved rule synthesized from [`DecisionEvent`] history.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LearnedRule {
    pub id: String,
    pub tool_id: String,
    pub blocker_kind: String,
    pub prompt_signature: String,
    pub summary: String,
    pub cwd_prefix: Option<String>,
    pub action: String,
    pub hits: usize,
    pub denials: usize,
    pub decision: Option<RuleDecision>,
    pub approved: bool,
    pub rejected: bool,
}

/// Compact precedent summary injected into Spec 3's `AdviceBundle.precedents`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Precedent {
    pub prompt_signature: String,
    pub tool_id: Option<String>,
    pub blocker_kind: String,
    pub action: String,
    pub approvals: usize,
    pub total: usize,
    pub user_edited: bool,
    pub summary: String,
}

/// Why [`AutoPolicyEngine`](super::policy::AutoPolicyEngine) refused auto-execution.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoBlockReason {
    Disabled,
    Paused,
    NoHostPtys,
    PasswordLocked,
    ReadOnly,
    SudoPassword,
    DestructivePattern(String),
    DisallowedRiskClass,
    UnknownTool,
    PromptHashMismatch,
    NoMatchingRule,
    LowConfidence,
    RuleDenied,
}

impl AutoBlockReason {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::Paused => "paused",
            Self::NoHostPtys => "no_host_ptys",
            Self::PasswordLocked => "password_locked",
            Self::ReadOnly => "read_only",
            Self::SudoPassword => "sudo_password",
            Self::DestructivePattern(_) => "destructive_pattern",
            Self::DisallowedRiskClass => "disallowed_risk_class",
            Self::UnknownTool => "unknown_tool",
            Self::PromptHashMismatch => "prompt_hash_mismatch",
            Self::NoMatchingRule => "no_matching_rule",
            Self::LowConfidence => "low_confidence",
            Self::RuleDenied => "rule_denied",
        }
    }
}

/// Verdict emitted by `AutoPolicyEngine::evaluate`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PolicyDecision {
    Allow {
        action: String,
        rule_id: String,
        confidence_bps: u16,
        reason: String,
    },
    Escalate {
        reason: AutoBlockReason,
        detail: String,
    },
}

/// Deterministic 64-bit FNV-1a hash (stable across Rust versions and platforms).
pub fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

/// Stable string label for a `BlockerKind` variant.
pub fn blocker_kind_label(kind: &BlockerKind) -> String {
    match kind {
        BlockerKind::SudoPassword => "SudoPassword".to_string(),
        BlockerKind::McpPermission => "McpPermission".to_string(),
        BlockerKind::FileWrite => "FileWrite".to_string(),
        BlockerKind::ToolApproval => "ToolApproval".to_string(),
        BlockerKind::YesNo => "YesNo".to_string(),
        BlockerKind::Stall => "Stall".to_string(),
        BlockerKind::Custom(name) => format!("Custom({name})"),
    }
}

/// Scrubs any secret-classified line using `crate::pane::redact::classify`.
/// Lines flagged as `Exclusion::Secret` are replaced entirely with `"[REDACTED]"`.
pub fn redact_text(input: &str) -> String {
    input
        .lines()
        .map(|line| {
            if classify(line) == Some(Exclusion::Secret) {
                "[REDACTED]"
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Generalizes filesystem paths and integer literals so recurring prompts share a signature.
pub fn normalize_prompt_tail(lines: &[String]) -> String {
    let mut out = Vec::with_capacity(lines.len());
    for line in lines {
        let scrubbed = if classify(line) == Some(Exclusion::Secret) {
            "[REDACTED]".to_string()
        } else {
            line.split_whitespace()
                .map(generalize_token)
                .collect::<Vec<_>>()
                .join(" ")
        };
        if !scrubbed.is_empty() {
            out.push(scrubbed);
        }
    }
    out.join(" | ")
}

fn generalize_token(tok: &str) -> &str {
    if tok.starts_with('/') || tok.starts_with("./") || tok.starts_with("~/") {
        return "<PATH>";
    }
    if tok.len() >= 2
        && tok.bytes().all(|b| b.is_ascii_digit() || matches!(b, b':' | b'.' | b'-'))
        && tok.bytes().any(|b| b.is_ascii_digit())
    {
        return "<NUM>";
    }
    if !tok.is_empty() && tok.bytes().all(|b| b.is_ascii_digit()) {
        return "<NUM>";
    }
    let core = tok.trim_end_matches(['?', ',', ';', ':', ')', ']']);
    if !core.is_empty() && core.bytes().all(|b| b.is_ascii_digit()) {
        return "<NUM>";
    }
    tok
}

/// Computes `"<16-hex-fnv1a>:<redacted-summary>"` (summary capped at 120 chars).
pub fn compute_prompt_signature(lines: &[String]) -> String {
    let normalized = normalize_prompt_tail(lines);
    let hash = fnv1a_64(normalized.as_bytes());
    let summary: String = normalized.chars().take(120).collect();
    format!("{hash:016x}:{summary}")
}

/// Checks whether `cwd` sits at or beneath `prefix` on a path-separator boundary.
pub fn cwd_matches_prefix(cwd: Option<&str>, prefix: Option<&str>) -> bool {
    let Some(pfx) = prefix.map(str::trim).filter(|s| !s.is_empty()) else {
        return true;
    };
    let Some(cur) = cwd.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    let pfx_norm = pfx.trim_end_matches('/');
    if pfx_norm.is_empty() {
        return cur.starts_with('/');
    }
    cur == pfx_norm
        || cur
            .strip_prefix(pfx_norm)
            .is_some_and(|rest| rest.starts_with('/') || rest.starts_with('\\'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_signature_generalizes_paths_and_numbers_deterministically() {
        let a = vec![
            "Allow edit /home/alice/work/src/main.rs line 42?".to_string(),
            "Token count: 1200".to_string(),
        ];
        let b = vec![
            "Allow edit /home/bob/other/lib.rs line 999?".to_string(),
            "Token count: 55".to_string(),
        ];
        let sig_a = compute_prompt_signature(&a);
        let sig_b = compute_prompt_signature(&b);
        assert_eq!(sig_a, sig_b);
        assert!(sig_a.contains(':'), "expected '<hash>:<summary>', got {sig_a}");
    }

    #[test]
    fn redact_text_replaces_secret_lines_without_leaking_value() {
        let raw = "step 1 ok\nexport API_TOKEN=hunter2-super-secret-value\nAllow [y/N]?";
        let scrubbed = redact_text(raw);
        assert!(!scrubbed.contains("hunter2"), "secret leaked: {scrubbed}");
        assert!(scrubbed.contains("[REDACTED]"), "missing marker: {scrubbed}");
        assert!(scrubbed.contains("Allow [y/N]?"));
    }

    #[test]
    fn cwd_prefix_checks_component_boundary() {
        assert!(cwd_matches_prefix(Some("/srv/repo/sub"), Some("/srv/repo")));
        assert!(cwd_matches_prefix(Some("/srv/repo"), Some("/srv/repo")));
        assert!(!cwd_matches_prefix(Some("/srv/repo-other"), Some("/srv/repo")));
        assert!(!cwd_matches_prefix(None, Some("/srv/repo")));
        assert!(cwd_matches_prefix(None, None));
    }
}
