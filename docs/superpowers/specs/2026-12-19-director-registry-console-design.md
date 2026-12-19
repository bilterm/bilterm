# Central Tool Registry, Blocker Inspector & Unblock Console Design Specification

**Date:** 2026-12-19  
**Status:** Draft for review  
**Spec:** 1 of 5 (`Director & Haystack Suite`)  
**Scope:** Combined Parts 1 + 2 — unified runtime/config tool registration, active + parked-session + multi-daemon blocker scanning (30–80+ sessions), and a dedicated split-pane Central Unblock Command Console (`UNI-R01`).

---

## 1. Purpose & Boundaries

Running 30–80 concurrent AI agent and build sessions (`grok`/`grok-build`, `agy`, `cursor-agent`, `pi`, `opencode`, `claude`, `codex`, `gemini`, custom CLIs) creates two compounding bottlenecks:
1. Bilterm's existing `AGENTS` table (`src/wm/agent_registry.rs`) and `[agents.<name>]` config (`src/config/agents.rs`) cannot register custom tools or approval grammars at runtime, and `AgentTracker` (`src/wm/agent_state.rs`) only classifies active `wm.panes` while ignoring parked `window_manage.background_sessions`.
2. `MissionControlHud` (`src/wm/agents_hud.rs`) only shows 12 tiles per page with 3-line previews and sends hardcoded `"yes"`/`"\r"` approvals, forcing the operator to hunt across dozens of windows just to read a blocking prompt or press `1`/`2`/`y`/custom text.

### Ownership Boundary
- **Spec 1 owns:**
  1. `ToolRegistry` (`src/wm/tool_registry/`): built-in presets, `[tools.*]`/`[agents.*]` TOML config, runtime CRUD, hybrid `Auto` + `Pinned` pane bindings, and custom approval prompt grammars.
  2. `BlockerScanner` + `DirectorState` (`src/wm/director/`): cached `BlockerSnapshot` extraction across active `wm.panes`, parked `window_manage.background_sessions`, and optional federated local `daemons/*.sock` instances.
  3. Central Unblock Command Console (`src/ui/director_console.rs`) and `UNI-R01` `Action::Director` / `Action::ToolRegistry` dispatch across keybindings, `:director`/`:unblock`/`:tool`, palette/help, JSON-RPC, HTTP REST/SSE, MCP, and CLI.
  4. The `AdviceProposal` slot on each `BlockerSnapshot` and `director.advice.set` hook surface consumed by Spec 3 (Advisor Agent) and Spec 4 (Learning & Auto-Orchestration).
- **Specs 2–5 own:** Cross-session Haystack Search (Spec 2), Advisor prompt-reading workers (Spec 3), decision memory + policy auto-unblock (Spec 4), and scoped remote attach (Spec 5).

---

## 2. Central `ToolRegistry` (`src/wm/tool_registry/`)

### 2.1 Data Model (`ToolDescriptor`)
Unifies `src/wm/agent_registry.rs` and `src/config/agents.rs` under a central registry owned privately on `WindowManager` (`ARCH-R02`):

```rust
pub enum ToolKind { Agent, Build, Server, Custom }

pub struct ApprovalRule {
    pub id: String,
    pub blocker_kind: BlockerKind,       // SudoPassword | McpPermission | FileWrite | ToolApproval | YesNo | Custom(String)
    pub line_pattern: String,            // regex matched against VT tail (compiled once on register)
    pub choices: Vec<PromptChoiceTemplate>, // e.g. [("1", "Allow once", SafeRead), ("2", "Allow session", WorkspaceWrite), ("n", "Deny", SafeRead)]
    pub allow_free_text: bool,
}

pub struct ToolDescriptor {
    pub id: String,                      // validated via secure_fs::validate_safe_name (e.g. "grok-build", "agy", "pi", "opencode")
    pub label: String,
    pub kind: ToolKind,
    pub match_argv: Vec<String>,         // process/command substrings
    pub match_titles: Vec<String>,       // window/pane title substrings
    pub match_env: Vec<String>,          // e.g. "BILTERM_TOOL=grok-build"
    pub working_patterns: Vec<String>,
    pub blocked_patterns: Vec<String>,
    pub error_patterns: Vec<String>,
    pub approval_rules: Vec<ApprovalRule>,
    pub supports_osc133: bool,
    pub supports_resume: bool,
}
```

