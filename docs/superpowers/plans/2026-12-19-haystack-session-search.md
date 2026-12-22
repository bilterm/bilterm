# Cross-Session Fuzzy & Semantic "Haystack" Search Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Extend `bilterm_find`, `bilterm_session_find`, and `bilterm_sem_resolve` to search across 30–80+ active, parked (`window_manage.background_sessions`), federated daemon, saved, and `history.log` sessions enriched with Spec 1 `ToolRegistry` / `BlockerSnapshot` metadata without dropping matches, with structured `key:value` pre-filters and `< 50ms` incremental history caching.

**Architecture:** Raise registry, session-find, and semantic scale caps (`SAVED_SESSIONS_CAP -> 512`, `FIND_RESULTS_CAP -> 500`, `CMD_RING_CAP -> 8192`, `PANE_CAP -> 1024`, `MAX_TARGETS -> 1024`), add `Origin::LiveParked` between `Origin::Live` and `Origin::Daemon`, introduce an mtime/byte-length cached `CrossSessionHistoryIndex` (`src/wm/registry/history_index.rs`) plus structured filter parser (`src/wm/registry/filter.rs`), and feed parked/daemon/tool metadata uniformly through `registry`, `session_find`, `semantic`, `find_ui`, and all `UNI-R01` surfaces.

**Tech Stack:** Rust 1.88+ (Edition 2024), `nucleo-matcher = "0.3.1"` (already in `Cargo.toml:43`), `ratatui = "0.30.0"`, `crossterm = "0.29.0"`, `tempfile` (dev), existing `crate::pane::redact`, `crate::pane::history_store`, `crate::secure_fs`, `crate::vt::sanitize_display`, `crate::wm::semantic`.

## Global Constraints

- **Module Size (`ARCH-R04`):** Keep every Rust source file under `src/**/*.rs` ≤ 1000 lines (hard test backstop 1200). `src/api/rpc_dispatch.rs` is 919 lines and `src/api/mcp.rs` is 1039 lines — keep additions minimal by placing parsing helpers in `src/api/rpc_find.rs` (76 lines) and `src/api/rpc_semantic.rs` (94 lines).
- **Unified `Action` Dispatch (`ARCH-R01`, `UNI-R01`):** Every user-triggerable action lowers to `Action::Find`, `Action::SessionFind`, or `Action::Semantic` through `WindowManager::apply`. No new top-level `Action` variant is required; `FindOp::JumpDirector` sits inside `Action::Find`.
- **Encapsulated State (`ARCH-R02`):** Keep `WindowManager.registry`, `WindowManager.session_find`, and `WindowManager.window_manage` private; read parked sessions from `wm.window_manage.background_sessions` only inside `wm` child modules or via `wm.window_manage()`.
- **Origin Priority Order (Spec 2 §2.1):** `Origin::Live (0) > Origin::LiveParked (1) > Origin::Daemon (2) > Origin::SavedSession (3) > Origin::HistoryLog (4)`.
- **Security (`SEC-R01..04`):**
  - Filter every `history.log` command, running command, and scrollback snippet through `crate::pane::redact::classify` (`src/pane/redact.rs`); drop `Exclusion::Secret` entries and increment the numeric `masked` counter — never store, return, log, or match secret text.
  - Validate session directory names in `CrossSessionHistoryIndex` with `crate::secure_fs::validate_safe_name` (rejects `..`, `/`, `\`, `.`, NUL, > 64 chars, Windows device names). Use `fs::symlink_metadata` so symlinks are never followed.
  - Never index or emit daemon auth tokens.
  - Skip scrollback snippet extraction for password-locked panes (`pane.is_injection_password_locked()`).
  - Note: keep `src/wm/registry/saved.rs::valid_name` unchanged so its existing unit test accepting `"my-work_2.v1"` (`saved.rs:522`) stays green.
- **Scale Caps (Verified):**
  - `CMD_RING_CAP`: `2048 -> 8192` (`src/wm/registry/types.rs:13`)
  - `FIND_RESULTS_CAP`: `200 -> 500` (`src/wm/registry/types.rs:19`)
  - `SAVED_SESSIONS_CAP`: `64 -> 512` (`src/wm/registry/types.rs:29`)
  - `PANE_CAP`: `256 -> 1024` (`src/wm/session_find/matcher.rs:16`)
  - `LIMIT_MAX`: `200 -> 500` (`src/wm/session_find/query.rs:10`)
  - `MAX_TARGETS`: `256 -> 1024` (`src/wm/semantic/mod.rs:41`)
- **Performance:** Incremental mtime + byte-len cache keeps 80-session `history.log` + 320-pane search `< 50ms` in headless benchmark tests; bounded `500`-result cap prevents OOM/IPC bloat.
- **Upstream Contract (Spec 1 Dependency):** Tasks 3, 4, 5, and 7 assume Spec 1 exposes read-only accessors on `WindowManager`:
  - `wm.tool_registry().bound_tool_id(session: &str, pane_id: PaneId) -> Option<&str>`
  - `wm.director().snapshot_for(origin: &str, session: &str, pane_id: PaneId) -> Option<&BlockerSnapshot>`
  - `wm.director().daemon_snapshots() -> &[BlockerSnapshot]`
  - `wm.director_open_focused(origin: &str, session: &str, pane_id: PaneId)` (called by `FindOp::JumpDirector`)
  - `BlockerSnapshot` fields: `origin: String` (`"local"` or `"daemon:<name>"`), `session: String`, `pane_id: PaneId`, `coords: Option<String>`, `tool_id: Option<String>`, `state: AgentState`, `blocker_kind: BlockerKind` (with `.as_str() -> &'static str`), `password_locked: bool`, `prompt_tail: Vec<String>`.
- **Verification (`scripts/verify.sh`):** Use `-q` for targeted cargo runs; run `./scripts/verify.sh` as the final gate.

---

## Parallel Execution Map

Every wave compiles independently and has strictly disjoint file ownership across concurrent subagents.

| Wave | Task | Parallel With | Owned Files | Depends On |
|------|------|---------------|-------------|------------|
| 1 | **Task 1:** Registry Types, Caps, `Origin::LiveParked` & `FindOptions` | — | `src/wm/registry/types.rs`, `src/colon_command/execute_find.rs` (match arm + JSON fields + status suffix), `tests/phase50_1_find_seam.rs`, `tests/phase50_1_rank.rs` | Spec 1 |
| 2 | **Task 2:** `CrossSessionHistoryIndex` & `RegistryState` Options Wiring | Tasks 3, 4, 5 | `src/wm/registry/history_index.rs` (create), `src/wm/registry/mod.rs` | Task 1 |
| 2 | **Task 3:** `session_find` Parked/Daemon/History Scanning & Caps | Tasks 2, 4, 5 | `src/wm/session_find/query.rs`, `src/wm/session_find/matcher.rs`, `src/wm/session_find/exec.rs` | Task 1 |
| 2 | **Task 4:** `semantic` Parked/Daemon/Tool Collection, Caps & Filters | Tasks 2, 3, 5 | `src/wm/semantic/mod.rs`, `src/wm/semantic/collect.rs`, `src/wm/semantic/op.rs`, `src/wm/semantic/exec.rs` | Task 1 |
| 2 | **Task 5:** `registry/live.rs` Parked/Daemon/Tool Rows & `saved.rs` Cap Audit | Tasks 2, 3, 4 | `src/wm/registry/live.rs`, `src/wm/registry/saved.rs` | Task 1 |
| 3 | **Task 6:** Structured Filter Parser & Hybrid Fuzzy/Semantic Ranking | Tasks 7, 8 | `src/wm/registry/filter.rs` (create), `src/wm/registry/rank.rs`, `src/wm/registry/mod.rs` | Tasks 2, 5 |
| 3 | **Task 7:** Find Modal UI, Badges, `[Alt+U unblock]` & Scoped-Attach Jump | Tasks 6, 8 | `src/wm/find_cmd.rs`, `src/input/keymap_tables.rs`, `src/input/find_modal.rs`, `src/ui/find_ui.rs`, `src/colon_command/parse_find.rs`, `src/colon_command/execute_find.rs` | Tasks 1, 5 |
| 3 | **Task 8:** RPC, MCP & CLI `UNI-R01` Surface Parity | Tasks 6, 7 | `src/api/rpc_find.rs`, `src/api/rpc_semantic.rs`, `src/api/rpc_dispatch.rs`, `src/api/mcp.rs`, `src/cli/find_cmd.rs`, `src/cli/sem_cmd.rs` | Tasks 2, 3, 4 |
| 4 | **Task 9:** `tests/haystack_search.rs` (80-Session Fixture, < 50ms Perf, Redaction, `UNI-R01`) & Full Verify | — | `tests/haystack_search.rs` (create) | Tasks 6, 7, 8 |

---

### Task 1: Registry Types, Caps, `Origin::LiveParked` & `FindOptions`

**Files:**
- Modify: `src/wm/registry/types.rs:12-102,237-330`
- Modify: `src/colon_command/execute_find.rs:38-122,280-325`
- Modify: `tests/phase50_1_find_seam.rs:235-256`
- Modify: `tests/phase50_1_rank.rs:88-95`

**Interfaces:**
- Consumes: `crate::wm::agent_state::AgentState`
- Produces:
  - `pub const CMD_RING_CAP: usize = 8192;`
  - `pub const FIND_RESULTS_CAP: usize = 500;`
  - `pub const SAVED_SESSIONS_CAP: usize = 512;`
  - `Origin::LiveParked` (`as_str() -> "live-parked"`, `priority() -> 1`; `Daemon -> 2`, `SavedSession -> 3`, `HistoryLog -> 4`)
  - `ResultSource::live_parked(name: impl Into<String>) -> Self` (`label() -> "parked:<name>"`)
  - `#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub struct FindOptions { pub include_parked: bool, pub include_daemons: bool, pub include_all_history: bool }` (`Default`: all `true`)
  - New `FindRow` fields (default `None` in `FindRow::empty`): `pub tool_id: Option<String>`, `pub agent_state: Option<AgentState>`, `pub blocker_kind: Option<String>`, `pub match_why: Option<String>`, `pub snippet: Option<String>`, `pub daemon_name: Option<String>`

- [ ] **Step 1: Update cap & origin priority tests to fail against old values**

In `tests/phase50_1_find_seam.rs` (lines 235–256), update and extend assertions:

```rust
    assert_eq!(source(Origin::LiveParked).label(), "parked:dev");
    assert_eq!(source(Origin::SavedSession).label(), "saved:dev");
    assert_eq!(source(Origin::HistoryLog).label(), "log:dev");
    assert!(Origin::Live.priority() < Origin::LiveParked.priority());
    assert!(Origin::LiveParked.priority() < Origin::Daemon.priority());
    assert!(Origin::Daemon.priority() < Origin::SavedSession.priority());
    assert!(Origin::SavedSession.priority() < Origin::HistoryLog.priority());
    assert_eq!(CMD_RING_CAP, 8192);
    assert_eq!(FIND_RESULTS_CAP, 500);
    assert_eq!(SAVED_SESSIONS_CAP, 512);
    let opts = bilterm::wm::registry::FindOptions::default();
    assert!(opts.include_parked && opts.include_daemons && opts.include_all_history);
```

In `tests/phase50_1_rank.rs` (line 92), update:

```rust
    assert_eq!(FIND_RESULTS_CAP, 500);
```

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -q --test phase50_1_find_seam --test phase50_1_rank`
Expected: FAIL (`Origin::LiveParked` and `FindOptions` undefined; cap assertions mismatch 2048/200/64).

- [ ] **Step 3: Implement cap bumps, `Origin::LiveParked`, `FindOptions`, `FindRow` fields, and exhaustive match arms**

In `src/wm/registry/types.rs`:

```rust
pub const CMD_RING_CAP: usize = 8192;
pub const FIND_RESULTS_CAP: usize = 500;
pub const SAVED_SESSIONS_CAP: usize = 512;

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
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::LiveParked => "live-parked",
            Self::Daemon => "daemon",
            Self::SavedSession => "saved-session",
            Self::HistoryLog => "history-log",
        }
    }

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

