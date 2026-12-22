//! Shared registry types and caps (Phase 50.1 contract, `50.1-CONTRACT.md` section 3).
//!
//! Frozen by plan 50.1-01; plans 02-13 fill providers against these shapes. D-U3: every
//! [`FindRow`] carries a [`ResultSource`].

use std::time::Instant;

use crate::pane::PaneId;
use crate::wm::agent_state::AgentState;
pub use crate::wm::find_cmd::FindKind;

/// Captured commands kept in memory.
pub const CMD_RING_CAP: usize = 8192;
/// Characters per stored command (`sanitize_display`); one source with the pane outbox.
pub const CMD_CAP: usize = crate::pane::capture::CMD_CAP;
/// Characters per label / title / host.
pub const NAME_CAP: usize = 64;
/// Rows returned / rendered.
pub const FIND_RESULTS_CAP: usize = 500;
/// RPC / MCP default row limit.
pub const FIND_DEFAULT_LIMIT: usize = 50;
/// Characters of a query.
pub const FIND_QUERY_CAP: usize = crate::wm::find_cmd::QUERY_CAP;
/// Newest `history.log` lines read.
pub const FIND_HISTORY_READ_CAP: usize = 20_000;
/// Tail window read from `history.log`.
pub const HISTORY_LOG_BYTES_CAP: u64 = 16 * 1024 * 1024;
/// Session TOMLs / history dirs inspected.
pub const SAVED_SESSIONS_CAP: usize = 512;
/// Bytes read per saved-session file.
pub const SAVED_FILE_BYTES_CAP: u64 = 2 * 1024 * 1024;
/// Panes inspected per saved session.
pub const PANES_PER_SESSION_CAP: usize = 64;
/// `CapturedCommand`s per pane between ticks.
pub const PANE_OUTBOX_CAP: usize = crate::pane::capture::PANE_OUTBOX_CAP;

/// D-U3 source kind of a result.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Origin {
    /// Live in-memory active session state.
    Live,
    /// Live in-memory parked session (`window_manage.background_sessions`).
    LiveParked,
    /// A background daemon instance (`DAEM-07` / Spec 1 federation).
    Daemon,
    /// A saved session file on disk.
    SavedSession,
    /// A `history.log` on disk.
    HistoryLog,
}

impl Origin {
    /// Wire name: `live`, `live-parked`, `daemon`, `saved-session` or `history-log`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::LiveParked => "live-parked",
            Self::Daemon => "daemon",
            Self::SavedSession => "saved-session",
            Self::HistoryLog => "history-log",
        }
    }

    /// Sort priority; lower sorts first (`Live` < `LiveParked` < `Daemon` < `SavedSession` < `HistoryLog`).
    pub fn priority(self) -> u8 {
        match self {
            Self::Live => 0,
            Self::LiveParked => 1,
            Self::Daemon => 2,
            Self::SavedSession => 3,
            Self::HistoryLog => 4,
        }
    }
}

/// Where a result was found (D-U3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResultSource {
    pub origin: Origin,
    /// Workspace session name.
    pub name: String,
    /// Sanitised absolute path; `None` for live rows and in-memory snapshots.
    pub path: Option<String>,
}

impl ResultSource {
    /// A live source for session `name`.
    pub fn live(name: impl Into<String>) -> Self {
        Self { origin: Origin::Live, name: name.into(), path: None }
    }

    /// A live-parked source for background session `name`.
    pub fn live_parked(name: impl Into<String>) -> Self {
        Self { origin: Origin::LiveParked, name: name.into(), path: None }
    }

    /// A daemon source for daemon `name`.
    pub fn daemon(name: impl Into<String>) -> Self {
        Self { origin: Origin::Daemon, name: name.into(), path: None }
    }

    /// UI tag: `live`, `parked:<name>`, `daemon:<name>`, `saved:<name>` or `log:<name>`.
    pub fn label(&self) -> String {
        match self.origin {
            Origin::Live => "live".to_string(),
            Origin::LiveParked => format!("parked:{}", self.name),
            Origin::Daemon => format!("daemon:{}", self.name),
            Origin::SavedSession => format!("saved:{}", self.name),
            Origin::HistoryLog => format!("log:{}", self.name),
        }
    }
}

/// Source-scope toggles shared across RPC, MCP, CLI, and `WindowManager::run_find_with_options`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FindOptions {
    pub include_parked: bool,
    pub include_daemons: bool,
    pub include_all_history: bool,
}

