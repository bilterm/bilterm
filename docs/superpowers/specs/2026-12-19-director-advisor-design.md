# Pluggable Advisor Agent ("Read & Suggest") Design Specification

**Date:** 2026-12-19  
**Status:** Draft for review  
**Spec:** 3 of 5 (`Director & Haystack Suite`)  
**Scope:** Connect an external or configured advisor agent to inspect blocked panes' prompts and attach ranked, risk-classified `AdviceProposal`s into Spec 1's Central Unblock Console.

---

## 1. Purpose & Boundaries

When dozens of sessions block simultaneously on tool permissions, merge conflicts, or agent questions, reading 30–40 lines of raw terminal output per pane is still cognitive friction. An **Advisor Agent** reads the blocking prompt and surrounding context on the operator's behalf and attaches concrete, actionable unblock suggestions (`1`, `y`, custom answer, or `escalate`) directly to each item in Spec 1's Unblock Console.

### Ownership Boundary
- **Spec 3 owns:**
  1. `AdviceBundle` builder & secret redactor (`src/wm/director/advisor.rs`): builds a bounded, redacted prompt-context payload for any `BlockerSnapshot`.
  2. `director.advice.set` / `director.advice.clear` RPC/HTTP/MCP/CLI surfaces and `Action::Director(DirectorOp::SetAdvice(..))` so *any* MCP/RPC client (e.g. a dedicated Bilterm agent pane running `claude`, `codex`, `agy`, `gemini`, `opencode`, `grok`) can pull `director.queue` + `director.inspect` and attach proposals.
  3. Optional headless `[director] advisor_cmd` background worker: spawns a configured one-shot advisor CLI when new `Blocked` panes appear (with concurrency limit, debounce, timeout, and strict JSON schema parsing).
  4. Spec 1 Unblock Console card UI integration (`a` accept top safe proposal, `A` copy payload to inline reply bar, `g` re-request advice).
- **Spec 4 owns:** Decision logging (`decisions.jsonl`), preference/rule injection into `AdviceBundle`, and opt-in auto-execution of proposals.

---

## 2. Data Contract (`AdviceBundle` & `AdviceProposal`)

```rust
pub enum RiskClass { SafeRead, WorkspaceWrite, Destructive, Unknown }

pub struct AdviceProposal {
    pub id: String,
    pub rank: u8,                        // 1 = primary recommendation
    pub action: AdviceAction,            // SendChoice(key) | SendText(String) | Interrupt | EscalateHuman
    pub payload: String,                 // exact bytes/text (without trailing \r unless choice)
    pub confidence: f32,                 // 0.0..=1.0
    pub risk_class: RiskClass,
    pub rationale: String,               // <= 200 chars shown in Unblock Console
    pub source: String,                  // e.g. "mcp:claude-advisor" | "cmd:grok"
    pub created_at_ms: u64,
}
```

### `AdviceBundle` Input Schema (Sent to Advisor)
- `bundle_version: 1`, `target: { origin, session, pane_id, coords }`
- `tool_id`, `blocker_kind`, `password_locked`, `read_only`
- `prompt_tail` (redacted 40-line VT tail), `parsed_choices`
- `recent_context`: last command (`agent.last_turn` / OSC-133 block), `cwd`, git branch (if known)
- `precedents`: top-K matching past human decisions injected by Spec 4 when available (empty in Spec 3 standalone).

---

## 3. Pluggable Execution Paths

1. **Path A — Live MCP / RPC Advisor Agent (Zero-Config):**
   - Bilterm emits `AutomationEvent::DirectorBlockerDetected { origin, session, pane_id, tool_id, blocker_kind }` to `events.poll` / SSE.
   - Any external or in-pane agent (`BILTERM_ORCHESTRATOR_PANE` or external MCP client) calls `director.inspect` -> reasons over `AdviceBundle` -> calls `director.advice.set` with `Vec<AdviceProposal>`.
2. **Path B — Configured Headless `[director] advisor_cmd` Worker:**
   - Configured in `config.toml` (`[director] advisor_cmd = ["claude", "-p", "--output-format", "json"]`, never API-writable via `:set`/`config.set` per `SEC-R01..04`).
   - Bounded async worker pool (`max_concurrent_advisor = 2`, `debounce_ms = 800`, `timeout_secs = 20`), passes `AdviceBundle` JSON via stdin (never CLI argv), parses strict JSON `{ "proposals": [...] }` response, and dispatches `Action::Director(DirectorOp::SetAdvice(...))`.
   - Never runs on `password_locked` (`!ECHO`) panes — password prompts never leave the terminal to an LLM!

---

## 4. Console UX & Safety Invariants

- **Safety:**
  - `password_locked` (`!ECHO`) panes are **excluded** from `AdviceBundle` dispatch (`advisor_cmd` skips them; `director.inspect` redacts tail on `!ECHO` panes) so credentials/passphrases are never sent to an external model.
  - `AdviceBundle` runs `crate::pane::redact` on all text before leaving Bilterm.
  - `advisor_cmd` is config-only (non-API-writable), runs in its own process group (`process_group(0)` + `SIGKILL` on timeout), and stale proposals are invalidated automatically if `BlockerSnapshot.prompt_hash` changes!
- **Console Keys:**
  - `a`: Executes rank-1 `AdviceProposal` **only if** `risk_class != Destructive && !password_locked && !read_only` (otherwise loads into reply bar with warning confirmation).
  - `A`: Loads proposal payload into inline reply bar for human editing before send.
  - `g`: Re-requests advice for the selected item.
- **Tests:** Stale-hash proposal invalidation, `!ECHO` bundle exclusion, `redact.rs` secret scrubbing, mock `advisor_cmd` JSON parsing + timeout kill, and `director.advice.set` MCP/RPC parity.
- **Parallel Subagent Execution Seams:** (1) `AdviceBundle` + redactor + stale-hash cache, (2) `advisor_cmd` process-group worker, (3) `director.advice.set` RPC/HTTP/MCP/CLI surfaces, (4) Unblock Console card UI + keybindings.
