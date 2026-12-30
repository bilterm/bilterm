//! What a pane is running right now: the agent CLI (if any) and the foreground program.
//! Refreshed by the throttled probe in `crate::wm::pane_activity`; the pane only stores it.

use std::time::{Duration, Instant};

use super::CompositePane;
use serde::{Deserialize, Serialize};

/// Where a session id came from; the derived order is the precedence (`Hook` strongest).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IdSource {
    Hook,
    Pidfile,
    Argv,
    Scrape,
    #[default]
    None,
}

impl IdSource {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Hook => "hook",
            Self::Pidfile => "pidfile",
            Self::Argv => "argv",
            Self::Scrape => "scrape",
            Self::None => "none",
        }
    }

    /// `true` for the default (skip when serialising).
    pub fn is_none(&self) -> bool {
        *self == Self::None
    }
}

/// The non-default configuration directory an agent process was started with
/// (`CLAUDE_CONFIG_DIR` and its peers, `crate::wm::agent_profile`). Nothing else from its
/// environment is ever read out or stored.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedProfile {
    /// Display name (`claude-ultra`); `None` when the directory is the agent's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Absolute configuration directory.
    #[serde(default)]
    pub dir: String,
}

/// Identity of the conversation an agent pane was in, captured at checkpoint time so a restore
/// can reopen that exact conversation (`docs/plans/session-restore-resume.md` section 1).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedAgent {
    /// Registry id: `claude`, `agy`, `cursor-agent`, `grok`, `codex`, ...
    #[serde(default)]
    pub agent: String,
    /// Exact conversation / session id; `None` when no source could name it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// Where `session_id` came from.
    #[serde(default, skip_serializing_if = "IdSource::is_none")]
    pub id_source: IdSource,
    /// User flags worth keeping on resume (`--model X`, `--mode accept-edits`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resume_flags: Vec<String>,
    /// Start time of the foreground process the id was read for (guards pid reuse).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fg_pid_start: Option<u64>,
    /// Unix seconds of the observation.
    #[serde(default)]
    pub observed_at: u64,
    /// Which account / configuration the agent runs with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<SavedProfile>,
}

/// How often a pane's agent conversation id is re-read (it is a small file read per agent pane).
pub const IDENT_EVERY: Duration = Duration::from_secs(5);

/// Cached conversation identity of a pane's agent and when it was last read.
#[derive(Clone, Debug, Default)]
pub struct AgentIdentSlot {
    saved: Option<SavedAgent>,
    probed_at: Option<Instant>,
}

/// Agent and foreground program of one pane.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PaneActivity {
    /// Agent id (`claude`, `codex`, or a `[agents.<name>]` profile name), if one is running.
    pub agent: Option<String>,
    /// Foreground program (the shell's own name when the shell itself is in the foreground);
    /// empty when unknown.
    pub process: String,
}

impl CompositePane {
    /// Last probed activity.
    pub fn activity(&self) -> &PaneActivity {
        &self.activity
    }

    /// Stores the probed activity; `true` when it changed.
    pub fn set_activity(&mut self, activity: PaneActivity) -> bool {
        let changed = self.activity != activity;
        self.activity = activity;
        changed
    }

    /// The cached agent identity for the checkpoint (`None` for a plain shell).
    pub fn saved_agent(&self) -> Option<&SavedAgent> {
        self.agent_ident.saved.as_ref()
    }

    /// `true` when the identity is due for a re-read (at most once per [`IDENT_EVERY`]).
    pub fn agent_ident_due(&self, now: Instant) -> bool {
        self.agent_ident.probed_at.is_none_or(|t| now.saturating_duration_since(t) >= IDENT_EVERY)
    }

    /// Stores a fresh identity (or clears it) and the time it was read.
    pub fn set_saved_agent(&mut self, saved: Option<SavedAgent>, now: Instant) {
        self.agent_ident.saved = saved;
        self.agent_ident.probed_at = Some(now);
    }

    /// Seeds the identity from a restored checkpoint without starting the throttle, so the next
    /// probe re-reads it while a checkpoint taken before then still carries the id.
    pub fn seed_saved_agent(&mut self, saved: Option<SavedAgent>) {
        self.agent_ident.saved = saved;
        self.agent_ident.probed_at = None;
    }

    /// Test hook: makes the identity due for a re-read at once.
    #[cfg(test)]
    pub fn clear_agent_ident_throttle_for_test(&mut self) {
        self.agent_ident.probed_at = None;
    }
}