impl Default for FindOptions {
    fn default() -> Self {
        Self {
            include_parked: true,
            include_daemons: true,
            include_all_history: true,
        }
    }
}

/// How a pane reaches its shell.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Transport {
    Local,
    Ssh,
    Tmux,
    SshTmux,
}

impl Transport {
    /// Wire name: `local`, `ssh`, `tmux` or `ssh-tmux`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Ssh => "ssh",
            Self::Tmux => "tmux",
            Self::SshTmux => "ssh-tmux",
        }
    }
}

/// Transport facts about one pane (`remote::transport_of`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransportInfo {
    pub transport: Transport,
    pub host: Option<String>,
    pub tmux_session: Option<String>,
    /// `@2` or `@2:name`.
    pub tmux_window: Option<String>,
    pub tmux_pane: Option<usize>,
    pub tags: Vec<String>,
    pub metadata_only: bool,
    /// `false` when the tracked cwd is a local path that says nothing about a remote shell.
    pub cwd_trusted: bool,
}

impl TransportInfo {
    /// A plain local pane.
    pub fn local() -> Self {
        Self {
            transport: Transport::Local,
            host: None,
            tmux_session: None,
            tmux_window: None,
            tmux_pane: None,
            tags: Vec::new(),
            metadata_only: false,
            cwd_trusted: true,
        }
    }
}

