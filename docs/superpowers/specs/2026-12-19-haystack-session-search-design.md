# Cross-Session Fuzzy & Semantic "Haystack" Search Design Specification

**Date:** 2026-12-19  
**Status:** Draft for review  
**Spec:** 2 of 5 (`Director & Haystack Suite`)  
**Scope:** Extend `bilterm_find`, `bilterm_session_find`, and `bilterm_sem_resolve` to search across all 30–80+ active, parked, daemon, saved, and `history.log` sessions plus `ToolRegistry` metadata without dropping matches.

---

## 1. Purpose & Boundaries

At 30–80 concurrent sessions, finding a misplaced session or command ("needle in a haystack") currently fails for three codebase reasons:
1. `src/wm/registry/live.rs`, `src/wm/session_find/matcher.rs`, and `src/wm/semantic/collect.rs` only inspect active `wm.panes` — parked `window_manage.background_sessions` are invisible.
2. Hard caps drop data below 80 sessions: `SAVED_SESSIONS_CAP = 64` (`src/wm/registry/types.rs`), `PANE_CAP = 256` (`src/wm/session_find/matcher.rs`), `MAX_TARGETS = 256` (`src/wm/semantic/mod.rs`), and `FIND_RESULTS_CAP = 200`.
3. `src/wm/registry/saved.rs` only reads the *active* session's `history.log`, ignoring the other 29–79 sessions' `history.log` files (`src/pane/history_store.rs`), and candidates lack `ToolRegistry` metadata (`tool_id`, `state`, `blocker_kind`).

### Ownership Boundary
- **Spec 2 owns:**
  1. Scanning parked `window_manage.background_sessions` and federated daemon snapshots (via Spec 1's `DirectorState` / `ToolRegistry`) inside `registry/live.rs`, `session_find/matcher.rs`, and `semantic/collect.rs`.
  2. Raising/parameterizing scale caps (`SAVED_SESSIONS_CAP -> 512`, `PANE_CAP -> 1024`, `MAX_TARGETS -> 1024`, `FIND_RESULTS_CAP -> 500`, `CMD_RING_CAP -> 8192`).
  3. `CrossSessionHistoryIndex` (`src/wm/registry/history_index.rs`): mtime-cached incremental indexing across `<history_dir>/sessions/*/history.log` (`DEFAULT_HISTORY_LOAD_LIMIT` tail per session, bounded memory/CPU).
  4. Structured pre-filters (`tool:`, `state:`, `session:`, `cwd:`, `cmd:`, `hist:`, `daemon:`) in `find`, `session_find`, and `semantic` (`Alias > Exact > StemSynonym > Phonetic > Edit > Subsequence`), plus jump / scoped-attach action links (`Enter` jumps locally or launches Spec 5 scoped attach).

---

## 2. Unified Candidate Model & Cross-Session Indexing

### 2.1 Candidate Sources
Every search query queries four layers with deterministic origin priority (`LiveActive > LiveParked > FederatedDaemon > SavedSession > HistoryLog`):
1. **Active panes (`wm.panes`)**: title, `cwd`, active command, `ToolRegistry` `tool_id` & `AgentState`, scrollback tail.
2. **Parked panes (`window_manage.background_sessions`)**: same fields directly from parked `CompositePane`s and Spec 1 `BlockerSnapshot` cache without activating or switching sessions.
3. **Federated daemons (`Spec 1` cache)**: cached session/pane/tool summaries from live `daemons/*.sock` peers.
4. **Cross-Session History (`CrossSessionHistoryIndex`)**: scans `<history_dir>/sessions/<session>/history.log` across all sessions (up to `512` sessions), caching `(mtime, byte_len, tail_entries)` per session file so repeat searches skip unchanged logs and stay < 50ms across 80 sessions.

### 2.2 Structured Filters & Fuzzy/Semantic Scoring
Queries support optional `key:value` prefix tokens mixed with free-form fuzzy/semantic terms:
- `tool:<id>` (e.g. `tool:grok-build`, `tool:agy`, `tool:pi`)
- `state:<state>` (`blocked`, `working`, `idle`, `errored`)
- `session:<glob_or_fuzzy>`
- `cwd:<substr>`, `cmd:<substr>`, `hist:<phrase>`, `daemon:<name>`
- Remaining free-form tokens run through `nucleo-matcher` (`registry/rank.rs`) **and** `semantic` stem/synonym/phonetic expansion (`semantic/rank.rs`), returning matched field highlights (`why: "hist match in auth-api"`, `"tool=opencode cwd=.../billing"`).

---

## 3. UI & `UNI-R01` Integration

- **Interactive Find Modal (`src/input/find_modal.rs` + `src/ui/`):**
  - Displays origin badge (`[ACTIVE]`, `[PARKED]`, `[DAEMON:x]`, `[HIST]`), `tool_id` + `state` badge, `session / coords`, `cwd`, and matched command/history snippet.
  - `Enter` on local active/parked hit focuses that session & pane; `Enter` on blocked hit offers immediate `[u]` jump to Director Console item; `Enter` on daemon hit invokes Spec 5 scoped attach (`bilterm attach <daemon> --session <S> --pane <P>`).
- **API Parity:** Existing `find.*`, `session_find.*` (`find.locate|focus|send`), `sem.resolve`, `bilterm_find`, `bilterm_session_find`, and `bilterm_sem_resolve` gain `include_parked` (default `true`), `include_daemons` (default `true`), `include_all_history` (default `true`), and structured filter fields in JSON/RPC/MCP/CLI.

---

## 4. Security, Performance & Verification

- **Security (`SEC-R01..04`):** All `history.log` snippets and scrollback matches pass through `crate::pane::redact` before rendering or returning over RPC/MCP; session directory traversal validates names via `secure_fs::validate_safe_name`; daemon tokens never appear in index entries.
- **Performance:** Incremental mtime cache keeps 80-session `history.log` + 320-pane search under `50ms` in headless benchmark tests; bounded `500`-result cap prevents OOM/IPC bloat.
- **Tests:** 80-session fixture (`1` active + `79` parked + `80` `history.log` files), structured filter tests (`tool:`, `state:`, `hist:`), secret-redaction regression test on history hits, and `UNI-R01` surface tests.
- **Parallel Subagent Execution Seams:** (1) `CrossSessionHistoryIndex` (`history_index.rs`), (2) `live.rs` + `session_find/matcher.rs` + `semantic/collect.rs` parked-session + cap upgrades, (3) structured filter parser + ranking, (4) Find Modal UI + API/MCP/CLI wiring + `tests/haystack_search.rs`.