impl ResultSource {
    pub fn live_parked(name: impl Into<String>) -> Self {
        Self { origin: Origin::LiveParked, name: name.into(), path: None }
    }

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
```

Add the six optional metadata fields to `FindRow` (and initialize them to `None` in `FindRow::empty`):

```rust
    pub tool_id: Option<String>,
    pub agent_state: Option<AgentState>,
    pub blocker_kind: Option<String>,
    pub match_why: Option<String>,
    pub snippet: Option<String>,
    pub daemon_name: Option<String>,
```

In `src/colon_command/execute_find.rs`:
1. In `row_json`, append optional metadata fields (preserving existing keys untouched):

```rust
        ("tool_id", opt_str(&row.tool_id)),
        ("agent_state", row.agent_state.map_or(JsonValue::Null, |s| JsonValue::String(s.as_str().to_string()))),
        ("blocker_kind", opt_str(&row.blocker_kind)),
        ("why", opt_str(&row.match_why)),
        ("snippet", opt_str(&row.snippet)),
        ("daemon", opt_str(&row.daemon_name)),
```

2. In `find_status_message`, preserve exact existing format when `LiveParked` and `Daemon` counts are `0` (so `tests/phase50_1_find_ops.rs:175` stays green):

```rust
pub fn find_status_message(results: &FindResults) -> String {
    let count = |origin: Origin| results.rows.iter().filter(|r| r.source.origin == origin).count();
    let masked = if results.masked > 0 { format!(", {} masked", results.masked) } else { String::new() };
    let mut extra = String::new();
    let parked = count(Origin::LiveParked);
    let daemon = count(Origin::Daemon);
    if parked > 0 {
        extra.push_str(&format!(", {parked} parked"));
    }
    if daemon > 0 {
        extra.push_str(&format!(", {daemon} daemon"));
    }
    format!(
        "Find {} \"{}\": {} results{masked} ({} live, {} saved, {} log{extra})",
        results.kind.as_str(),
        results.query,
        results.total,
        count(Origin::Live),
        count(Origin::SavedSession),
        count(Origin::HistoryLog),
    )
}
```

3. In `activate`, add the `Origin::LiveParked` arm under `RowData::Session(s)` (Task 7 completes the `Agent`/`Pane`/`Daemon` jump handling):

```rust
            Origin::LiveParked => {
                switch_session(wm, &s.name, &tag);
            }
```

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test -q --test phase50_1_find_seam --test phase50_1_rank --test phase50_1_find_ops`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/wm/registry/types.rs src/colon_command/execute_find.rs tests/phase50_1_find_seam.rs tests/phase50_1_rank.rs
git commit -m "feat(registry): raise haystack caps and add Origin::LiveParked and FindOptions"
```

---

### Task 2: `CrossSessionHistoryIndex` & `RegistryState` Options Wiring

**Files:**
- Create: `src/wm/registry/history_index.rs`
- Modify: `src/wm/registry/mod.rs`

**Interfaces:**
- Consumes:
  - Task 1: `FindKind`, `FindOptions`, `FindRow`, `Origin`, `ResultSource`, `RowData`, `HistoryRow`, `Recency`, `CMD_CAP`, `NAME_CAP`, `SAVED_SESSIONS_CAP`
  - `crate::pane::history_store::{DEFAULT_HISTORY_LOAD_LIMIT, parse_history_record, session_history_path}`
  - `crate::pane::redact::{Exclusion, classify}`
  - `crate::secure_fs::validate_safe_name`
  - `crate::vt::sanitize_display`
- Produces:
  - `pub const HISTORY_INDEX_FILE_BYTES_CAP: u64 = 2 * 1024 * 1024;`
  - `pub const HISTORY_INDEX_TOTAL_CAP: usize = 80_000;`
  - `pub struct CrossSessionHistoryIndex`
  - `impl CrossSessionHistoryIndex`:
    - `pub fn new() -> Self`
    - `pub fn clear(&mut self)`
    - `pub fn cached_session_count(&self) -> usize`
    - `pub fn last_disk_reads(&self) -> usize`
    - `pub fn candidates(&mut self, base: &Path, skip_session: Option<&str>, masked: &mut usize) -> Vec<FindRow>`
    - `pub fn matching_sessions(&mut self, base: &Path, needle_lc: &str, masked: &mut usize) -> HashMap<String, String>`
  - `impl WindowManager`:
    - `pub fn run_find_with_options(&mut self, kind: FindKind, query: &str, limit: usize, opts: FindOptions) -> FindResults`
    - `pub fn rerank_find_with_options(&mut self, kind: FindKind, query: &str, limit: usize, opts: FindOptions) -> FindResults`
    - `pub fn registry_history_index_stats(&self) -> (usize, usize)` (`(cached_sessions, last_disk_reads)`)

- [ ] **Step 1: Write failing unit tests in `src/wm/registry/history_index.rs`**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    fn write_log(base: &Path, session: &str, lines: &[&str]) {
        let dir = base.join("sessions").join(session);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("history.log"), format!("{}\n", lines.join("\n"))).unwrap();
    }

    #[test]
    fn indexes_multiple_sessions_uses_mtime_cache_and_skips_active() {
        let tmp = TempDir::new().unwrap();
        write_log(
            tmp.path(),
            "alpha",
            &["[2026-12-19T10:00:00Z | session=alpha | run=r1 | pane=1 | cwd=/srv/alpha] cargo test --workspace"],
        );
        write_log(
            tmp.path(),
            "beta",
            &["[2026-12-19T10:01:00Z | session=beta | run=r2 | pane=2] kubectl rollout status auth-api"],
        );
        let mut idx = CrossSessionHistoryIndex::new();
        let mut masked = 0;
        let first = idx.candidates(tmp.path(), Some("alpha"), &mut masked);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].session, "beta");
        assert_eq!(first[0].source.origin, Origin::HistoryLog);
        assert_eq!(idx.last_disk_reads(), 1);
        assert_eq!(masked, 0);

        let second = idx.candidates(tmp.path(), Some("alpha"), &mut masked);
        assert_eq!(second.len(), 1);
        assert_eq!(idx.last_disk_reads(), 0, "unchanged log must hit mtime cache");
    }

    #[test]
    fn redacts_secrets_and_rejects_unsafe_session_names_and_symlinks() {
        let tmp = TempDir::new().unwrap();
        write_log(
            tmp.path(),
            "safe_1",
            &[
                "[2026-12-19T10:00:00Z | session=safe_1 | run=r1 | pane=1] export API_TOKEN=hunter2-secret-value",
                "[2026-12-19T10:00:01Z | session=safe_1 | run=r1 | pane=1] git status",
            ],
        );
        write_log(
            tmp.path(),
            "bad.dot",
            &["[2026-12-19T10:00:00Z | session=bad.dot | run=r1 | pane=1] echo skipped"],
        );
        #[cfg(unix)]
        {
            let target = tmp.path().join("outside.log");
            fs::write(&target, "[2026-12-19T10:00:00Z | session=sym | run=r1 | pane=1] echo sym\n").unwrap();
            let sym_dir = tmp.path().join("sessions").join("sym");
            fs::create_dir_all(&sym_dir).unwrap();
            std::os::unix::fs::symlink(&target, sym_dir.join("history.log")).unwrap();
        }
        let mut idx = CrossSessionHistoryIndex::new();
        let mut masked = 0;
        let rows = idx.candidates(tmp.path(), None, &mut masked);
        assert_eq!(masked, 1);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].label, "git status");
        assert!(!format!("{rows:?}").contains("hunter2"));
    }

    #[test]
    fn matching_sessions_finds_phrase_and_ignores_secrets() {
        let tmp = TempDir::new().unwrap();
        write_log(
            tmp.path(),
            "auth-api",
            &[
                "[2026-12-19T10:00:00Z | session=auth-api | run=r1 | pane=1] curl https://auth.internal/health",
                "[2026-12-19T10:00:01Z | session=auth-api | run=r1 | pane=1] mysql -psupersecret",
            ],
        );
        let mut idx = CrossSessionHistoryIndex::new();
        let mut masked = 0;
        let hits = idx.matching_sessions(tmp.path(), "health", &mut masked);
        assert_eq!(hits.get("auth-api").map(String::as_str), Some("curl https://auth.internal/health"));
        let secret_hits = idx.matching_sessions(tmp.path(), "supersecret", &mut masked);
        assert!(secret_hits.is_empty());
        assert_eq!(masked, 1);
    }
}
```

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -q --lib wm::registry::history_index`
Expected: FAIL (`history_index` module not declared).

- [ ] **Step 3: Implement `src/wm/registry/history_index.rs` and wire into `src/wm/registry/mod.rs`**

Write `src/wm/registry/history_index.rs`:

```rust
//! Incremental mtime-cached index over `<history_dir>/sessions/*/history.log` (Spec 2).
//!
//! Confines directory names via `secure_fs::validate_safe_name`, refuses symlinks via
//! `symlink_metadata`, bounds per-file reads to `HISTORY_INDEX_FILE_BYTES_CAP` and
//! `DEFAULT_HISTORY_LOAD_LIMIT` tail records, and drops/counts secret-looking lines via
//! `pane::redact::classify` before caching so secrets never enter memory, UI, or RPC.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::time::SystemTime;

use super::types::{
    CMD_CAP, FindKind, FindRow, HistoryRow, NAME_CAP, Origin, Recency, ResultSource, RowData,
    SAVED_SESSIONS_CAP, Transport,
};
use crate::pane::history_store::{
    DEFAULT_HISTORY_LOAD_LIMIT, parse_history_record, session_history_path,
};
use crate::pane::redact::{Exclusion, classify};
use crate::secure_fs::validate_safe_name;
use crate::vt::sanitize_display;

/// Per-file tail byte budget when loading a session's `history.log`.
pub const HISTORY_INDEX_FILE_BYTES_CAP: u64 = 2 * 1024 * 1024;
/// Maximum total rows emitted across all indexed sessions in one query.
pub const HISTORY_INDEX_TOTAL_CAP: usize = 80_000;
const PATH_CAP: usize = 256;

#[derive(Clone, Debug)]
struct CachedHistoryEntry {
    seq: u64,
    command: String,
    command_lc: String,
    cwd: Option<String>,
    host: Option<String>,
    transport: Transport,
    exit_code: Option<i32>,
    timestamp: String,
}

#[derive(Clone, Debug)]
struct SessionCache {
    mtime: Option<SystemTime>,
    byte_len: u64,
    path_shown: String,
    entries: Vec<CachedHistoryEntry>,
    masked: usize,
}

#[derive(Debug, Default)]
pub struct CrossSessionHistoryIndex {
    sessions: HashMap<String, SessionCache>,
    last_disk_reads: usize,
}

fn transport_from_str(raw: Option<&str>) -> Transport {
    match raw {
        Some("ssh") => Transport::Ssh,
        Some("tmux") => Transport::Tmux,
        Some("ssh-tmux") => Transport::SshTmux,
        _ => Transport::Local,
    }
}

fn read_tail_text(path: &Path, byte_len: u64) -> Option<String> {
    let mut file = fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    if byte_len > HISTORY_INDEX_FILE_BYTES_CAP {
        file.seek(SeekFrom::Start(byte_len - HISTORY_INDEX_FILE_BYTES_CAP)).ok()?;
        file.take(HISTORY_INDEX_FILE_BYTES_CAP).read_to_end(&mut bytes).ok()?;
        let lossy = String::from_utf8_lossy(&bytes);
        let body = lossy.split_once('\n').map_or("", |(_, rest)| rest);
        return Some(body.to_string());
    }
    file.take(HISTORY_INDEX_FILE_BYTES_CAP).read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

fn load_session_cache(path: &Path, mtime: Option<SystemTime>, byte_len: u64) -> Option<SessionCache> {
    let text = read_tail_text(path, byte_len)?;
    let parsed: Vec<_> = text.lines().filter_map(parse_history_record).collect();
    let start = parsed.len().saturating_sub(DEFAULT_HISTORY_LOAD_LIMIT);
    let mut entries = Vec::with_capacity(parsed.len().saturating_sub(start));
    let mut masked = 0usize;
    for (i, rec) in parsed.into_iter().enumerate().skip(start) {
        match classify(&rec.entry.command) {
            Some(Exclusion::Secret) => masked += 1,
            Some(_) => {}
            None => {
                let command = sanitize_display(&rec.entry.command, CMD_CAP);
                if command.is_empty() {
                    continue;
                }
                let command_lc = command.to_lowercase();
                let cwd = rec
                    .cwd
                    .as_deref()
                    .map(|c| sanitize_display(c, PATH_CAP))
                    .filter(|c| !c.is_empty());
                let host = rec
                    .host
                    .as_deref()
                    .map(|h| sanitize_display(h, NAME_CAP))
                    .filter(|h| !h.is_empty());
                entries.push(CachedHistoryEntry {
                    seq: i as u64,
                    command,
                    command_lc,
                    cwd,
                    host,
                    transport: transport_from_str(rec.transport.as_deref()),
                    exit_code: rec.exit_code,
                    timestamp: sanitize_display(&rec.entry.timestamp, NAME_CAP),
                });
            }
        }
    }
    Some(SessionCache {
        mtime,
        byte_len,
        path_shown: sanitize_display(&path.to_string_lossy(), PATH_CAP),
        entries,
        masked,
    })
}

impl CrossSessionHistoryIndex {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.sessions.clear();
        self.last_disk_reads = 0;
    }

    pub fn cached_session_count(&self) -> usize {
        self.sessions.len()
    }

    pub fn last_disk_reads(&self) -> usize {
        self.last_disk_reads
    }

    fn refresh(&mut self, base: &Path, skip_session: Option<&str>) {
        self.last_disk_reads = 0;
        if base.as_os_str().is_empty() {
            self.sessions.clear();
            return;
        }
        let Ok(read_dir) = fs::read_dir(base.join("sessions")) else {
            self.sessions.clear();
            return;
        };
        let mut names: Vec<String> = Vec::new();
        for entry in read_dir.flatten().take(SAVED_SESSIONS_CAP * 4) {
            let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            if skip_session.is_some_and(|s| s == name) {
                continue;
            }
            if validate_safe_name(&name).is_err() {
                continue;
            }
            let Ok(dir_meta) = fs::symlink_metadata(entry.path()) else {
                continue;
            };
            if !dir_meta.file_type().is_dir() {
                continue;
            }
            names.push(name);
        }
        names.sort();
        names.truncate(SAVED_SESSIONS_CAP);
        let live_names: HashSet<&str> = names.iter().map(String::as_str).collect();
        self.sessions.retain(|k, _| live_names.contains(k.as_str()));

        for name in &names {
            let log_path = session_history_path(base, name);
            let Ok(meta) = fs::symlink_metadata(&log_path) else {
                self.sessions.remove(name);
                continue;
            };
            if !meta.file_type().is_file() {
                self.sessions.remove(name);
                continue;
            }
            let mtime = meta.modified().ok();
            let byte_len = meta.len();
            let hit = self
                .sessions
                .get(name)
                .is_some_and(|c| c.mtime == mtime && c.byte_len == byte_len);
            if hit {
                continue;
            }
            self.last_disk_reads += 1;
            if let Some(cache) = load_session_cache(&log_path, mtime, byte_len) {
                self.sessions.insert(name.clone(), cache);
            } else {
                self.sessions.remove(name);
            }
        }
    }

    /// Returns redacted `HistoryLog` rows across all valid sessions except `skip_session`.
    pub fn candidates(
        &mut self,
        base: &Path,
        skip_session: Option<&str>,
        masked: &mut usize,
    ) -> Vec<FindRow> {
        self.refresh(base, skip_session);
        let mut keys: Vec<&String> = self.sessions.keys().collect();
        keys.sort();
        let mut rows = Vec::new();
        for name in keys {
            let cache = &self.sessions[name];
            *masked = masked.saturating_add(cache.masked);
            for entry in cache.entries.iter().rev() {
                if rows.len() >= HISTORY_INDEX_TOTAL_CAP {
                    return rows;
                }
                let mut row = FindRow::empty(FindKind::History);
                row.source = ResultSource {
                    origin: Origin::HistoryLog,
                    name: name.clone(),
                    path: Some(cache.path_shown.clone()),
                };
                row.session = name.clone();
                row.transport = entry.transport;
                row.host = entry.host.clone();
                row.order = entry.seq;
                row.id = format!("history:{name}/{}", entry.seq);
                let mut parts = vec![
                    name.clone(),
                    entry.host.clone().unwrap_or_else(|| "local".to_string()),
                ];
                parts.extend(entry.cwd.clone());
                if let Some(code) = entry.exit_code {
                    parts.push(format!("exit {code}"));
                }
                row.detail = parts.join(" ");
                row.label = entry.command.clone();
                row.snippet = Some(entry.command.clone());
                row.haystack = [
                    name.as_str(),
                    entry.command.as_str(),
                    entry.host.as_deref().unwrap_or(""),
                    entry.cwd.as_deref().unwrap_or(""),
                ]
                .join(" ");
                row.data = RowData::History(HistoryRow {
                    seq: entry.seq,
                    pane: None,
                    cwd: entry.cwd.clone(),
                    command: entry.command.clone(),
                    exit_code: entry.exit_code,
                    duration_ms: None,
                    at: Recency::Logged(entry.timestamp.clone()),
                });
                rows.push(row);
            }
        }
        rows
    }

    /// Maps each session whose redacted `history.log` contains `needle_lc` to its newest matching command.
    pub fn matching_sessions(
        &mut self,
        base: &Path,
        needle_lc: &str,
        masked: &mut usize,
    ) -> HashMap<String, String> {
        let mut out = HashMap::new();
        if needle_lc.is_empty() {
            return out;
        }
        self.refresh(base, None);
        for (name, cache) in &self.sessions {
            *masked = masked.saturating_add(cache.masked);
            if let Some(hit) = cache.entries.iter().rev().find(|e| e.command_lc.contains(needle_lc)) {
                out.insert(name.clone(), hit.command.clone());
            }
        }
        out
    }
}
```

In `src/wm/registry/mod.rs`:
- Add `pub mod history_index;`
- Add `history_index: history_index::CrossSessionHistoryIndex,` and `cached_opts: [FindOptions; 4],` to `RegistryState` (initialized via `CrossSessionHistoryIndex::new()` and `[FindOptions::default(); 4]`).
- Keep `history_index` intact across `invalidate_find_cache()` so its mtime cache persists across re-opens!
- Add `pub fn registry_history_index_stats(&self) -> (usize, usize)`.
- Add `run_find_with_options` and `rerank_find_with_options`; delegate `run_find` / `rerank_find` to them with `FindOptions::default()`.
- In `gather_find(&mut self, kind: FindKind, opts: FindOptions)`:
  - Record `self.registry.cached_opts[kind.index()] = opts;`
  - When `kind == FindKind::History && opts.include_all_history`, call `let base = crate::pane::history_store::default_history_dir(self.config.history_dir.as_deref()); let active = crate::pane::history_store::sanitize_session_name(&self.config.history_session); let mut hist_masked = 0usize; rows.extend(self.registry.history_index.candidates(&base, Some(&active), &mut hist_masked));` and add `hist_masked` into `masked`.
  - In `rerank_find_with_options`, re-gather if `self.registry.cached[kind.index()].is_none() || self.registry.cached_opts[kind.index()] != opts`.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test -q --lib wm::registry::history_index && cargo test -q --lib wm::registry::tests`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/wm/registry/history_index.rs src/wm/registry/mod.rs
git commit -m "feat(registry): add mtime-cached CrossSessionHistoryIndex and FindOptions API"
```

---

### Task 3: `session_find` Parked/Daemon/History Scanning & Caps

**Files:**
- Modify: `src/wm/session_find/query.rs`
- Modify: `src/wm/session_find/matcher.rs`
- Modify: `src/wm/session_find/exec.rs`

**Interfaces:**
- Consumes:
  - Spec 1: `wm.tool_registry().bound_tool_id(session, pane_id)`, `wm.director().snapshot_for(origin, session, pane_id)`, `wm.director().daemon_snapshots()`
  - `crate::pane::history_store::{default_history_dir, parse_history_record, session_history_path}`
  - `crate::pane::redact::classify`, `crate::secure_fs::validate_safe_name`, `crate::vt::sanitize_display`
- Produces:
  - `LIMIT_MAX = 500` (`src/wm/session_find/query.rs`)
  - `PANE_CAP = 1024` (`src/wm/session_find/matcher.rs`)
  - New `FindQuery` fields: `pub tool: Option<String>`, `pub state: Option<String>`, `pub hist: Option<String>`, `pub daemon: Option<String>`, `pub include_parked: bool` (default `true`), `pub include_daemons: bool` (default `true`), `pub include_all_history: bool` (default `true`)
  - `PaneFacts` additions: `pub origin: String`, `pub tool_id: Option<String>`, `pub state: Option<String>`, `pub blocker_kind: Option<String>`, `pub daemon: Option<String>`, `pub snippet: Option<String>`
  - `Match` additions: `pub why: Option<String>`

- [ ] **Step 1: Write failing unit tests in `src/wm/session_find/query.rs` and `src/wm/session_find/matcher.rs`**

In `src/wm/session_find/query.rs`:

```rust
    #[test]
    fn haystack_filters_and_include_flags_round_trip() {
        let t = Tokens::parse(&[
            "--tool", "grok-build",
            "--state", "blocked",
            "--hist", "auth-api",
            "--daemon", "buildbox",
            "--include-parked", "false",
            "--include-daemons", "true",
            "--include-all-history", "false",
            "--limit", "500",
        ])
        .unwrap();
        assert_eq!(t.query.tool.as_deref(), Some("grok-build"));
        assert_eq!(t.query.state.as_deref(), Some("blocked"));
        assert_eq!(t.query.hist.as_deref(), Some("auth-api"));
        assert_eq!(t.query.daemon.as_deref(), Some("buildbox"));
        assert!(!t.query.include_parked);
        assert!(t.query.include_daemons);
        assert!(!t.query.include_all_history);
        assert_eq!(t.query.limit(), 500);
        let rt = Tokens::parse(&t.query.colon_args().split_whitespace().collect::<Vec<_>>()).unwrap();
        assert_eq!(rt.query, t.query);
    }
```

In `src/wm/session_find/matcher.rs`:

```rust
    #[test]
    fn tool_state_daemon_filters_and_cap_constants() {
        assert_eq!(PANE_CAP, 1024);
        let mut f = facts();
        f.origin = "daemon:lab".into();
        f.tool_id = Some("grok-build".into());
        f.state = Some("blocked".into());
        f.daemon = Some("lab".into());
        let hit = match_attrs(
            &f,
            "auth-api",
            &q(|q| {
                q.tool = Some("grok".into());
                q.state = Some("blocked".into());
                q.daemon = Some("lab".into());
            }),
        )
        .unwrap();
        assert!(hit.contains(&"tool") && hit.contains(&"state") && hit.contains(&"daemon"));
        assert!(match_attrs(&f, "auth-api", &q(|q| q.tool = Some("pi".into()))).is_none());
    }
```

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -q --lib wm::session_find`
Expected: FAIL (`LIMIT_MAX` is 200, `PANE_CAP` is 256, new fields missing).

- [ ] **Step 3: Implement `query.rs`, `matcher.rs`, and `exec.rs` changes**

In `src/wm/session_find/query.rs`:
- Set `pub const LIMIT_MAX: usize = 500;`.
- Add `tool`, `state`, `hist`, `daemon: Option<String>`, and `include_parked`, `include_daemons`, `include_all_history: bool` (with manual `impl Default` setting the three `include_*` booleans to `true`).
- Update `is_empty` to compare against `Self { limit: self.limit, ..Self::default() }` (already compares with `Default::default()` — wait: if someone sets `include_parked = false`, `is_empty()` is `false`, matching intent).
- Add `parse_bool(flag, v)` helper accepting `"true"|"1"|"yes"` and `"false"|"0"|"no"`.
- In `FindQuery::set`: handle `"tool"`, `"state"`, `"hist"`, `"daemon"`, `"include-parked" | "include_parked"`, `"include-daemons" | "include_daemons"`, `"include-all-history" | "include_all_history"`.
- In `Tokens::parse`: handle `--no-parked`, `--no-daemons`, `--no-all-history` as zero-arg boolean flags.
- In `FindQuery::colon_args`: emit `--tool`, `--state`, `--hist`, `--daemon`, and emit `--include-parked false` / `--include-daemons false` / `--include-all-history false` when `false` (keep default `true` concise so existing round-trip tests stay clean).

In `src/wm/session_find/matcher.rs`:
- Set `pub const PANE_CAP: usize = 1024;`.
- Add `origin`, `tool_id`, `state`, `blocker_kind`, `daemon`, `snippet` to `PaneFacts` and `why: Option<String>` to `Match`.
- Add `first_text_snippet(pane: &mut CompositePane, needle_lc: &str) -> Option<String>`: if `pane.is_injection_password_locked()` return `None`; return first row matching `needle_lc` where `classify(&text).is_none()`, passed through `sanitize_display(&text, probe::FIELD_CAP)`.
- In `match_attrs`: add AND checks for `q.tool` (case-insensitive substring of `f.tool_id`), `q.state` (case-insensitive exact match of `f.state`), `q.daemon` (case-insensitive substring of `f.daemon`), and make `q.session` accept case-insensitive substring (preserving exact-match behavior).
- Add `scan_session_history_match(base: &Path, session: &str, needle_lc: &str) -> Option<String>` (validates `session` with `validate_safe_name`, reads up to 2 MiB tail, skips symlinks and `classify(cmd).is_some()`, returns newest matching command sanitized).
- In `WindowManager::session_find_run`:
  1. Scan active `self.panes` (`origin = "live"`), enriching `tool_id`, `state`, `blocker_kind` from `self.tool_registry().bound_tool_id(&session, id)` and `self.director().snapshot_for("local", &session, id)`.
  2. When `q.include_parked`, iterate `self.window_manage.background_sessions` (sorted by session name) up to remaining `PANE_CAP` budget, building `PaneFacts` with `origin = "live-parked"`, same `ToolRegistry` / `DirectorState` enrichment, `count_text` / `first_text_snippet` directly on parked `CompositePane`s without activating or switching sessions.
  3. When `q.include_daemons`, iterate `self.director().daemon_snapshots()` up to remaining `PANE_CAP` budget, building `PaneFacts` with `origin = snap.origin.clone()`, `daemon = snap.origin.strip_prefix("daemon:").map(str::to_string)`, `tool_id = snap.tool_id.clone()`, `state = Some(snap.state.as_str().to_string())`, `blocker_kind = Some(snap.blocker_kind.as_str().to_string())`, and checking `q.text` against redacted `snap.prompt_tail`.
  4. When `q.hist.is_some()` (and `q.include_all_history`), verify session has a non-secret `history.log` match and set `m.why = Some(format!("hist match in {sess}"))` and `m.facts.snippet = Some(cmd)`.

In `src/wm/session_find/exec.rs`:
- Update `match_json` to include `("origin", ...)`, `("tool_id", opt_s(&f.tool_id))`, `("state", opt_s(&f.state))`, `("blocker_kind", opt_s(&f.blocker_kind))`, `("daemon", opt_s(&f.daemon))`, `("snippet", opt_s(&f.snippet))`, `("why", opt_s(&m.why))`.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test -q --lib wm::session_find`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/wm/session_find/query.rs src/wm/session_find/matcher.rs src/wm/session_find/exec.rs
git commit -m "feat(session_find): scan parked, daemon, and history sources with PANE_CAP=1024"
```

---

### Task 4: `semantic` Parked/Daemon/Tool Collection, Caps & Filters

**Files:**
- Modify: `src/wm/semantic/mod.rs`
- Modify: `src/wm/semantic/collect.rs`
- Modify: `src/wm/semantic/op.rs`
- Modify: `src/wm/semantic/exec.rs`

**Interfaces:**
- Consumes:
  - Spec 1: `wm.tool_registry().bound_tool_id(session, pane_id)`, `wm.director().snapshot_for(origin, session, pane_id)`, `wm.director().daemon_snapshots()`
  - `crate::pane::history_store::{default_history_dir, parse_history_record, session_history_path}`
  - `crate::pane::redact::classify`, `crate::secure_fs::validate_safe_name`, `crate::vt::sanitize_display`
- Produces:
  - `pub const MAX_TARGETS: usize = 1024;` (`src/wm/semantic/mod.rs`)
  - New `Facts` fields (default empty in `Facts::default()`): `pub origin: String`, `pub tool_id: String`, `pub state: String`, `pub blocker_kind: String`, `pub daemon: String`
  - `pub struct SemFilter { pub tool: Option<String>, pub state: Option<String>, pub session: Option<String>, pub cwd: Option<String>, pub cmd: Option<String>, pub hist: Option<String>, pub daemon: Option<String> }`
  - `pub struct SemOptions { pub include_parked: bool, pub include_daemons: bool, pub include_all_history: bool, pub filter: SemFilter }` (`Default`: booleans `true`, filter empty)
  - `pub struct SemTargetMeta { pub origin: String, pub session: String, pub pane: Option<PaneId>, pub daemon: Option<String>, pub coords: Option<String> }`
  - `SemOp::ResolveExt { mode: String, phrase: String, opts: Box<SemOptions> }`
  - `WindowManager::semantic_facts_meta(&self, opts: &SemOptions) -> (Vec<Facts>, BTreeMap<u64, SemTargetMeta>)`

- [ ] **Step 1: Write failing unit tests in `src/wm/semantic/collect.rs`**

```rust
#[cfg(test)]
mod haystack_tests {
    use super::*;
    use crate::wm::semantic::op::{SemFilter, SemOptions};

    #[test]
    fn max_targets_is_1024_and_facts_carry_tool_state_origin() {
        assert_eq!(MAX_TARGETS, 1024);
        let f = facts_from(&RawFacts {
            id: 7,
            title: "auth work",
            session: "auth-api",
            origin: "live-parked",
            tool_id: Some("grok-build"),
            state: Some("blocked"),
            blocker_kind: Some("mcp_permission"),
            daemon: None,
            ..Default::default()
        });
        assert_eq!(f.origin, "live-parked");
        assert_eq!(f.tool_id, "grok-build");
        assert_eq!(f.state, "blocked");
        assert_eq!(f.blocker_kind, "mcp_permission");
        assert!(SemOptions::default().include_parked);
        assert!(SemFilter::default().is_empty());
    }
}
```

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -q --lib wm::semantic::collect::haystack_tests`
Expected: FAIL (`MAX_TARGETS` is 256; new fields/types missing).

- [ ] **Step 3: Implement `mod.rs`, `collect.rs`, `op.rs`, and `exec.rs`**

In `src/wm/semantic/mod.rs`:
- Set `pub const MAX_TARGETS: usize = 1024;`.
- Add `origin`, `tool_id`, `state`, `blocker_kind`, `daemon` (`String`, default empty) to `Facts`.

In `src/wm/semantic/op.rs`:
- Add `SemFilter` (with `is_empty(&self) -> bool`) and `SemOptions` (`Default`: `include_parked: true, include_daemons: true, include_all_history: true, filter: SemFilter::default()`).
- Add `SemOp::ResolveExt { mode: String, phrase: String, opts: Box<SemOptions> }`.
- In `SemOp::colon_form`: emit `:sem <mode> @<phrase>` plus any non-default flags.

In `src/wm/semantic/collect.rs`:
- Add `pub origin: &'a str`, `pub tool_id: Option<&'a str>`, `pub state: Option<&'a str>`, `pub blocker_kind: Option<&'a str>`, `pub daemon: Option<&'a str>` to `RawFacts`.
- In `facts_from`, populate the new `Facts` fields (all via `clean(...)`), falling back `agent` to `tool_id` when `detect_agent` returns `None`.
- Add `synthetic_target_id(namespace: u64, session: &str, pane: PaneId) -> u64` using deterministic FNV-1a over `session`: active panes keep `pane as u64`, parked use `(1u64 << 40) | ((hash & 0xFFFFF) << 20) | (pane as u64 & 0xFFFFF)`, daemons use `(2u64 << 40) | ((hash & 0xFFFFF) << 20) | (pane as u64 & 0xFFFFF)`.
- Add `SemTargetMeta` and `WindowManager::semantic_facts_meta(&self, opts: &SemOptions) -> (Vec<Facts>, BTreeMap<u64, SemTargetMeta>)`:
  - Collects active `self.window_panes()` enriched with `self.tool_registry().bound_tool_id` & `self.director().snapshot_for("local", ...)`.
  - When `opts.include_parked`, iterates `self.window_manage.background_sessions` (sorted by name) without switching sessions.
  - When `opts.include_daemons`, iterates `self.director().daemon_snapshots()` using `origin = snap.origin`, `daemon = snap.origin.strip_prefix("daemon:")`.
  - Caps total facts at `MAX_TARGETS` (1024).
  - Applies `drop_uniform_session(&mut facts)` only when all targets share one session.
  - Keep `semantic_facts(&self)` returning `self.semantic_facts_meta(&SemOptions::default()).0`.

In `src/wm/semantic/exec.rs`:
- Add `matches_sem_filter(f: &Facts, filter: &SemFilter, hist_sessions: &HashSet<String>) -> bool` (checks `tool`, `state`, `session`, `cwd`, `cmd`, `daemon`, and `hist`).
- When `opts.filter.hist` is `Some(phrase)` and `opts.include_all_history`, scan valid `sessions/*/history.log` (via `validate_safe_name`, symlink-safe, `classify`-filtered) to collect `hist_sessions`.
- In `semantic_apply`: handle `SemOp::ResolveExt { mode, phrase, opts }` by calling `self.semantic_facts_meta(&opts)`, filtering `facts` by `matches_sem_filter`, running `resolve(&facts, &phrase, &concepts)`, and enriching `sem_row` with `origin`, `tool_id`, `state`, `blocker_kind`, `daemon`, `session`, `pane` (from `SemTargetMeta`).

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test -q --lib wm::semantic`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/wm/semantic/mod.rs src/wm/semantic/collect.rs src/wm/semantic/op.rs src/wm/semantic/exec.rs
git commit -m "feat(semantic): index parked, daemon, and ToolRegistry targets with MAX_TARGETS=1024"
```

---

### Task 5: `registry/live.rs` Parked/Daemon/Tool Rows & `saved.rs` Cap Audit

**Files:**
- Modify: `src/wm/registry/live.rs`
- Modify: `src/wm/registry/saved.rs`

**Interfaces:**
- Consumes:
  - Task 1: `Origin::LiveParked`, `ResultSource::live_parked`, `FindRow` metadata fields, `SAVED_SESSIONS_CAP = 512`
  - Spec 1: `wm.tool_registry().bound_tool_id(session, pane_id)`, `wm.director().snapshot_for(origin, session, pane_id)`, `wm.director().daemon_snapshots()`
- Produces:
  - `pub fn candidates_with_options(wm: &WindowManager, kind: FindKind, include_parked: bool, include_daemons: bool) -> Vec<FindRow>`
  - `pub fn candidates(wm: &WindowManager, kind: FindKind) -> Vec<FindRow>` (delegates with `(true, true)`)
  - `saved::session_rows` scans up to `SAVED_SESSIONS_CAP = 512` saved sessions and history-only dirs with no hardcoded `64` cap remaining.

- [ ] **Step 1: Write failing unit test in `src/wm/registry/live.rs`**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::pane::CompositePane;
    use crate::wm::window_manage::BackgroundSessionState;

