//! Wall: one message to every AI agent and terminal (`docs/plans/wall.md`).
//!
//! - [`WallOp`] is the one operation type (`Action::Wall`), applied by `WindowManager::wall_apply`;
//! - `history` holds the private `0600` message file;
//! - `deliver` is the per-pane delivery engine (send, tick, expiry, cancel, retry);
//! - `prompt` tells whether an agent's input box is empty (unknown counts as a draft).

use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::wm::fg_probe::Foreground;

mod deliver;
mod history;
pub mod layout;
pub mod op;
pub mod prompt;
pub mod window;

pub use deliver::{QUIET, WallSender};

pub use history::history_file_in;
pub use op::{WallOp, WallSend};
pub use window::{CursorMove, WallFocus, WindowOp};

/// Largest message, after sanitising.
pub const MAX_TEXT_BYTES: usize = 4096;
/// Messages kept in the history.
pub const MAX_HISTORY: usize = 500;

/// Who a message is for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WallScope {
    #[default]
    Everyone,
    Agents,
    Terminals,
    /// Agents and terminals of the active session.
    Session,
}

impl WallScope {
    pub const ALL: [WallScope; 4] = [Self::Everyone, Self::Agents, Self::Terminals, Self::Session];

    pub fn label(self) -> &'static str {
        match self {
            Self::Everyone => "everyone",
            Self::Agents => "agents",
            Self::Terminals => "terminals",
            Self::Session => "this session",
        }
    }

    /// RPC / JSON token.
    pub fn token(self) -> &'static str {
        match self {
            Self::Session => "session",
            other => other.label(),
        }
    }

    pub fn parse(token: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.token() == token)
    }

    /// `--agents`-style flag of the colon and CLI forms (`""` for everyone).
    pub fn flag(self) -> &'static str {
        match self {
            Self::Everyone => "",
            Self::Agents => "--agents",
            Self::Terminals => "--terminals",
            Self::Session => "--session",
        }
    }

    pub fn next(self) -> Self {
        let i = Self::ALL.iter().position(|s| *s == self).unwrap_or(0);
        Self::ALL[(i + 1) % Self::ALL.len()]
    }
}

/// Why a delivery is still waiting.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WaitReason {
    /// The agent is working.
    Working,
    /// Something is in the prompt, or its state cannot be told.
    Draft,
    /// An approval question is open.
    Question,
}

impl WaitReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::Draft => "draft",
            Self::Question => "question",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", tag = "state", content = "reason")]
pub enum DeliveryState {
    Submitted,
    Waiting(WaitReason),
    Noticed,
    Skipped(String),
    Failed(String),
    Cancelled,
}

impl DeliveryState {
    pub fn is_waiting(&self) -> bool {
        matches!(self, Self::Waiting(_))
    }

    /// `submitted`, `waiting(draft)`, `skipped(editor window)`, ...
    pub fn text(&self) -> String {
        match self {
            Self::Submitted => "submitted".into(),
            Self::Waiting(r) => format!("waiting({})", r.as_str()),
            Self::Noticed => "noticed".into(),
            Self::Skipped(r) => format!("skipped({r})"),
            Self::Failed(r) => format!("failed({r})"),
            Self::Cancelled => "cancelled".into(),
        }
    }
}

/// One pane's copy of a message.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WallDelivery {
    pub session: String,
    pub pane: usize,
    pub name: String,
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(flatten)]
    pub state: DeliveryState,
    /// Spawn generation of the pane; only meaningful inside the process that sent the message, so
    /// it is never saved (a waiting delivery is not resumed after a restart).
    #[serde(skip)]
    pub(crate) spawn_gen: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WallMessage {
    pub id: u64,
    pub ts_ms: u64,
    pub sender: String,
    pub text: String,
    #[serde(default)]
    pub scope: WallScope,
    #[serde(default)]
    pub from_api: bool,
    pub deliveries: Vec<WallDelivery>,
}

impl WallMessage {
    pub fn waiting(&self) -> usize {
        self.deliveries.iter().filter(|d| d.state.is_waiting()).count()
    }

