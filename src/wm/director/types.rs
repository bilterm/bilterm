//! Shared Director types exported to Specs 2–4.

use std::collections::BTreeSet;
use std::fmt;
use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize};

use crate::pane::PaneId;
use crate::wm::tool_registry::{BlockerKind, RiskClass};

/// Canonical cross-daemon pane key: `(origin, session, pane_id)`.
pub type PaneTargetKey = (String, String, PaneId);

pub(crate) fn validate_origin(origin: &str) -> Result<(), String> {
    if origin == "local" {
        return Ok(());
    }
    if let Some(peer) = origin.strip_prefix("daemon:")
        && crate::secure_fs::validate_safe_name(peer).is_ok()
    {
        return Ok(());
    }
    Err("invalid origin (expected 'local' or 'daemon:<safe-name>')".to_string())
}

pub(crate) fn parse_target_key(raw: &str) -> Result<PaneTargetKey, String> {
    // Split from the right so daemon origins containing colons (e.g. `daemon:node2:main:1`) round-trip.
    let mut parts = raw.rsplitn(3, ':');
    let pane_raw = parts.next().ok_or("target key needs origin:session:pane")?;
    let session = parts
        .next()
        .filter(|s| !s.is_empty())
        .ok_or("target key needs origin:session:pane")?;
    let origin = parts
        .next()
        .filter(|s| !s.is_empty())
        .ok_or("target key needs origin:session:pane")?;
    validate_origin(origin)?;
    if pane_raw.is_empty() || !pane_raw.bytes().all(|b| b.is_ascii_digit()) {
        return Err("pane id in target key must be ASCII digits".to_string());
    }
    let pane_id = pane_raw
        .parse::<usize>()
        .map_err(|_| "pane id in target key is out of range")?;
    Ok((origin.to_string(), session.to_string(), pane_id))
}

fn deserialize_u64_or_str<'de, D>(deserializer: D) -> Result<u64, D::Error>
where
    D: Deserializer<'de>,
{
    struct U64OrStr;
    impl Visitor<'_> for U64OrStr {
        type Value = u64;
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("a u64 integer or decimal u64 string")
        }
        fn visit_u64<E>(self, v: u64) -> Result<u64, E> {
            Ok(v)
        }
        fn visit_i64<E: de::Error>(self, v: i64) -> Result<u64, E> {
            u64::try_from(v).map_err(|_| E::custom("prompt_hash must be non-negative"))
        }
        fn visit_str<E: de::Error>(self, v: &str) -> Result<u64, E> {
            v.parse::<u64>().map_err(E::custom)
        }
    }
    deserializer.deserialize_any(U64OrStr)
}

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
    #[serde(deserialize_with = "deserialize_u64_or_str")]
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