    #[test]
    fn candidates_include_parked_sessions_with_live_parked_origin_and_toggle_off() {
        let mut wm = WindowManager::new_headless(24, 80);
        let mut pane = CompositePane::new_headless(99, 24, 80);
        pane.set_title("auth-worker");
        let mut panes = std::collections::BTreeMap::new();
        panes.insert(99, pane);
        let bg = BackgroundSessionState {
            panes,
            split_tree: crate::wm::split_tree::SplitTree::new(99),
            z_stack: crate::wm::z_stack::ZStack::new(99),
            zoomed_pane: None,
            selected_windows: std::collections::BTreeSet::new(),
            layout_mode: crate::wm::WorkspaceLayoutMode::Tiled,
            pane_chrome: std::collections::BTreeMap::new(),
            parked_seq: 1,
            window_order: vec![99],
            quick_terminal: None,
            tray: Default::default(),
            float_layer: Default::default(),
        };
        wm.window_manage.background_sessions.insert("auth-api".to_string(), bg);

        let all = candidates_with_options(&wm, FindKind::Session, true, true);
        assert!(all.iter().any(|r| r.source.origin == Origin::LiveParked && r.session == "auth-api" && r.pane == Some(99)));

        let active_only = candidates_with_options(&wm, FindKind::Session, false, false);
        assert!(!active_only.iter().any(|r| r.source.origin == Origin::LiveParked));
    }
}
```

- [ ] **Step 2: Run test to verify failure**

Run: `cargo test -q --lib wm::registry::live::tests`
Expected: FAIL (`candidates_with_options` undefined; parked sessions ignored).

- [ ] **Step 3: Implement parked/daemon/tool enrichment in `live.rs` and verify `saved.rs` caps**

In `src/wm/registry/live.rs`:
- Add helper `enrich_from_director(wm: &WindowManager, origin: &str, session: &str, pane: PaneId, row: &mut FindRow)`:
  - Sets `row.tool_id = wm.tool_registry().bound_tool_id(session, pane).map(clean);`
  - If `let Some(snap) = wm.director().snapshot_for(origin, session, pane)`:
    - Sets `row.tool_id = row.tool_id.take().or_else(|| snap.tool_id.as_deref().map(clean));`
    - Sets `row.agent_state = Some(snap.state);`
    - Sets `row.blocker_kind = Some(clean(snap.blocker_kind.as_str()));`
    - Appends `tool_id`, `state`, `blocker_kind` to `row.haystack`.
- Enrich active `agent_row` and `pane_row` with `enrich_from_director(wm, "local", session, id, &mut row)`.
- Add `parked_session_rows(wm: &WindowManager) -> Vec<FindRow>` iterating `wm.window_manage.background_sessions` (sorted by session name):
  - Emits one `RowData::Session` row per parked session (`source = ResultSource::live_parked(&bg_name)`, `active: false`, `pane_count: bg.panes.len()`).
  - Emits one `RowData::Pane` row per parked pane (up to `PANES_PER_SESSION_CAP`), reading title, trusted cwd, redacted `running_command` (`classify(cmd).is_none()`), and calling `enrich_from_director(wm, "local", &bg_name, id, &mut row)`.
- Add `parked_agent_rows(wm: &WindowManager) -> Vec<FindRow>` emitting `RowData::Agent` rows for parked panes that have a `ToolRegistry` binding or `DirectorState` snapshot.
- Add `daemon_rows(wm: &WindowManager, kind: FindKind) -> Vec<FindRow>` iterating `wm.director().daemon_snapshots()`:
  - Sets `source = ResultSource::daemon(daemon_name)`, `daemon_name = Some(daemon_name.to_string())`, `tool_id`, `agent_state`, `blocker_kind`, `session = snap.session`, `pane = Some(snap.pane_id)`.
  - For `FindKind::Session`, emits `RowData::Pane`; for `FindKind::Agent`, emits `RowData::Agent`; for `FindKind::History` / `FindKind::Dir`, returns nothing.
  - Never copies any auth token into `FindRow`.
- Expose `candidates_with_options(wm, kind, include_parked, include_daemons)` and delegate `candidates(wm, kind)` to `candidates_with_options(wm, kind, true, true)`.

In `src/wm/registry/saved.rs`:
- Verify `saved_sessions` and `history_only_sessions` use `SAVED_SESSIONS_CAP` (`512`, updated in Task 1) with no hardcoded `64`.
- Ensure `history_rows` continues loading the active session's `history.log` plus saved-session TOML pane histories (do NOT re-read other sessions' `history.log` here — `CrossSessionHistoryIndex` in Task 2 owns those with mtime caching and zero duplication).
- In `saved_sessions`, increase `entries.flatten().take(SAVED_SESSIONS_CAP * 4)` — already scales to `2048` directory entries.

Note: In `src/wm/registry/mod.rs` (wait — owned by Task 2 in Wave 2, so wire `candidates_with_options` into `gather_find` in **Task 6** Wave 3 to keep Wave 2 strictly disjoint!).

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test -q --lib wm::registry::live::tests && cargo test -q --test phase50_1_saved`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/wm/registry/live.rs src/wm/registry/saved.rs
git commit -m "feat(registry): emit live-parked, daemon, and ToolRegistry candidates"
```

---

### Task 6: Structured Filter Parser & Hybrid Fuzzy/Semantic Ranking

**Files:**
- Create: `src/wm/registry/filter.rs`
- Modify: `src/wm/registry/rank.rs`
- Modify: `src/wm/registry/mod.rs`

**Interfaces:**
- Consumes:
  - Task 1: `FindRow`, `FindOptions`, `Origin`, `FIND_QUERY_CAP`, `FIND_RESULTS_CAP`
  - Task 2: `CrossSessionHistoryIndex::matching_sessions`
  - Task 5: `live::candidates_with_options`
  - `crate::wm::semantic::{concepts_file, distance::near, normalize::{split_tokens, stem}, phonetic::sem_key}`
- Produces:
  - `pub struct ParsedQuery { pub tool: Option<String>, pub state: Option<String>, pub session: Option<String>, pub cwd: Option<String>, pub cmd: Option<String>, pub hist: Option<String>, pub daemon: Option<String>, pub terms: String }`
  - `pub fn parse_query(raw: &str) -> ParsedQuery`
  - `pub fn matches_filters(row: &FindRow, pq: &ParsedQuery) -> Option<String>`
  - `rank::search_filtered(rows: Vec<FindRow>, query: &str, limit: usize) -> Ranked` (populates `row.match_why` and preserves `Origin` priority sort)

- [ ] **Step 1: Write failing unit tests in `src/wm/registry/filter.rs` and `src/wm/registry/rank.rs`**

In `src/wm/registry/filter.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::wm::agent_state::AgentState;
    use crate::wm::registry::types::{FindKind, FindRow, PaneRow, RowData};

    #[test]
    fn parses_structured_prefixes_with_quoted_values_and_free_terms() {
        let pq = parse_query(r#"tool:grok-build state:blocked hist:"auth api" billing"#);
        assert_eq!(pq.tool.as_deref(), Some("grok-build"));
        assert_eq!(pq.state.as_deref(), Some("blocked"));
        assert_eq!(pq.hist.as_deref(), Some("auth api"));
        assert_eq!(pq.terms, "billing");
    }

    #[test]
    fn matches_filters_checks_tool_state_cwd_cmd_session_daemon() {
        let mut r = FindRow::empty(FindKind::Session);
        r.session = "auth-api".into();
        r.tool_id = Some("opencode".into());
        r.agent_state = Some(AgentState::Blocked);
        r.daemon_name = Some("edge".into());
        r.data = RowData::Pane(PaneRow {
            pane: 1,
            title: "srv".into(),
            cwd: Some("/srv/billing".into()),
            cwd_trusted: true,
            running_command: Some("cargo test".into()),
        });
        let pq = parse_query("tool:opencode state:blocked session:auth cwd:/billing cmd:cargo daemon:edge");
        let why = matches_filters(&r, &pq).expect("should match all filters");
        assert!(why.contains("tool=opencode") && why.contains("cwd=.../billing") || why.contains("cwd="));
        assert!(matches_filters(&r, &parse_query("state:idle")).is_none());
    }
}
```

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -q --lib wm::registry::filter && cargo test -q --lib wm::registry::rank`
Expected: FAIL (`filter` module missing).

