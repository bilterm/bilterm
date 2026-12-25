//! Action operations for `DirectorState` and `Modal::DirectorConsole`.

use serde::{Deserialize, Serialize};
use super::types::{AdviceProposal, PaneTargetKey};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum DirectorOp {
    Open,
    Close,
    Toggle,
    /// Opens the console as the floating (non-modal) window, or turns the modal into it.
    Float,
    /// Turns the floating window back into the modal console.
    Unfloat,
    /// Places the floating window at column `x`, row `y` of the workspace; `None` restores the default.
    Move { pos: Option<[u16; 2]> },
    /// Sizes the floating window (columns, rows; clamped to the workspace); `None` restores the default.
    Size { size: Option<[u16; 2]> },
    Status,
    Queue { filter: Option<String>, include_snoozed: bool },
    Inspect { key: PaneTargetKey },
    Unblock { key: PaneTargetKey, choice: Option<String>, text: Option<String>, force_echo_lock: bool },
    BatchUnblock { keys: Vec<PaneTargetKey>, choice: String },
    Snooze { key: PaneTargetKey, secs: Option<u64> },
    SetAdvice { target: PaneTargetKey, prompt_hash: u64, proposals: Vec<AdviceProposal> },
    ClearAdvice { target: PaneTargetKey },
    RequestAdvice {
        /// `None` targets the currently selected console row (used by keybinding `g`).
        target: Option<PaneTargetKey>,
    },
    AcceptTopAdvice,
    CopyTopAdviceToReply,
    /// Decision learning / auto-orchestration ops (Spec 4, `learning_ops.rs`).
    Learning(super::learning_ops::LearningOp),
}

fn advice_eq(a: &AdviceProposal, b: &AdviceProposal) -> bool {
    a.id == b.id
        && a.rank == b.rank
        && a.action == b.action
        && a.payload == b.payload
        // Bitwise comparison keeps `PartialEq` consistent with `Eq` on `Action`.
        && a.confidence.to_bits() == b.confidence.to_bits()
        && a.risk_class == b.risk_class
        && a.rationale == b.rationale
        && a.source == b.source
        && a.created_at_ms == b.created_at_ms
}

impl PartialEq for DirectorOp {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Open, Self::Open)
            | (Self::Close, Self::Close)
            | (Self::Toggle, Self::Toggle)
            | (Self::Float, Self::Float)
            | (Self::Unfloat, Self::Unfloat)
            | (Self::Status, Self::Status) => true,
            (Self::Move { pos: a }, Self::Move { pos: b }) => a == b,
            (Self::Size { size: a }, Self::Size { size: b }) => a == b,
            (
                Self::Queue { filter: f1, include_snoozed: s1 },
                Self::Queue { filter: f2, include_snoozed: s2 },
            ) => f1 == f2 && s1 == s2,
            (Self::Inspect { key: k1 }, Self::Inspect { key: k2 }) => k1 == k2,
            (
                Self::Unblock { key: k1, choice: c1, text: t1, force_echo_lock: f1 },
                Self::Unblock { key: k2, choice: c2, text: t2, force_echo_lock: f2 },
            ) => k1 == k2 && c1 == c2 && t1 == t2 && f1 == f2,
            (
                Self::BatchUnblock { keys: k1, choice: c1 },
                Self::BatchUnblock { keys: k2, choice: c2 },
            ) => k1 == k2 && c1 == c2,
            (
                Self::Snooze { key: k1, secs: s1 },
                Self::Snooze { key: k2, secs: s2 },
            ) => k1 == k2 && s1 == s2,
            (
                Self::SetAdvice { target: t1, prompt_hash: h1, proposals: p1 },
                Self::SetAdvice { target: t2, prompt_hash: h2, proposals: p2 },
            ) => {
                t1 == t2
                    && h1 == h2
                    && p1.len() == p2.len()
                    && p1.iter().zip(p2.iter()).all(|(a, b)| advice_eq(a, b))
            }
            (Self::ClearAdvice { target: t1 }, Self::ClearAdvice { target: t2 }) => t1 == t2,
            (Self::RequestAdvice { target: t1 }, Self::RequestAdvice { target: t2 }) => t1 == t2,
            (Self::AcceptTopAdvice, Self::AcceptTopAdvice)
            | (Self::CopyTopAdviceToReply, Self::CopyTopAdviceToReply) => true,
            (Self::Learning(a), Self::Learning(b)) => a == b,
            _ => false,
        }
    }
}

impl Eq for DirectorOp {}

impl DirectorOp {
    pub fn colon_form(&self) -> String {
        match self {
            Self::Open => ":director open".to_string(),
            Self::Close => ":director close".to_string(),
            Self::Toggle => ":unblock".to_string(),
            Self::Float => ":director float".to_string(),
            Self::Unfloat => ":director unfloat".to_string(),
            Self::Move { pos: Some([x, y]) } => format!(":director move {x} {y}"),
            Self::Move { pos: None } => ":director move default".to_string(),
            Self::Size { size: Some([w, h]) } => format!(":director size {w} {h}"),
            Self::Size { size: None } => ":director size default".to_string(),
            Self::Status => ":director status".to_string(),
            Self::Queue { filter, include_snoozed } => {
                let mut cmd = ":director queue".to_string();
                if *include_snoozed {
                    cmd.push_str(" --all");
                }
                if let Some(f) = filter.as_deref().filter(|s| !s.is_empty()) {
                    cmd.push(' ');
                    cmd.push_str(f);
                }
                cmd
            }
            Self::Inspect { key } => format!(":director inspect {}:{}:{}", key.0, key.1, key.2),
            Self::Unblock { key, choice, .. } => match choice {
                Some(c) => format!(":director unblock {}:{}:{} {c}", key.0, key.1, key.2),
                None => format!(":director unblock {}:{}:{}", key.0, key.1, key.2),
            },
            Self::BatchUnblock { .. } => ":director batch".to_string(),
            Self::Snooze { key, secs } => format!(":director snooze {}:{}:{} {}", key.0, key.1, key.2, secs.unwrap_or(300)),
            Self::SetAdvice { target, prompt_hash, proposals } => {
                let json = serde_json::to_string(proposals).unwrap_or_else(|_| "[]".to_string());
                format!(":director advice set {}:{}:{} {prompt_hash} {json}", target.0, target.1, target.2)
            }
            Self::ClearAdvice { target } => format!(":director advice clear {}:{}:{}", target.0, target.1, target.2),
            Self::RequestAdvice { target: Some(t) } => format!(":director advice request {}:{}:{}", t.0, t.1, t.2),
            Self::RequestAdvice { target: None } => ":director advice request".to_string(),
            Self::AcceptTopAdvice => ":director advice accept".to_string(),
            Self::CopyTopAdviceToReply => ":director advice copy".to_string(),
            Self::Learning(op) => op.colon_form(),
        }
    }
}