### 2.2 Built-In Presets & Hybrid Binding
- **Built-in presets:** Preserves all 15 existing `AGENTS` (`claude`, `codex`, `gemini`, `agy`, `cursor-agent`, `grok`, `pi`, `opencode`, `aider`, `goose`, `amp`, `qwen`, `crush`, `copilot`, `ollama`) and adds **`grok-build`** (`grok` build wrapper/mode) plus default `ApprovalRule` grammars for numbered menus (`1.`/`2.`/`3.` / `❯ 1.`), `[y/N]` / `(y/n)`, tool/MCP permission prompts, and file-write confirmations.
- **Config + Runtime Precedence:**
  1. Built-in presets load at startup.
  2. `[agents.<name>]` (backward-compatible) and `[tools.<name>]` in `config.toml` merge/override patterns on reload.
  3. Runtime registrations (`tool.register` / `bilterm tool register` / `:tool register`, persisted optionally to `<private_state_dir>/tools/runtime.json` `0600`) add or override descriptors dynamically without restart (`ARCH-R04`: invalid regexes fail registration cleanly with field error).
- **Per-Pane Binding (`PaneToolBinding`):**
  - `PaneToolBinding::Auto { tool_id }` updates from pane process argv, title, and `BILTERM_TOOL` env hints.
  - `PaneToolBinding::Pinned { tool_id, registered_by, meta }` set via `tool.bind`, `:tool bind`, `BILTERM_TOOL`, or `dispatch` job metadata **takes precedence over heuristics** until `tool.unbind` or pane close.

---

## 3. Incremental `BlockerSnapshot` Scanner & Federation (`src/wm/director/`)

### 3.1 Scaling to 30–80+ Sessions (`320+` Panes)
- **`BlockerSnapshot` Cache:** Owned by `DirectorState` on `WindowManager` (`BTreeMap<PaneTargetKey, BlockerSnapshot>` where `PaneTargetKey = (OriginKey, String /* session */, PaneId)`).
- **Event-Driven + Bounded Sweep:**
  - Active `wm.panes` update when PTY bytes arrive (`poll_pty_outputs`) or on agent/OSC-133 state transitions.
  - Parked `window_manage.background_sessions` are scanned incrementally in bounded batches (e.g., 16 sessions per 100ms tick or immediately on `:director` open / `director.queue` RPC) by comparing each pane's VT sequence/output generation counter (`last_vt_rev`), skipping unchanged panes in O(1).
- **Extracted `BlockerSnapshot`:**
  - `origin`: `"local"` or `"daemon:<name>"`
  - `session`: session name, `pane_id`, `pane_key`, `coords` (`D:(W,S,Y,P)`)
  - `tool_id`: `Option<String>`, `binding_kind`: `"auto" | "pinned"`
  - `state`: `Working | Blocked | Idle | Done | Errored`
  - `blocker_kind`: `SudoPassword | McpPermission | FileWrite | ToolApproval | YesNo | Custom(String) | Stall`
  - `password_locked`: `bool` (`pane.is_injection_password_locked()` / `!ECHO`)
  - `read_only`: `bool` (`pane.is_read_only()`)
  - `prompt_tail`: `Vec<String>` (last **40** non-empty VT rows, ANSI-stripped and `redact.rs`-scrubbed for display/API; max 8 KB)
  - `prompt_hash`: `u64` (content hash of normalized `prompt_tail` + `blocker_kind`, used to invalidate stale `AdviceProposal`s and gate auto-unblock)
  - `parsed_choices`: `Vec<PromptChoice { key: String, label: String, payload: String, risk_hint: String }>`
  - `blocked_since_ms`, `snoozed_until_ms`, `advice: Vec<AdviceProposal>` (populated by Spec 3).

### 3.2 Multi-Daemon Federation (`src/wm/director/federation.rs`)
- Discovers sibling local daemon sockets under `<private_runtime_dir>/daemons/*.sock` (plus explicit configured peers in `[director] daemon_sockets`).
- Background tokio poller (500ms connect/read timeout per daemon, exponential backoff on dead sockets, authenticated via existing `secure_fs` token files) queries `director.queue` and merges remote `BlockerSnapshot` items under `origin = "daemon:<name>"`.
- Unblocking or snoozing a federated item forwards `director.unblock` / `director.snooze` over that daemon's JSON-RPC socket; unreachable daemons show an inline `DaemonHealth::Unreachable` badge without stalling local operations.