- [ ] **Step 3: Implement `filter.rs`, upgrade `rank.rs`, and wire `mod.rs`**

Write `src/wm/registry/filter.rs`:

```rust
//! Structured `key:value` query parser and pre-filter matcher for Haystack Search (Spec 2 §2.2).

use super::types::{FindRow, RowData};

/// Parsed structured prefix filters plus remaining free-form fuzzy/semantic terms.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParsedQuery {
    pub tool: Option<String>,
    pub state: Option<String>,
    pub session: Option<String>,
    pub cwd: Option<String>,
    pub cmd: Option<String>,
    pub hist: Option<String>,
    pub daemon: Option<String>,
    pub terms: String,
}

impl ParsedQuery {
    pub fn has_filters(&self) -> bool {
        self.tool.is_some()
            || self.state.is_some()
            || self.session.is_some()
            || self.cwd.is_some()
            || self.cmd.is_some()
            || self.hist.is_some()
            || self.daemon.is_some()
    }
}

/// Tokenizes `raw` respecting double-quoted values (`hist:"auth api"`).
fn split_words(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quote = false;
    for c in raw.chars() {
        match c {
            '"' => in_quote = !in_quote,
            c if c.is_whitespace() && !in_quote => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Splits `key:value` prefixes (`tool:`, `state:`, `session:`, `cwd:`, `cmd:`, `hist:`, `daemon:`)
/// from free-form search terms.
pub fn parse_query(raw: &str) -> ParsedQuery {
    let mut pq = ParsedQuery::default();
    let mut free = Vec::new();
    for tok in split_words(raw) {
        if let Some((k, v)) = tok.split_once(':') {
            let val = v.trim();
            if !val.is_empty() {
                match k.to_ascii_lowercase().as_str() {
                    "tool" => { pq.tool = Some(val.to_string()); continue; }
                    "state" => { pq.state = Some(val.to_string()); continue; }
                    "session" => { pq.session = Some(val.to_string()); continue; }
                    "cwd" => { pq.cwd = Some(val.to_string()); continue; }
                    "cmd" => { pq.cmd = Some(val.to_string()); continue; }
                    "hist" => { pq.hist = Some(val.to_string()); continue; }
                    "daemon" => { pq.daemon = Some(val.to_string()); continue; }
                    _ => {}
                }
            }
        }
        free.push(tok);
    }
    pq.terms = free.join(" ");
    pq
}

fn row_cwd(row: &FindRow) -> Option<&str> {
    match &row.data {
        RowData::Pane(p) => p.cwd.as_deref(),
        RowData::History(h) => h.cwd.as_deref(),
        RowData::Dir(d) => Some(d.path.as_str()),
        _ => None,
    }
}

fn row_cmd(row: &FindRow) -> Option<&str> {
    match &row.data {
        RowData::Pane(p) => p.running_command.as_deref(),
        RowData::History(h) => Some(h.command.as_str()),
        _ => row.snippet.as_deref(),
    }
}

/// Checks every structured filter in `pq` against `row`; returns human-readable `why` text on match.
pub fn matches_filters(row: &FindRow, pq: &ParsedQuery) -> Option<String> {
    let mut why = Vec::new();
    if let Some(want) = &pq.tool {
        let got = row.tool_id.as_deref()?;
        if !got.to_lowercase().contains(&want.to_lowercase()) {
            return None;
        }
        why.push(format!("tool={got}"));
    }
    if let Some(want) = &pq.state {
        let got = row.agent_state.map(|s| s.as_str())?;
        if !got.eq_ignore_ascii_case(want) {
            return None;
        }
        why.push(format!("state={got}"));
    }
    if let Some(want) = &pq.session {
        let pat = want.trim_matches('*').to_lowercase();
        if !row.session.to_lowercase().contains(&pat) {
            return None;
        }
        why.push(format!("session={}", row.session));
    }
    if let Some(want) = &pq.cwd {
        let got = row_cwd(row)?;
        if !got.to_lowercase().contains(&want.to_lowercase()) {
            return None;
        }
        why.push(format!("cwd={got}"));
    }
    if let Some(want) = &pq.cmd {
        let got = row_cmd(row)?;
        if !got.to_lowercase().contains(&want.to_lowercase()) {
            return None;
        }
        why.push(format!("cmd={want}"));
    }
    if let Some(want) = &pq.daemon {
        let got = row.daemon_name.as_deref()?;
        if !got.to_lowercase().contains(&want.to_lowercase()) {
            return None;
        }
        why.push(format!("daemon={got}"));
    }
    if let Some(want) = &pq.hist {
        if let Some(existing) = row.match_why.as_deref().filter(|w| w.starts_with("hist match in ")) {
            why.push(existing.to_string());
        } else {
            let cmd = row_cmd(row)?;
            if !cmd.to_lowercase().contains(&want.to_lowercase()) {
                return None;
            }
            why.push(format!("hist match in {}", row.session));
        }
    }
    Some(why.join(" "))
}
```

