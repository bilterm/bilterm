# Decision Learning & Director Auto-Orchestration Design Specification

**Date:** 2026-12-19  
**Status:** Draft for review  
**Spec:** 4 of 5 (`Director & Haystack Suite`)  
**Scope:** Record human unblock decisions (`0600`), learn reusable preference rules to improve Spec 3 Advisor suggestions, and enable opt-in policy-gated auto-unblocking across 30–80 sessions.

---

## 1. Purpose & Boundaries

Even with a Central Unblock Console and an Advisor Agent, repeatedly approving identical safe prompts (`cargo test`, read-only `grep`, routine file edits in a workspace) across 30–80 sessions stays noisy unless the Director remembers how you decide. Spec 4 closes the loop safely: learn from every human decision first, improve Advisor suggestions second, and auto-orchestrate strictly bounded low-risk approvals only when explicitly opted in.

### Ownership Boundary
- **Spec 4 owns:**
  1. `DecisionJournal` (`src/wm/director/learner.rs`): append-only `0600` JSONL log (`<private_state_dir>/director/decisions.jsonl`) capturing human and director unblock/edit/deny/snooze decisions with normalized prompt signatures.
  2. `RuleMemory`: fast in-memory index matching `(tool_id, blocker_kind, signature_hash, cwd_prefix)` to precedent statistics and user-approved rules, feeding `precedents` into Spec 3's `AdviceBundle`.
  3. `AutoPolicyEngine` (`src/wm/director/policy.rs`): opt-in, risk-gated auto-unblocker (`off | allowlist | rule_match`, default `off`) with hard un-overridable safety blocks and audit events.
  4. Policy management UI/API (`:director policy`, `director.policy.*`, `director.history`, `director.rules`).

---

## 2. Decision Journal & Learning Loop (`learner.rs`)

### 2.1 Recorded `DecisionEvent`
Every time an unblock/deny/interrupt/snooze executes (via Console, CLI, RPC/MCP, or Auto-Policy):
```rust
pub struct DecisionEvent {
    pub ts_ms: u64,
    pub origin: String,
    pub session: String,
    pub tool_id: Option<String>,
    pub blocker_kind: String,
    pub prompt_signature: String,        // normalized hash + redacted pattern summary (paths/numbers generalized)
    pub cwd: Option<String>,
    pub proposed_action: Option<String>, // top AdviceProposal if present
    pub final_action: String,            // e.g. "choice:1", "text:...", "deny", "interrupt"
    pub accepted_advice: Option<bool>,   // true if rank-1 advice used verbatim, false if edited/overridden
    pub source: String,                  // "human:console" | "human:rpc" | "director:auto"
}
```
- **Storage (`SEC-R01..04`):** Written via `secure_fs` under `private_dir_in(&state_dir, "director")` (`0700` dir, `0600` `decisions.jsonl`, redacted via `redact.rs`, size-bounded rotation at 10 MB / 2 backup files). Never records `!ECHO` password text.

### 2.2 Precedent Retrieval & Rule Extraction
- **Precedents for Spec 3:** Given a new `BlockerSnapshot`, `RuleMemory` retrieves up to **5** matching past decisions (exact `prompt_signature` first, then `(tool_id, blocker_kind, cwd_prefix)`) showing `"Approved 14/14 times -> choice:1"` or `"User edited -> text:..."`, injected into Spec 3's `AdviceBundle.precedents`.
- **Promoted Rules (`LearnedRule`):** Patterns with consistent human approvals (configurable `[director] rule_promote_min_hits`, default `3`, `0` denials) surface as candidate rules in `:director rules` where the operator can pin/approve or reject them into `[director.rules]` (`allow | deny | ask`).

---

## 3. Policy-Gated Auto-Orchestrator (`policy.rs`)

### 3.1 Modes (`[director] auto_approve`, default `"off"`)
- `"off"` (**default**): Suggest-Only. Never dispatches input automatically.
- `"allowlist"`: Only auto-unblocks items matching explicit user-authored `[director.allowlist]` rules (e.g. `tool = "grok-build"`, `blocker_kind = "YesNo"`, `command_prefix = "cargo test"`).
- `"rule_match"`: Auto-unblocks when either an explicit allowlist rule matches **or** a human-approved `LearnedRule` + Spec 3 `AdviceProposal` both agree with `confidence >= auto_min_confidence` (default `0.90`).

### 3.2 Hard Un-Overridable Safety Gates
Auto-orchestration **MUST refuse and escalate to the human console** (even if a learned rule or `allowlist` matches) whenever ANY of the following hold:
1. `snapshot.password_locked == true` (`!ECHO`) or `snapshot.read_only == true` (`PROT`)
2. `snapshot.blocker_kind == BlockerKind::SudoPassword`
3. Prompt tail or proposed payload matches destructive-action denylist (`rm -rf`, `sudo`, `mkfs`, `dd if=`, `git push --force`, `DROP TABLE`, `chmod 777`, etc.)
4. `AdviceProposal.risk_class` is `Destructive` or `Unknown` (when running in `rule_match` mode)
5. `tool_id` is `None` (unregistered/unknown tool) or `snapshot` changed mid-evaluation (`prompt_hash` mismatch)
6. Daemon is `no_host_ptys` (`host_ptys: false`).

- **Audit & Observability:** Every auto-unblock emits `AutomationEvent::DirectorAutoUnblocked`, increments an OIA/Console counter (`Auto: N`), and logs `source: "director:auto"` into `decisions.jsonl` so `:director history --auto` gives instant 1-key inspection and `Ctrl-C` / pause (`:director auto pause`) halts all auto-unblocking globally.

---

## 4. Verification & Parallel Seams

- **Tests:** Hard safety gate invariant tests (`!ECHO`, `PROT`, `SudoPassword`, `rm -rf`, `Unknown` tool never auto-execute under any config), `0600` journal + rotation + secret redaction tests, precedent retrieval & rule promotion tests, and global pause/resume tests.
- **Parallel Subagent Execution Seams:** (1) `DecisionJournal` + `RuleMemory` (`learner.rs`), (2) `AutoPolicyEngine` + hard safety gates (`policy.rs`), (3) Console rules/history views + `UNI-R01` surfaces (`director.policy`, `director.rules`, `director.history`), (4) `tests/director_learning.rs`.