    /// `2 submitted, 1 waiting, 3 noticed` (zero groups left out).
    pub fn summary(&self) -> String {
        let count = |f: fn(&DeliveryState) -> bool| self.deliveries.iter().filter(|d| f(&d.state)).count();
        let groups: [(usize, &str); 6] = [
            (count(|s| matches!(s, DeliveryState::Submitted)), "submitted"),
            (count(DeliveryState::is_waiting), "waiting"),
            (count(|s| matches!(s, DeliveryState::Noticed)), "noticed"),
            (count(|s| matches!(s, DeliveryState::Skipped(_))), "skipped"),
            (count(|s| matches!(s, DeliveryState::Failed(_))), "failed"),
            (count(|s| matches!(s, DeliveryState::Cancelled)), "cancelled"),
        ];
        let parts: Vec<String> = groups.iter().filter(|(n, _)| *n > 0).map(|(n, w)| format!("{n} {w}")).collect();
        parts.join(", ")
    }
}

/// Characters that reorder what is on screen without being control characters.
fn is_bidi_control(c: char) -> bool {
    matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200e}' | '\u{200f}' | '\u{061c}')
}

/// Removes escape sequences and control characters (newlines stay, tabs become spaces).
pub fn clean_text(raw: &str) -> String {
    let unified = raw.replace("\r\n", "\n").replace('\r', "\n");
    crate::wm::prompt_queue::strip_ansi(&unified)
        .chars()
        .map(|c| if c == '\t' { ' ' } else { c })
        .filter(|c| *c == '\n' || !(c.is_control() || is_bidi_control(*c)))
        .collect()
}

/// [`clean_text`] plus the limits a message must meet to be sent.
pub fn sanitize_message(raw: &str) -> Result<String, String> {
    let text = clean_text(raw).trim_start_matches('\n').trim_end().to_string();
    if text.is_empty() {
        return Err("wall: the message is empty".into());
    }
    if text.len() > MAX_TEXT_BYTES {
        return Err(format!("wall: the message is {} bytes; at most {MAX_TEXT_BYTES}", text.len()));
    }
    Ok(text)
}

/// First line of `text`, at most `max` characters.
pub fn preview(text: &str, max: usize) -> String {
    let first = text.lines().next().unwrap_or("");
    let mut out: String = first.chars().take(max).collect();
    if first.chars().count() > max || text.lines().count() > 1 {
        out.push('…');
    }
    out
}

/// What the engine remembers about a pane it is waiting on.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PaneWatch {
    /// Output byte counter at the last change.
    pub bytes: usize,
    /// When it last changed.
    pub since: Instant,
    /// Output byte counter when the last wall was submitted to this pane.
    pub submitted_bytes: Option<usize>,
}

/// Wall state on the [`crate::wm::WindowManager`].
#[derive(Default)]
pub struct WallState {
    pub(crate) history: Vec<WallMessage>,
    pub(crate) loaded: bool,
    /// Ids created here and not yet written.
    pub(crate) created: BTreeSet<u64>,
    /// Ids changed here and not yet written.
    pub(crate) changed: BTreeSet<u64>,
    /// Ids deleted here and not yet written.
    pub(crate) removed: BTreeSet<u64>,
    /// Expiry of the waiting deliveries, by message id.
    pub(crate) deadlines: BTreeMap<u64, Instant>,
    /// By pane spawn generation.
    pub(crate) watch: BTreeMap<u64, PaneWatch>,
    pub(crate) last_eval: Option<Instant>,
    /// Test seam: the foreground program of a pane, by spawn generation.
    pub(crate) foreground: BTreeMap<u64, Foreground>,
    pub(crate) window: window::WallWindowState,
    /// Message the pop-up notice shows until it is dismissed.
    pub(crate) notice: Option<u64>,
    pub(crate) counted: Option<Instant>,
    /// Why the history could not be read or written.
    pub(crate) warning: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_characters_and_escapes_are_removed() {
        let raw = "a\x1b[31mred\x1b[0m\x07\x00\x08b\tc\x1b]0;title\x07d\u{9b}2Je\u{202e}f\x7f\r\ng\rh";
        assert_eq!(clean_text(raw), "aredb cd2Jef\ng\nh");
        assert!(!clean_text("x\x1b[201~y\x1b").contains('\x1b'));
    }

    #[test]
    fn the_limit_is_4_kib_after_sanitising() {
        assert!(sanitize_message(&"x".repeat(MAX_TEXT_BYTES)).is_ok());
        assert!(sanitize_message(&"x".repeat(MAX_TEXT_BYTES + 1)).unwrap_err().contains("4096"));
        assert!(sanitize_message(" \x1b[0m\n ").is_err());
    }
}