In `src/wm/registry/rank.rs`:
- Add `semantic_bonus(haystack: &str, terms_lc: &str) -> Option<(u32, String)>` reusing `crate::wm::semantic::{concepts_file, distance::near, normalize::{split_tokens, stem}, phonetic::sem_key}`:
  - Scores matching terms via stem/synonym (`400`), phonetic (`300`), or edit distance (`200`), returning `Some((bonus, why))`.
- Add `search_filtered(rows: Vec<FindRow>, query: &str, limit: usize) -> Ranked`:
  - Parses `let pq = super::filter::parse_query(&q);`.
  - Applies `super::filter::matches_filters(&row, &pq)?` first.
  - When `pq.terms.is_empty()`, keeps `row.score = 0` and stores non-empty filter `why` into `row.match_why`.
  - When `!pq.terms.is_empty()`, computes `score_row(&pattern, &mut matcher, &row.haystack, &terms_lc)` OR falls back to `semantic_bonus(&row.haystack, &terms_lc)`, sets `row.match_why` combining filter `why` and semantic `why`, preserves existing sort key `(a.source.origin.priority(), Reverse(a.score), Reverse(a.order), &a.id)`.
- Delegate `search(rows, query, limit)` to `search_filtered(rows, query, limit)`.

In `src/wm/registry/mod.rs`:
- Add `pub mod filter;`.
- Update `gather_find` to call `live::candidates_with_options(self, kind, opts.include_parked, opts.include_daemons)`.
- In `rank_cached`, when `pq.hist.is_some()` and `opts.include_all_history` and `matches!(kind, FindKind::Session | FindKind::Agent)`: call `self.registry.history_index.matching_sessions(&base, &needle_lc, &mut hist_masked)`, stamp matching rows' `match_why = Some(format!("hist match in {}", row.session))` and `snippet = Some(cmd)` so `hist:<phrase>` filters sessions across all `history.log` files!

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test -q --lib wm::registry && cargo test -q --test phase50_1_rank`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/wm/registry/filter.rs src/wm/registry/rank.rs src/wm/registry/mod.rs
git commit -m "feat(registry): add structured key:value filters and semantic ranking bonus"
```

