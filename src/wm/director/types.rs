//! Shared Director types exported to Specs 2–4.

use std::collections::BTreeSet;
use serde::{Deserialize, Serialize};

use crate::pane::PaneId;
use crate::wm::tool_registry::{BlockerKind, RiskClass};

/// Canonical cross-daemon pane key: `(origin, session, pane_id)`.
pub type PaneTargetKey = (String, String, PaneId);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptChoice {
    pub key: String,
    pub label: String,
    pub payload: String,
    pub risk_hint: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum DaemonHealth {
    Healthy,
    Unreachable { reason: String, backoff_ms: u64 },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdviceAction {
    SendChoice(String),
    SendText(String),
    Interrupt,
    EscalateHuman,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AdviceProposal {
    pub id: String,
    pub rank: u8,
    pub action: AdviceAction,
    pub payload: String,
    pub confidence: f32,
    pub risk_class: RiskClass,
    pub rationale: String,
    pub source: String,
    pub created_at_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BlockerSnapshot {
    pub origin: String,
    pub session: String,
    pub pane_id: PaneId,
    pub pane_key: String,
    pub coords: String,
    pub tool_id: Option<String>,
    pub binding_kind: String,
    pub state: String,
    pub blocker_kind: BlockerKind,
    pub password_locked: bool,
    pub read_only: bool,
    pub prompt_tail: Vec<String>,
    pub prompt_hash: u64,
    pub parsed_choices: Vec<PromptChoice>,
    pub blocked_since_ms: u64,
    pub snoozed_until_ms: Option<u64>,
    pub advice: Vec<AdviceProposal>,
}

impl BlockerSnapshot {
    pub fn target_key(&self) -> PaneTargetKey {
        (self.origin.clone(), self.session.clone(), self.pane_id)
    }

    pub fn is_snoozed(&self, now_ms: u64) -> bool {
        self.snoozed_until_ms.is_some_and(|until| until > now_ms)
    }

    pub fn priority_rank(&self) -> u8 {
        match self.state.as_str() {
            "blocked" => 0,
            "errored" => 1,
            _ => 2,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DirectorConsoleState {
    pub selected: usize,
    pub filter: String,
    pub filter_active: bool,
    pub detail_scroll: usize,
    pub reply_open: bool,
    pub reply_text: String,
    pub multi_select: BTreeSet<PaneTargetKey>,
    pub last_message: Option<String>,
}