---

## 4. Central Unblock Command Console & `UNI-R01` Surfaces

### 4.1 Split-Pane Unblock Console (`src/ui/director_console.rs`)
- Registered as a mutually exclusive `Modal::DirectorConsole` (`ARCH-R02`), triggered via `:director`, `:unblock`, `Ctrl+X u` (and top menu / palette).
- **Left Pane (Triage Queue):**
  - Sorted oldest-blocked-first (with `Blocked` > `Errored` > `Stalled`), showing `[idx]`, tool badge (`grok-build`, `agy`, `pi`, `opencode`, etc.), `session / coords`, wait age (`2m14s`), blocker kind (`[PERM]`, `[1/2/3]`, `[!ECHO]`), and Advice badge (`[★]` when Spec 3 attaches a safe suggestion).
  - Filter bar (`/`): filter by text, `tool:<id>`, `session:<name>`, `daemon:<name>`, `state:blocked|errored|all`.
- **Right Pane (Prompt Context & Reply Bar):**
  - Displays the full 40-line `prompt_tail` (scrollable `PgUp`/`PgDn`), parsed numbered/y-n options (`[1] ...`, `[2] ...`, `[y] Yes`, `[n] No`), `!ECHO LOCK` / `PROT` banners, and Spec 3's `AdviceProposal` card.
  - **Direct Keys:**
    - `1..9` / `y` / `n`: sends matching choice payload + `\r` directly to the active, parked, or daemon pane without switching windows.
    - `r`: opens inline multi-line reply input (`Enter` submits `text + "\r"`, `Esc` cancels).
    - `Space`: toggles multi-select; `Ctrl+Enter`: batch-unblocks selected items (strictly refusing any `password_locked` or `read_only` item).
    - `s`: snooze (`5m` default); `i`: send `Ctrl-C` (`agent_interrupt` guards apply); `Enter`: close console and jump directly to that local session/pane (or launch Spec 5 scoped attach for daemon panes).

### 4.2 `UNI-R01` Control Surfaces
- **Colon:** `:tool register|unregister|list|bind|unbind|status`, `:director` / `:unblock [status|queue|unblock|snooze]`.
- **JSON-RPC / HTTP / MCP:**
  - `tool.register`, `tool.unregister`, `tool.list`, `tool.bind`, `tool.status` (`POST /api/tools/*`, `GET /api/tools`)
  - `director.queue`, `director.inspect`, `director.unblock`, `director.batch_unblock`, `director.snooze` (`GET /api/director/queue`, `POST /api/director/unblock`, etc.)
  - MCP tools: `bilterm_tool_registry` and `bilterm_director`
  - CLI: `bilterm tool ...` and `bilterm director ...`
- All mutations lower to `Action::ToolRegistry(...)` / `Action::Director(...)` via `WindowManager::apply` and pass `action_tests`, `command_registry`, and `api_conformance`.

---

## 5. Security, Performance & Verification

- **Security (`SEC-R01..04`):** `tool_id` validated via `validate_safe_name`; custom `approval_rules` regexes capped in count/length (non-backtracking `regex` crate, zero arbitrary code execution); `password_locked` (`!ECHO`) and `read_only` (`PROT`) panes **never** accept batch unblock or blind `y` shortcut without explicit foreground input/flag; runtime registry state stored `0600` under `private_dir_in`; `no_host_ptys` daemons refuse `director.unblock` / `director.batch_unblock` with `no_host_ptys`.
- **Module Size (`ARCH-R04`):** Split `src/wm/tool_registry/`, `src/wm/director/`, and `src/ui/director_console.rs` into focused <= 600-line modules; keep `src/wm/mod.rs` additions <= 5 lines.
- **Verification:** Unit tests for `ToolRegistry` grammar matching, parked-pane `BlockerSnapshot` extraction + 320-pane sweep latency, batch `!ECHO` refusal, mock multi-daemon socket federation, and integration suite `tests/director_surfaces.rs` covering `UNI-R01` parity.
- **Parallel Subagent Execution Seams:** (1) `src/wm/tool_registry/*`, (2) `src/wm/director/{mod,scanner,federation}.rs`, (3) `src/ui/director_console.rs`, (4) `src/api/` + `src/colon_command/` + `src/cli/` surfaces + `tests/director_surfaces.rs`.