---

### Task 7: Find Modal UI, Badges, `[Alt+U unblock]` & Scoped-Attach Jump

**Files:**
- Modify: `src/wm/find_cmd.rs`
- Modify: `src/input/keymap_tables.rs:600-639`
- Modify: `src/input/find_modal.rs:76-120`
- Modify: `src/ui/find_ui.rs:312-520`
- Modify: `src/colon_command/parse_find.rs:40-70`
- Modify: `src/colon_command/execute_find.rs:128-358`

**Interfaces:**
- Consumes:
  - Task 1: `Origin::LiveParked`, `FindRow::{tool_id, agent_state, blocker_kind, match_why, snippet, daemon_name}`
  - Spec 1: `wm.director_open_focused(origin, session, pane_id)`
  - Spec 5: scoped attach command string `bilterm attach <daemon> --session <S> --pane <P>`
- Produces:
  - `FindOp::JumpDirector`
  - `Alt+U` in `FIND_MODAL_BINDINGS` and `:finder unblock` in `parse_find.rs`
  - `pub fn unblock_chip_rect(source_line: Rect) -> Rect` in `src/ui/find_ui.rs`
  - Origin badges (`[ACTIVE]`, `[PARKED]`, `[DAEMON:<name>]`, `[SAVED]`, `[HIST]`), `tool_id` + `state`, `session / coords`, `cwd`, redacted snippet/`match_why` in `find_ui.rs`