/// When a row's subject last happened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Recency {
    Live(Instant),
    /// ISO timestamp from a log line.
    Logged(String),
    Saved,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentRow {
    pub pane: PaneId,
    pub name: String,
    pub state: AgentState,
    pub since_ms: u64,
    pub profile: Option<String>,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionRow {
    pub name: String,
    pub active: bool,
    pub parent: Option<String>,
    pub pane_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaneRow {
    pub pane: PaneId,
    pub title: String,
    /// Only when `cwd_trusted`.
    pub cwd: Option<String>,
    pub cwd_trusted: bool,
    pub running_command: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryRow {
    pub seq: u64,
    pub pane: Option<PaneId>,
    pub cwd: Option<String>,
    /// Never secret-looking.
    pub command: String,
    pub exit_code: Option<i32>,
    pub duration_ms: Option<u64>,
    pub at: Recency,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirRow {
    pub path: String,
    pub source: String,
    pub window_refs: Vec<String>,
    pub local: bool,
    pub is_git_root: bool,
}

/// Per-kind row payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowData {
    Agent(AgentRow),
    Session(SessionRow),
    Pane(PaneRow),
    History(HistoryRow),
    Dir(DirRow),
}

impl RowData {
    /// `row` key of the JSON shape: `agent|session|pane|history|dir`.
    pub fn row_name(&self) -> &'static str {
        match self {
            Self::Agent(_) => "agent",
            Self::Session(_) => "session",
            Self::Pane(_) => "pane",
            Self::History(_) => "history",
            Self::Dir(_) => "dir",
        }
    }
}

/// One search candidate / result row.
#[derive(Clone, Debug, PartialEq)]
pub struct FindRow {
    /// Which `:find` kind returns this row (`Session` returns `Session` and `Pane` rows).
    pub kind: FindKind,
    /// `agent:<session>/<pane>` | `pane:<session>/<pane>` | `session:<name>` | `history:<session>/<seq>`.
    pub id: String,
    /// Primary text, sanitised, `<= NAME_CAP` (`CMD_CAP` for history).
    pub label: String,
    /// Secondary text, sanitised.
    pub detail: String,
    /// Text the ranker matches (not serialised); contains `label` first.
    pub haystack: String,
    pub source: ResultSource,
    /// Lower-priority origins that also hold the same session name.
    pub also_in: Vec<ResultSource>,
    pub transport: Transport,
    pub host: Option<String>,
    pub tmux_session: Option<String>,
    pub tmux_window: Option<String>,
    pub tmux_pane: Option<usize>,
    pub tags: Vec<String>,
    pub metadata_only: bool,
    pub pane: Option<PaneId>,
    /// Workspace session the row belongs to.
    pub session: String,
    pub data: RowData,
    /// Higher sorts first within an origin and equal score.
    pub order: u64,
    /// Set by `rank::search`.
    pub score: u32,
    /// Char indices into `label`, set by `rank::search`.
    pub matched: Vec<u32>,
    /// Director / haystack metadata fields populated by providers (optional).
    pub tool_id: Option<String>,
    pub agent_state: Option<AgentState>,
    pub blocker_kind: Option<String>,
    pub match_why: Option<String>,
    pub snippet: Option<String>,
    pub daemon_name: Option<String>,
}

impl FindRow {
    /// An empty live row of `kind` for providers to fill in.
    pub fn empty(kind: FindKind) -> Self {
        let data = match kind {
            FindKind::Agent => RowData::Agent(AgentRow {
                pane: 0,
                name: String::new(),
                state: AgentState::Idle,
                since_ms: 0,
                profile: None,
                title: String::new(),
            }),
            FindKind::Session => RowData::Session(SessionRow {
                name: String::new(),
                active: false,
                parent: None,
                pane_count: 0,
            }),
            FindKind::History => RowData::History(HistoryRow {
                seq: 0,
                pane: None,
                cwd: None,
                command: String::new(),
                exit_code: None,
                duration_ms: None,
                at: Recency::Saved,
            }),
            FindKind::Dir => RowData::Dir(DirRow {
                path: String::new(),
                source: String::new(),
                window_refs: Vec::new(),
                local: true,
                is_git_root: false,
            }),
        };
        Self {
            kind,
            id: String::new(),
            label: String::new(),
            detail: String::new(),
            haystack: String::new(),
            source: ResultSource::live(""),
            also_in: Vec::new(),
            transport: Transport::Local,
            host: None,
            tmux_session: None,
            tmux_window: None,
            tmux_pane: None,
            tags: Vec::new(),
            metadata_only: false,
            pane: None,
            session: String::new(),
            data,
            order: 0,
            score: 0,
            matched: Vec::new(),
            tool_id: None,
            agent_state: None,
            blocker_kind: None,
            match_why: None,
            snippet: None,
            daemon_name: None,
        }
    }
}

/// Everything the live workspace knows, no disk I/O.
#[derive(Clone, Debug, Default)]
pub struct Registry {
    pub agents: Vec<FindRow>,
    pub panes: Vec<FindRow>,
    pub sessions: Vec<FindRow>,
    pub history: Vec<FindRow>,
    pub masked: usize,
}

/// A ranked, capped result list.
#[derive(Clone, Debug)]
pub struct FindResults {
    pub kind: FindKind,
    pub query: String,
    pub rows: Vec<FindRow>,
    pub total: usize,
    pub truncated: bool,
    pub masked: usize,
}

impl FindResults {
    /// No rows, nothing masked.
    pub fn empty(kind: FindKind, query: &str) -> Self {
        Self { kind, query: query.to_string(), rows: Vec::new(), total: 0, truncated: false, masked: 0 }
    }
}

/// Per-open cache of disk reads (saved sessions, parsed `history.log` rows, masked count).
///
/// `registry::saved` (plan 11) checks `is_loaded(kind)`, reads from disk when `false`, then calls
/// `store(kind, rows)` and `add_masked(n)`; later calls reuse `cached(kind)`. `invalidate()` drops
/// everything (a new `:find` open, or the window closing).
#[derive(Debug, Default)]
pub struct DiskCache {
    loaded: [bool; 4],
    rows: [Vec<FindRow>; 4],
    masked: usize,
}

impl DiskCache {
    /// Forgets every loaded read.
    pub fn invalidate(&mut self) {
        *self = Self::default();
    }

    /// Whether `kind` was already read from disk since the last `invalidate()`.
    pub fn is_loaded(&self, kind: FindKind) -> bool {
        self.loaded[kind.index()]
    }

    /// Rows stored for `kind` (empty until `store`).
    pub fn cached(&self, kind: FindKind) -> &[FindRow] {
        &self.rows[kind.index()]
    }

    /// Stores the rows read for `kind` and marks it loaded.
    pub fn store(&mut self, kind: FindKind, rows: Vec<FindRow>) {
        self.rows[kind.index()] = rows;
        self.loaded[kind.index()] = true;
    }

    /// Secret-looking lines masked while reading from disk.
    pub fn masked(&self) -> usize {
        self.masked
    }

    /// Adds `n` to the masked count.
    pub fn add_masked(&mut self, n: usize) {
        self.masked = self.masked.saturating_add(n);
    }
}

/// One command in the in-memory ring.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapturedEntry {
    pub seq: u64,
    pub pane: PaneId,
    pub session: String,
    pub command: String,
    pub cwd: Option<String>,
    pub host: Option<String>,
    pub at: Instant,
    pub block_row: Option<usize>,
    pub exit_code: Option<i32>,
    pub duration_ms: Option<u64>,
    pub exit_logged: bool,
}