- [ ] **Step 1: Write failing unit tests in `src/wm/find_cmd.rs` and `src/ui/find_ui.rs`**

In `src/wm/find_cmd.rs`:

```rust
    #[test]
    fn jump_director_variant_exists() {
        assert_eq!(FindOp::JumpDirector, FindOp::JumpDirector);
    }
```

In `src/ui/find_ui.rs`:

```rust
    #[test]
    fn origin_badges_and_unblock_chip_stay_inside_source_line() {
        assert_eq!(origin_badge(Origin::Live, None), "[ACTIVE]");
        assert_eq!(origin_badge(Origin::LiveParked, None), "[PARKED]");
        assert_eq!(origin_badge(Origin::Daemon, Some("lab")), "[DAEMON:lab]");
        assert_eq!(origin_badge(Origin::SavedSession, None), "[SAVED]");
        assert_eq!(origin_badge(Origin::HistoryLog, None), "[HIST]");
        let line = Rect::new(1, 15, 98, 1);
        let chip = unblock_chip_rect(line);
        assert_eq!(chip.intersection(line), chip);
        assert_eq!(chip.x + chip.width, line.x + line.width);
    }
```

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -q --lib wm::find_cmd::tests && cargo test -q --lib ui::find_ui::tests`
Expected: FAIL (`JumpDirector`, `origin_badge`, `unblock_chip_rect` undefined).

- [ ] **Step 3: Implement Find UI badges, `[Alt+U unblock]`, parked jump, and daemon scoped-attach link**

In `src/wm/find_cmd.rs`:
- Add `JumpDirector` variant to `FindOp`.

In `src/input/keymap_tables.rs`:
- Add `(KeyModifiers::ALT, KeyCode::Char('u'), Action::Find(FindOp::JumpDirector))` to `FIND_MODAL_BINDINGS` (keeps printable `'u'` available for query typing).

In `src/colon_command/parse_find.rs`:
- Add `(Some("unblock"), 1) => find(FindOp::JumpDirector)` in `parse_finder` and update `FINDER_USAGE` to list `unblock`.

In `src/ui/find_ui.rs`:
- Keep `FindLayout`, `TAB_LABELS`, and `FOOTER_LABELS` dimensions unchanged so existing layout/hit-test suites stay green.
- Add `pub const UNBLOCK_LABEL: &str = "[u unblock]";`.
- Add `pub fn origin_badge(origin: Origin, daemon_name: Option<&str>) -> String`:
  - `Live => "[ACTIVE]"`, `LiveParked => "[PARKED]"`, `Daemon => format!("[DAEMON:{}]", clean(daemon_name.unwrap_or("?")))`, `SavedSession => "[SAVED]"`, `HistoryLog => "[HIST]"`.
- Add `pub fn unblock_chip_rect(source_line: Rect) -> Rect` returning a right-aligned rect of width `UNBLOCK_LABEL.len()` when `source_line.height == 1 && source_line.width > 24`, else empty `Rect`.
- In `draw_row`: render `origin_badge(row.source.origin, row.daemon_name.as_deref())` right-aligned; include `tool_id`, `agent_state`, `session`, `cwd`, and `match_why.or(snippet)` in `row_detail(row)`.
- In `render_footer`: when the selected row has `agent_state == Some(AgentState::Blocked)`, draw `UNBLOCK_LABEL` at `unblock_chip_rect(layout.source_line)` and reserve its width when truncating the source text.

In `src/input/find_modal.rs`:
- On `MouseEventKind::Down(MouseButton::Left)`, if the selected row has `agent_state == Some(AgentState::Blocked)` and `rect_contains(crate::ui::find_ui::unblock_chip_rect(layout.source_line), col, row)`, return `Some(vec![find(FindOp::JumpDirector)])`.

In `src/colon_command/execute_find.rs`:
- Handle `FindOp::JumpDirector`: take `selected_row(wm)`, compute `(origin, session, pane)`, call `close(wm)`, and call `wm.director_open_focused(origin, &row.session, pane)`.
- In `activate`:
  - `RowData::Agent(_) | RowData::Pane(_)` with `Origin::LiveParked`: call `switch_session(wm, &row.session, &tag)` then `focus_and_raise(id)` if `row.pane` exists.
  - `RowData::Agent(_) | RowData::Pane(_)` or `RowData::Session(_)` with `Origin::Daemon`: build `attach_cmd = format!("bilterm attach {} --session {} --pane {}", safe(daemon), safe(&row.session), row.pane.unwrap_or(0))`, store `{"attach_cmd": attach_cmd}` via `wm.set_command_data(...)`, close modal, and report `status(wm, format!("Daemon attach: {attach_cmd}"))`.
  - Blocked hit status note: when activating a blocked local hit, include `"[Alt+U opens Director Console]"` in the status message.
- Add `FindOp::JumpDirector => false` in `edit_modal`.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test -q --lib wm::find_cmd && cargo test -q --lib ui::find_ui && cargo test -q --test phase50_1_find_ui --test phase50_1_find_input --test phase50_1_find_ops`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/wm/find_cmd.rs src/input/keymap_tables.rs src/input/find_modal.rs src/ui/find_ui.rs src/colon_command/parse_find.rs src/colon_command/execute_find.rs
git commit -m "feat(find_ui): render haystack origin/tool/state badges and JumpDirector action"
```

---

### Task 8: RPC, MCP & CLI `UNI-R01` Surface Parity

**Files:**
- Modify: `src/api/rpc_find.rs`
- Modify: `src/api/rpc_semantic.rs`
- Modify: `src/api/rpc_dispatch.rs:624-638`
- Modify: `src/api/mcp.rs:278-286,598-622`
- Modify: `src/cli/find_cmd.rs`
- Modify: `src/cli/sem_cmd.rs`

**Interfaces:**
- Consumes:
  - Task 1: `FindOptions`
  - Task 2: `WindowManager::run_find_with_options`
  - Task 3: `FindQuery` (`tool`, `state`, `hist`, `daemon`, `include_parked`, `include_daemons`, `include_all_history`)
  - Task 4: `SemOp::ResolveExt`, `SemOptions`, `SemFilter`
- Produces:
  - `pub fn find_options_from_params(params: &JsonValue) -> Result<FindOptions, String>` (`src/api/rpc_find.rs`)
  - `pub fn fold_registry_query(params: &JsonValue) -> Result<String, String>` (`src/api/rpc_find.rs`)
  - RPC/MCP/CLI support for `include_parked`, `include_daemons`, `include_all_history` (all default `true`) and `tool`, `state`, `session`, `cwd`, `cmd`, `hist`, `daemon` across `find.agents|sessions|history|dirs`, `find.locate|focus|send|beep|flash|select`, `sem.resolve`, `bilterm_find`, `bilterm_session_find`, `bilterm_sem_resolve`, `bilterm find`, `bilterm sem`.

- [ ] **Step 1: Write failing unit tests in `src/api/rpc_find.rs` and `src/api/rpc_semantic.rs`**

In `src/api/rpc_find.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_haystack_options_and_folds_structured_filters() {
        let p = JsonValue::parse(
            r#"{"query":"billing","tool":"grok-build","state":"blocked","hist":"auth api","include_parked":false}"#,
        )
        .unwrap();
        let opts = find_options_from_params(&p).unwrap();
        assert!(!opts.include_parked && opts.include_daemons && opts.include_all_history);
        let q = fold_registry_query(&p).unwrap();
        assert!(q.contains("tool:grok-build") && q.contains("state:blocked") && q.contains(r#"hist:"auth api""#) && q.ends_with("billing"));

        let sf = query_from_params(&p).unwrap();
        assert_eq!(sf.tool.as_deref(), Some("grok-build"));
        assert_eq!(sf.state.as_deref(), Some("blocked"));
        assert!(!sf.include_parked);
    }
}
```

In `src/api/rpc_semantic.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn op_from_params_builds_resolve_ext_when_haystack_fields_present() {
        let p = JsonValue::parse(r#"{"phrase":"@auth","mode":"resolve","tool":"agy","include_daemons":false}"#).unwrap();
        let op = op_from_params(&p).unwrap();
        match op {
            SemOp::ResolveExt { mode, phrase, opts } => {
                assert_eq!((mode.as_str(), phrase.as_str()), ("resolve", "auth"));
                assert_eq!(opts.filter.tool.as_deref(), Some("agy"));
                assert!(opts.include_parked && !opts.include_daemons && opts.include_all_history);
            }
            other => panic!("expected ResolveExt, got {other:?}"),
        }
    }
}
```

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -q --lib api::rpc_find::tests && cargo test -q --lib api::rpc_semantic::tests`
Expected: FAIL (`find_options_from_params`, `fold_registry_query`, `ResolveExt` handling missing).

- [ ] **Step 3: Implement `rpc_find.rs`, `rpc_semantic.rs`, `rpc_dispatch.rs`, `mcp.rs`, `cli/find_cmd.rs`, `cli/sem_cmd.rs`**

In `src/api/rpc_find.rs`:
- Extend `FILTERS` to add `"tool"`, `"state"`, `"hist"`, `"daemon"`, `"include_parked"`, `"include_daemons"`, `"include_all_history"`.
- In `query_from_params`, also accept `Some(JsonValue::Bool(b)) => b.to_string()`.
- Add `find_options_from_params(params: &JsonValue) -> Result<FindOptions, String>` (default `true` for absent/`null` fields, rejects non-boolean values).
- Add `fold_registry_query(params: &JsonValue) -> Result<String, String>` prepending `key:val` (quoting values containing spaces) for any present `tool`, `state`, `session`, `cwd`, `cmd`, `hist`, `daemon` before `query`.

In `src/api/rpc_dispatch.rs` (lines 626–637 — keep net delta ≤ 5 lines):

```rust
    fn find_rpc(&mut self, kind: FindKind, params: &JsonValue) -> std::result::Result<JsonValue, String> {
        let query = super::rpc_find::fold_registry_query(params)?;
        let opts = super::rpc_find::find_options_from_params(params)?;
        let limit = match params.get("limit") {
            None | Some(JsonValue::Null) => FIND_DEFAULT_LIMIT,
            Some(v) => v.as_usize().ok_or_else(|| "invalid 'limit' parameter".to_string())?,
        };
        let results = self.wm.run_find_with_options(kind, &cap_query(&query), limit, opts);
        Ok(find_results_json(&results))
    }
```

In `src/api/rpc_semantic.rs`:
- In `op_from_params`, read optional `include_parked`, `include_daemons`, `include_all_history` (default `true`) and optional `tool`, `state`, `session`, `cwd`, `cmd`, `hist`, `daemon`. When any is provided, return `SemOp::ResolveExt { mode, phrase, opts }`; otherwise return `SemOp::new(mode, phrase)`.
- Update `bilterm_sem_resolve` MCP schema in `sem_mcp_tools()` with the 10 new optional parameters.

In `src/api/mcp.rs`:
- Update `bilterm_find` schema: `"Maximum rows (default 50, max 500)"` and add optional `include_parked`, `include_daemons`, `include_all_history` (`boolean`), plus `tool`, `state`, `session`, `cwd`, `cmd`, `hist`, `daemon` (`string`).
- Update `bilterm_session_find` schema: `"Maximum rows (default 50, max 500)"` and add optional `tool`, `state`, `hist`, `daemon` (`string`), `include_parked`, `include_daemons`, `include_all_history` (`boolean`).

In `src/cli/find_cmd.rs`:
- Extend `FILTERS` with `"tool"`, `"state"`, `"hist"`, `"daemon"`, `"include-parked"`, `"include-daemons"`, `"include-all-history"`.
- Forward `--no-parked` -> `("include_parked", Bool(false))`, `--no-daemons` -> `("include_daemons", Bool(false))`, `--no-all-history` -> `("include_all_history", Bool(false))`.

In `src/cli/sem_cmd.rs`:
- Forward optional `--tool`, `--state`, `--session`, `--cwd`, `--cmd`, `--hist`, `--daemon`, `--include-parked`, `--include-daemons`, `--include-all-history`, `--no-parked`, `--no-daemons`, `--no-all-history` into `sem.resolve` params.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test -q --lib api::rpc_find --lib api::rpc_semantic && cargo test -q --test phase50_1_e2e`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/api/rpc_find.rs src/api/rpc_semantic.rs src/api/rpc_dispatch.rs src/api/mcp.rs src/cli/find_cmd.rs src/cli/sem_cmd.rs
git commit -m "feat(api): add haystack filter and include_* parity across RPC, MCP, and CLI"
```

---

### Task 9: End-to-End 80-Session Suite (`tests/haystack_search.rs`) & Verification

**Files:**
- Create: `tests/haystack_search.rs`

**Interfaces:**
- Consumes: All public APIs delivered in Tasks 1–8 (`WindowManager::run_find_with_options`, `session_find_run`, `semantic_facts_meta`, `registry_history_index_stats`, `FindOp::JumpDirector`, `AutomationControlPlane`, `origin_badge`).
- Produces: Integration verification covering 80-session scale, `< 50ms` cached latency, structured filters, secret redaction, `validate_safe_name` traversal safety, origin ordering, and `UNI-R01` surface parity.

- [ ] **Step 1: Write `tests/haystack_search.rs`**

```rust
//! Integration tests for Spec 2 (Cross-Session Fuzzy & Semantic "Haystack" Search).

use std::fs;
use std::path::Path;
use std::time::Instant;

use bilterm::action::Action;
use bilterm::api::json::JsonValue;
use bilterm::pane::CompositePane;
use bilterm::wm::WindowManager;
use bilterm::wm::find_cmd::{FindKind, FindOp};
use bilterm::wm::registry::{FIND_RESULTS_CAP, FindOptions, Origin, SAVED_SESSIONS_CAP};
use bilterm::wm::session_find::FindQuery;
use bilterm::wm::window_manage::BackgroundSessionState;
use tempfile::TempDir;

fn seed_history(base: &Path, session: &str, lines: &[String]) {
    let dir = base.join("sessions").join(session);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("history.log"), format!("{}\n", lines.join("\n"))).unwrap();
}

fn build_80_session_wm(hist_dir: &Path) -> WindowManager {
    let mut wm = WindowManager::new_headless(24, 80);
    wm.config_mut().history_dir = Some(hist_dir.to_string_lossy().into_owned());
    wm.config_mut().history_session = "sess-00".to_string();
    seed_history(
        hist_dir,
        "sess-00",
        &["[2026-12-19T09:00:00Z | session=sess-00 | run=r0 | pane=1] echo active-root".to_string()],
    );
    for i in 1..80usize {
        let name = format!("sess-{i:02}");
        let mut panes = std::collections::BTreeMap::new();
        let first_id = i * 10;
        let mut order = Vec::with_capacity(4);
        for p in 0..4usize {
            let pane_id = i * 10 + p;
            let mut pane = CompositePane::new_headless(pane_id, 24, 80);
            pane.set_title(if i == 57 && p == 2 {
                "auth-api needle"
            } else {
                "worker"
            });
            panes.insert(pane_id, pane);
            order.push(pane_id);
        }
        let bg = BackgroundSessionState {
            panes,
            split_tree: bilterm::wm::split_tree::SplitTree::new(first_id),
            z_stack: bilterm::wm::z_stack::ZStack::new(first_id),
            zoomed_pane: None,
            selected_windows: std::collections::BTreeSet::new(),
            layout_mode: bilterm::wm::WorkspaceLayoutMode::Tiled,
            pane_chrome: std::collections::BTreeMap::new(),
            parked_seq: i as u64,
            window_order: order,
            quick_terminal: None,
            tray: Default::default(),
            float_layer: Default::default(),
        };
        wm.window_manage_mut().background_sessions.insert(name.clone(), bg);
        let mut lines = Vec::with_capacity(50);
        for j in 0..50usize {
            let cmd = if i == 42 && j == 49 {
                "deploy billing-service --canary".to_string()
            } else if i == 19 && j == 10 {
                "export API_TOKEN=topsecret-do-not-leak".to_string()
            } else {
                format!("cargo check -p pkg-{i}-{j}")
            };
            lines.push(format!("[2026-12-19T09:{:02}:{:02}Z | session={name} | run=r{i} | pane=1] {cmd}", j / 60, j % 60));
        }
        seed_history(hist_dir, &name, &lines);
    }
    wm
}

#[test]
fn finds_needle_across_80_sessions_under_50ms_and_redacts_secrets() {
    let tmp = TempDir::new().unwrap();
    let mut wm = build_80_session_wm(tmp.path());
    assert_eq!(SAVED_SESSIONS_CAP, 512);
    assert_eq!(FIND_RESULTS_CAP, 500);

    // Cold scan populates mtime cache.
    let res_cold = wm.run_find_with_options(FindKind::Session, "auth-api needle", 500, FindOptions::default());
    assert!(
        res_cold.rows.iter().any(|r| r.session == "sess-57" && r.source.origin == Origin::LiveParked),
        "must locate pane inside parked sess-57"
    );

    let hist_cold = wm.run_find_with_options(FindKind::History, "billing-service", 500, FindOptions::default());
    assert!(
        hist_cold.rows.iter().any(|r| r.session == "sess-42" && r.label.contains("billing-service")),
        "must locate history line in non-active sess-42"
    );
    assert!(hist_cold.masked >= 1, "secret line in sess-19 must increment masked counter");
    assert!(!format!("{hist_cold:?}").contains("topsecret-do-not-leak"));

    // Warm mtime-cache hit across 80 logs + 320 parked panes must stay under 50ms.
    let started = Instant::now();
    let warm = wm.run_find_with_options(FindKind::History, "billing-service", 500, FindOptions::default());
    let elapsed = started.elapsed();
    let (cached_sessions, disk_reads) = wm.registry_history_index_stats();
    assert_eq!(cached_sessions, 79);
    assert_eq!(disk_reads, 0, "warm search must not re-read unchanged logs");
    assert!(!warm.rows.is_empty());
    assert!(elapsed.as_millis() < 50, "warm 80-session search took {}ms (>= 50ms)", elapsed.as_millis());
}

#[test]
fn session_find_scans_all_320_panes_without_dropping() {
    let tmp = TempDir::new().unwrap();
    let mut wm = build_80_session_wm(tmp.path());
    let mut q = FindQuery::default();
    q.title = Some("auth-api needle".into());
    q.include_parked = true;
    let out = wm.session_find_run(&q);
    assert_eq!(out.total, 1);
    assert_eq!(out.matches[0].session, "sess-57");
    assert_eq!(out.matches[0].facts.origin, "live-parked");

    q.include_parked = false;
    assert_eq!(wm.session_find_run(&q).total, 0);
}

#[test]
fn structured_filters_and_secret_non_oracle_hold() {
    let tmp = TempDir::new().unwrap();
    let mut wm = build_80_session_wm(tmp.path());
    let hit = wm.run_find_with_options(
        FindKind::Session,
        "session:sess-57 needle",
        50,
        FindOptions::default(),
    );
    assert_eq!(hit.rows.len(), 1);
    assert_eq!(hit.rows[0].session, "sess-57");

    let secret = wm.run_find_with_options(
        FindKind::History,
        "topsecret-do-not-leak",
        50,
        FindOptions::default(),
    );
    assert!(secret.rows.is_empty(), "secret text must never match as an oracle");
}

#[test]
fn uni_r01_surfaces_expose_haystack_controls() {
    let mut wm = WindowManager::new_headless(24, 80);
    wm.apply(Action::Find(FindOp::Open { kind: FindKind::Session, query: String::new() })).unwrap();
    wm.apply(Action::Find(FindOp::JumpDirector)).unwrap();
    let p = JsonValue::parse(r#"{"query":"x","tool":"grok-build","include_parked":false}"#).unwrap();
    assert!(!bilterm::api::rpc_find::find_options_from_params(&p).unwrap().include_parked);
    assert!(bilterm::api::rpc_find::query_from_params(&p).unwrap().tool.as_deref() == Some("grok-build"));
}
```

- [ ] **Step 2: Run `haystack_search` and check timing**

Run: `cargo test -q --test haystack_search`
Expected: PASS (`warm 80-session search` `< 50ms`).

- [ ] **Step 3: Run full repository verification gate**

Run: `./scripts/verify.sh`
Expected: `PASS <passed>/<total> <secs>s` (exit code 0). If any stage fails, inspect only `target/verify/<stage>/fail.txt`.

- [ ] **Step 4: Commit**

```bash
git add tests/haystack_search.rs
git commit -m "test(haystack): add 80-session scale, latency, redaction, and UNI-R01 suite"
```
