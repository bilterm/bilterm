# Pluggable Advisor Agent ("Read & Suggest") Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Connect external MCP/RPC advisor agents and an optional headless `[director] advisor_cmd` subprocess worker to inspect blocked panes via redacted, bounded `AdviceBundle` payloads and attach ranked, risk-classified `AdviceProposal` cards into Spec 1's Central Unblock Console with `UNI-R01` parity.

**Architecture:** Spec 3 extends Spec 1's `src/wm/director/` subsystem with `advisor.rs` (`AdviceBundle` builder, strict proposal validator, stale-hash cache, `DirectorOp` advice arms) and `advisor_worker.rs` (bounded, debounced, stdin-only async subprocess pool with Unix `process_group(0)` + `SIGKILL` timeout cleanup). Secret redaction builds on `src/pane/redact.rs` with zero new crates, `DirectorConfig` lives in `src/config/director.rs` (non-API-writable via `WindowManager::config_write_denied`), `AutomationEvent::DirectorBlockerDetected` streams via `events.poll` / SSE, and thin adapters expose `director.advice.{set,clear,request}` plus console keys `a`/`A`/`g` lowering exclusively to `Action::Director(DirectorOp::...)`.

**Tech Stack:** Rust 1.88+ (Edition 2024), `serde`, `serde_json`, `toml`, `tokio` (`process`, `sync`, `time`, `io-util`), `libc` (`kill` / `SIGKILL` on Unix), `ratatui` `0.30.0`, `crossterm` `0.29.0`, `tempfile` (dev), existing `crate::{pane::redact, secure_fs, action, config, wm, api, cli, colon_command, input, ui}`. Zero new dependencies in `Cargo.toml`.

## Global Constraints

- **Module Size (`ARCH-R04`):** Keep every new/modified file under `src/**/*.rs` ≤ 1000 lines (hard test backstop 1200). `src/wm/mod.rs` is 1151 lines (add ≤ 5 lines); `src/api/mcp.rs` is 1039 lines (keep additions to thin routing only, put helpers in `src/api/mcp_director.rs`); `src/api/rpc_dispatch.rs` is 919 lines (add thin single-line delegating arms only).
- **Unified `Action` Dispatch (`ARCH-R01`, `UNI-R01`):** Every advice mutation (`SetAdvice`, `ClearAdvice`, `RequestAdvice`, `AcceptTopAdvice`, `CopyTopAdviceToReply`) lowers to `Action::Director(DirectorOp::...)` through `WindowManager::apply` and is covered in `src/action_tests.rs::every_action_is_reachable_from_keymap_colon_or_rpc`.
- **Encapsulated State (`ARCH-R02`):** Keep `WindowManager`'s director state private; mutate `advice` exclusively through `DirectorState` methods called from `WindowManager::apply`.
- **Security & Secret Boundaries (`SEC-R01..04`):**
  - `[director]` (`DirectorConfig`, including `advisor_cmd`) is config-only and MUST be rejected by `WindowManager::config_write_denied` (`src/wm/wm_accessors.rs:149`) for `key == "director"` or `key.starts_with("director.")`.
  - `password_locked` (`!ECHO`) panes are **excluded** from `AdviceBundle` dispatch (`build_advice_bundle` returns `None`, `advisor_cmd` skips them, `director.inspect` replaces `prompt_tail` with `["[redacted: !ECHO password prompt]"]` and sets `advice_bundle: null`).
  - `AdviceBundle` runs `crate::pane::redact::scrub_lines` / `scrub_text` on every text field (`prompt_tail`, choice labels/payloads, `last_command`, `cwd`, `git_branch`) before leaving Bilterm; zero regex crate (linear-time scanning only).
  - Pass `AdviceBundle` JSON to `advisor_cmd` via **stdin only** (never CLI argv).
  - Run `advisor_cmd` in its own Unix process group (`.process_group(0)`) and send `libc::kill(-pgid, libc::SIGKILL)` on timeout **before** `child.wait().await` (mirroring `src/pane/browser_canvas/cdp_launch.rs:147,191`). Cap advisor stdout/stderr reads at `256 KiB`.
  - Stale proposals MUST be invalidated automatically whenever `BlockerSnapshot.prompt_hash` changes.
  - Console `a` executes rank-1 `AdviceProposal` **only if** `risk_class != RiskClass::Destructive && !password_locked && !read_only && !matches!(action, AdviceAction::EscalateHuman)`; otherwise loads payload into inline reply bar with warning confirmation.
- **Verification (`scripts/verify.sh`):** Use `-q` on `cargo` commands. Full gate: `./scripts/verify.sh` (or `--only clippy unit t:api_conformance t:director_advisor_surfaces` while iterating). Cross-OS compile check (`x86_64-pc-windows-msvc`) requires `#[cfg(unix)]` / `#[cfg(not(unix))]` guards around `process_group` and `libc::kill`.
- **RPC Drift Gate:** Every `"x.y" =>` arm in `AutomationControlPlane::dispatch_method` (`src/api/rpc_dispatch.rs`) MUST match `RPC_METHODS` (`src/api/rpc.rs:20`), verified by `tests/api_conformance.rs:409`.
- **Shift Case Distinction:** `src/input/keymap_tables.rs:670` strips `KeyModifiers::SHIFT` for `Char` in `tmux_manager_key_action`; the director console key lookup MUST preserve `SHIFT` / `'a'` vs `'A'` distinction so `a` (accept) and `A` (copy to reply bar) do not collide.

## Spec 1 Prerequisites (Shared Contracts Consumed by Spec 3)

Spec 1 (`docs/superpowers/specs/2026-12-19-director-registry-console-design.md`) is expected to land before executing Wave 1–3 of this plan (Wave 0 Tasks 1–2 have zero dependency on Spec 1 and can start immediately). Exact Spec 1 types/paths consumed here:

```rust
// src/wm/director/mod.rs (owned by Spec 1; extended by Task 3 & Task 5)
pub type PaneTargetKey = (String /* origin */, String /* session */, crate::pane::PaneId);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskClass { SafeRead, WorkspaceWrite, Destructive, Unknown }

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdviceAction { SendChoice(String), SendText(String), Interrupt, EscalateHuman }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AdviceProposal {
    pub id: String,
    pub rank: u8,
    pub action: AdviceAction,
    pub payload: String,
    pub confidence: f32,
    pub risk_class: RiskClass,
    pub rationale: String,
    pub source: String,
    pub created_at_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptChoice {
    pub key: String,
    pub label: String,
    pub payload: String,
    pub risk_hint: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BlockerSnapshot {
    pub origin: String,
    pub session: String,
    pub pane_id: crate::pane::PaneId,
    pub pane_key: String,
    pub coords: String,
    pub tool_id: Option<String>,
    pub binding_kind: String,
    pub state: String,
    pub blocker_kind: BlockerKind,
    pub password_locked: bool,
    pub read_only: bool,
    pub prompt_tail: Vec<String>,
    pub prompt_hash: u64,
    pub parsed_choices: Vec<PromptChoice>,
    pub blocked_since_ms: u64,
    pub snoozed_until_ms: Option<u64>,
    pub advice: Vec<AdviceProposal>,
}
```

If Spec 1 placed `DirectorConfig` inside `src/config/dotted.rs` or `src/config/director.rs`, extend that existing struct in place in Task 1 (preserving Spec 1's `enabled`, `sweep_batch_sessions`, `sweep_interval_ms`, `snooze_default_secs`, and `daemon_sockets` fields) rather than creating a duplicate.

## Parallel Execution Map

| Wave | Tasks (Disjoint Files — Dispatch Concurrently) | Dependency Gate |
|------|------------------------------------------------|-----------------|
| **Wave 0** | **Task 1** (`src/config/director.rs`, `src/config/mod.rs`, `src/wm/wm_accessors.rs`) ∥ **Task 2** (`src/pane/redact.rs`) | None (independent of Spec 1) |
| **Wave 1** | **Task 3** (`src/wm/director/advisor.rs`, `src/wm/director/mod.rs`, `src/action.rs`) ∥ **Task 4** (`src/api/playbook.rs`) | Wave 0 + Spec 1 merged |
| **Wave 2** | **Task 5** (`src/wm/director/advisor_worker.rs`, `src/wm/director/mod.rs` — single line `pub mod advisor_worker;`) ∥ **Task 6** (`src/api/rpc_director_advice.rs`, `src/api/rpc.rs`, `src/api/rpc_dispatch.rs`, `src/api/http_web.rs`, `src/api/mcp_director.rs`, `src/api/mcp.rs`, `src/cli/director_cmd.rs`, `src/cli/mod.rs`, `src/colon_command/parse_director.rs`, `src/colon_command/execute_director.rs`, `src/colon_command/mod.rs`) ∥ **Task 7** (`src/ui/director_console_advice.rs`, `src/ui/director_console.rs`, `src/input/keymap_tables.rs`, `src/input/director_console_keys.rs`) | Wave 1 |
| **Wave 3** | **Task 8** (`src/api/host_tick.rs`, `src/action_tests.rs`, `tests/director_advisor_surfaces.rs`) | Wave 2 |

> **Overlap check:** Zero files appear in two tasks within the same wave.

---

### Task 1: `[director]` Config (`DirectorConfig`), Validation & Non-API-Writable Gate

**Files:**
- Create: `src/config/director.rs`
- Modify: `src/config/mod.rs:19-44,330-344,421-425` (add `pub mod director; pub use director::DirectorConfig;`, field `pub director: DirectorConfig`, default initializer, and `cfg.director.validate()`)
- Modify: `src/wm/wm_accessors.rs:145-158` (deny `director` and `director.*` in `WindowManager::config_write_denied`)

**Interfaces:**
- Consumes: `crate::config::BiltermConfig`, `crate::wm::WindowManager::config_write_denied`
- Produces:
  - `pub const DEFAULT_MAX_CONCURRENT_ADVISOR: usize = 2;`
  - `pub const DEFAULT_ADVISOR_DEBOUNCE_MS: u64 = 800;`
  - `pub const DEFAULT_ADVISOR_TIMEOUT_SECS: u64 = 20;`
  - `pub struct DirectorConfig { pub daemon_sockets: Vec<String>, pub advisor_cmd: Vec<String>, pub max_concurrent_advisor: usize, pub advisor_debounce_ms: u64, pub advisor_timeout_secs: u64 }`
  - `impl DirectorConfig { pub fn validate(&self) -> Result<(), String>; pub fn advisor_source_label(&self) -> Option<String>; }`
  - `BiltermConfig.director: DirectorConfig`
  - `WindowManager::config_write_denied(&Action::ConfigSet("director.advisor_cmd", ...))` returns `Some(...)`.

- [ ] **Step 1: Write failing unit tests in `src/config/director.rs`**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::Action;
    use crate::config::BiltermConfig;
    use crate::wm::WindowManager;

    #[test]
    fn defaults_and_toml_parsing_match_spec() {
        let cfg = BiltermConfig::from_toml_str("").unwrap();
        assert!(cfg.director.advisor_cmd.is_empty());
        assert_eq!(cfg.director.max_concurrent_advisor, 2);
        assert_eq!(cfg.director.advisor_debounce_ms, 800);
        assert_eq!(cfg.director.advisor_timeout_secs, 20);
        assert_eq!(cfg.director.advisor_source_label(), None);
        assert!(cfg.director.validate().is_ok());

        let custom = BiltermConfig::from_toml_str(
            r#"
[director]
daemon_sockets = ["/run/user/1000/bilterm/daemons/a.sock"]
advisor_cmd = ["/usr/bin/claude", "-p", "--output-format", "json"]
max_concurrent_advisor = 3
advisor_debounce_ms = 500
advisor_timeout_secs = 15
"#,
        )
        .unwrap();
        assert_eq!(custom.director.advisor_cmd.len(), 4);
        assert_eq!(custom.director.max_concurrent_advisor, 3);
        assert_eq!(custom.director.advisor_debounce_ms, 500);
        assert_eq!(custom.director.advisor_timeout_secs, 15);
        assert_eq!(custom.director.advisor_source_label().as_deref(), Some("cmd:claude"));
        assert!(custom.director.validate().is_ok());
    }

    #[test]
    fn validate_rejects_invalid_bounds_and_cmd_argv() {
        let mut bad = DirectorConfig::default();
        bad.max_concurrent_advisor = 0;
        assert!(bad.validate().is_err());

        bad = DirectorConfig::default();
        bad.max_concurrent_advisor = 17;
        assert!(bad.validate().is_err());

        bad = DirectorConfig::default();
        bad.advisor_debounce_ms = 60_001;
        assert!(bad.validate().is_err());

        bad = DirectorConfig::default();
        bad.advisor_timeout_secs = 0;
        assert!(bad.validate().is_err());

        bad = DirectorConfig::default();
        bad.advisor_timeout_secs = 301;
        assert!(bad.validate().is_err());

        bad = DirectorConfig::default();
        bad.advisor_cmd = vec!["   ".to_string()];
        assert!(bad.validate().is_err());

        bad = DirectorConfig::default();
        bad.advisor_cmd = vec!["claude".to_string(), "bad\0arg".to_string()];
        assert!(bad.validate().is_err());
    }

    #[test]
    fn config_write_denied_blocks_director_section() {
        let mut wm = WindowManager::new_headless(24, 80);
        wm.config_mut().api.allow_config_write = true;
        assert!(wm.config_write_denied(&Action::ConfigSet("director".into(), "{}".into())).is_some());
        assert!(wm
            .config_write_denied(&Action::ConfigSet("director.advisor_cmd".into(), "[\"sh\"]".into()))
            .is_some());
        assert!(wm
            .config_write_denied(&Action::ConfigSet(" director.advisor_timeout_secs ".into(), "5".into()))
            .is_some());
    }
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -q --lib config::director::tests`
Expected: FAIL (`module director not found`).

- [ ] **Step 3: Implement `src/config/director.rs`, wire `src/config/mod.rs`, and guard `src/wm/wm_accessors.rs`**

Create `src/config/director.rs`:

```rust
//! `[director]` section: daemon federation peers and headless advisor worker settings (`SEC-R01..04`).
//!
//! Never API-writable: `WindowManager::config_write_denied` rejects `"director"` and `"director.*"`.

use std::path::Path;

use serde::{Deserialize, Serialize};

pub const DEFAULT_MAX_CONCURRENT_ADVISOR: usize = 2;
pub const DEFAULT_ADVISOR_DEBOUNCE_MS: u64 = 800;
pub const DEFAULT_ADVISOR_TIMEOUT_SECS: u64 = 20;

const MAX_CONCURRENT_CAP: usize = 16;
const MAX_DEBOUNCE_MS_CAP: u64 = 60_000;
const MAX_TIMEOUT_SECS_CAP: u64 = 300;

/// `[director]` settings in `config.toml`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DirectorConfig {
    /// Optional explicit sibling daemon socket paths federated by Spec 1.
    pub daemon_sockets: Vec<String>,
    /// Optional headless advisor CLI argv (`["claude", "-p", "--output-format", "json"]`).
    /// Empty disables the background worker. `AdviceBundle` JSON is passed on stdin only.
    pub advisor_cmd: Vec<String>,
    /// Maximum concurrent headless `advisor_cmd` subprocesses (`1..=16`, default `2`).
    pub max_concurrent_advisor: usize,
    /// Per-target debounce window before spawning `advisor_cmd` (`0..=60000` ms, default `800`).
    pub advisor_debounce_ms: u64,
    /// Hard timeout per `advisor_cmd` invocation before PGID `SIGKILL` (`1..=300` s, default `20`).
    pub advisor_timeout_secs: u64,
}

impl Default for DirectorConfig {
    fn default() -> Self {
        Self {
            daemon_sockets: Vec::new(),
            advisor_cmd: Vec::new(),
            max_concurrent_advisor: DEFAULT_MAX_CONCURRENT_ADVISOR,
            advisor_debounce_ms: DEFAULT_ADVISOR_DEBOUNCE_MS,
            advisor_timeout_secs: DEFAULT_ADVISOR_TIMEOUT_SECS,
        }
    }
}

impl DirectorConfig {
    /// Validates bounds and refuses empty or NUL-containing `advisor_cmd` entries.
    pub fn validate(&self) -> Result<(), String> {
        if !(1..=MAX_CONCURRENT_CAP).contains(&self.max_concurrent_advisor) {
            return Err(format!(
                "director.max_concurrent_advisor must be 1..={MAX_CONCURRENT_CAP}, got {}",
                self.max_concurrent_advisor
            ));
        }
        if self.advisor_debounce_ms > MAX_DEBOUNCE_MS_CAP {
            return Err(format!(
                "director.advisor_debounce_ms must be 0..={MAX_DEBOUNCE_MS_CAP}, got {}",
                self.advisor_debounce_ms
            ));
        }
        if !(1..=MAX_TIMEOUT_SECS_CAP).contains(&self.advisor_timeout_secs) {
            return Err(format!(
                "director.advisor_timeout_secs must be 1..={MAX_TIMEOUT_SECS_CAP}, got {}",
                self.advisor_timeout_secs
            ));
        }
        if let Some(exe) = self.advisor_cmd.first() {
            if exe.trim().is_empty() {
                return Err("director.advisor_cmd[0] must not be empty".to_string());
            }
            for (idx, arg) in self.advisor_cmd.iter().enumerate() {
                if arg.contains('\0') {
                    return Err(format!("director.advisor_cmd[{idx}] must not contain NUL bytes"));
                }
            }
        }
        Ok(())
    }

    /// Returns `"cmd:<basename>"` when `advisor_cmd` is configured.
    pub fn advisor_source_label(&self) -> Option<String> {
        let exe = self.advisor_cmd.first()?.trim();
        if exe.is_empty() {
            return None;
        }
        let name = Path::new(exe)
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty())
            .unwrap_or(exe);
        Some(format!("cmd:{name}"))
    }
}
```

In `src/config/mod.rs`:
- Near line 19: add `pub mod director;` and `pub use director::DirectorConfig;`.
- Inside `pub struct BiltermConfig` (near line 240): add:
  ```rust
  /// Director federation and pluggable advisor worker settings (`[director]`).
  pub director: DirectorConfig,
  ```
- Inside `impl Default for BiltermConfig` (near line 342): add `director: DirectorConfig::default(),`.
- Inside `BiltermConfig::load` (right after line 423 `cfg.agents.watchdog.validate()...`): add:
  ```rust
  cfg.director.validate().map_err(|e| format!("invalid {}: {e}", path.display()))?;
  ```

In `src/wm/wm_accessors.rs` (lines 149-154):
```rust
        if let Action::ConfigSet(key, _) = action
            && (key.trim() == "api" || key.trim().starts_with("api."))
        {
            return Some("the [api] section cannot be changed over the API".to_string());
        }
        if let Action::ConfigSet(key, _) = action
            && (key.trim() == "director" || key.trim().starts_with("director."))
        {
            return Some("the [director] section cannot be changed over the API".to_string());
        }
```

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test -q --lib config::director::tests && cargo test -q --lib config::tests`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/config/director.rs src/config/mod.rs src/wm/wm_accessors.rs
git commit -m "feat(director): add non-API-writable DirectorConfig with advisor settings"
```

---

### Task 2: Linear-Time Secret Scrubbing in `src/pane/redact.rs`

**Files:**
- Modify: `src/pane/redact.rs` (append `REDACTED_LINE`, `scrub_lines`, `scrub_text`, and tests; leave `classify` unchanged so `masked_text_never_returned` stays intact)

**Interfaces:**
- Consumes: existing private `classify`, `Exclusion::Secret`, `find_ci`, `tick` in `src/pane/redact.rs`
- Produces:
  - `pub const REDACTED_LINE: &str = "[redacted]";`
  - `pub fn scrub_lines(lines: &[String]) -> Vec<String>`
  - `pub fn scrub_text(text: &str) -> String`

- [ ] **Step 1: Write failing unit tests in `src/pane/redact.rs`**

Append inside `#[cfg(test)] mod tests` (or a new `#[cfg(test)] mod scrub_tests`):

```rust
#[cfg(test)]
mod scrub_tests {
    use super::*;

    #[test]
    fn scrubs_single_line_secrets_and_preserves_benign_rows() {
        let lines = vec![
            "Allow tool write to src/main.rs?".to_string(),
            "export API_KEY=hunter2-super-secret".to_string(),
            "curl -H 'Authorization: Bearer sk-abcdefghijklmnopqrstuvwxyz'".to_string(),
            "AWS_ID=AKIAIOSFODNN7EXAMPLE".to_string(),
            "postgres://admin:s3cr3t@db.internal/app".to_string(),
            "1. Allow once".to_string(),
        ];
        let scrubbed = scrub_lines(&lines);
        assert_eq!(scrubbed[0], "Allow tool write to src/main.rs?");
        assert_eq!(scrubbed[1], REDACTED_LINE);
        assert_eq!(scrubbed[2], REDACTED_LINE);
        assert_eq!(scrubbed[3], REDACTED_LINE);
        assert_eq!(scrubbed[4], REDACTED_LINE);
        assert_eq!(scrubbed[5], "1. Allow once");
    }

    #[test]
    fn scrubs_multiline_pem_private_key_blocks_including_truncated_tail() {
        let lines = vec![
            "header line".to_string(),
            "-----BEGIN OPENSSH PRIVATE KEY-----".to_string(),
            "b3BlbnNzaC1rZXktdjEAAAAABG5vbmU=".to_string(),
            "-----END OPENSSH PRIVATE KEY-----".to_string(),
            "after key".to_string(),
            "-----BEGIN RSA PRIVATE KEY-----".to_string(),
            "MIIEowIBAAKCAQEAtruncated".to_string(),
        ];
        let scrubbed = scrub_lines(&lines);
        assert_eq!(
            scrubbed,
            vec![
                "header line",
                REDACTED_LINE,
                REDACTED_LINE,
                REDACTED_LINE,
                "after key",
                REDACTED_LINE,
                REDACTED_LINE,
            ]
        );
    }

    #[test]
    fn scrub_text_handles_multiline_strings() {
        let raw = "cmd\nTOKEN=supersecret12345\ndone";
        assert_eq!(scrub_text(raw), format!("cmd\n{REDACTED_LINE}\ndone"));
        assert_eq!(scrub_text("git status"), "git status");
    }
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -q --lib pane::redact::scrub_tests`
Expected: FAIL (`scrub_lines` / `scrub_text` not defined).

- [ ] **Step 3: Implement `REDACTED_LINE`, `scrub_lines`, and `scrub_text` in `src/pane/redact.rs`**

Add directly above `#[cfg(test)] mod tests`:

```rust
/// Replacement text substituted for secret-bearing lines before leaving Bilterm.
pub const REDACTED_LINE: &str = "[redacted]";

fn is_pem_private_begin(line: &str) -> bool {
    const BEGIN: &str = "-----begin ";
    find_ci(line, BEGIN).is_some_and(|p| find_ci(&line[p + BEGIN.len()..], "private key-----").is_some())
}

fn is_pem_private_end(line: &str) -> bool {
    const END: &str = "-----end ";
    find_ci(line, END).is_some_and(|p| find_ci(&line[p + END.len()..], "private key-----").is_some())
}

/// Scrubs secret-bearing lines and multiline PEM private key blocks (fail-closed if truncated).
/// Single-pass and linear in total input bytes; no regex crate.
pub fn scrub_lines(lines: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(lines.len());
    let mut in_pem = false;
    for line in lines {
        tick(line.len());
        if in_pem {
            out.push(REDACTED_LINE.to_string());
            if is_pem_private_end(line) {
                in_pem = false;
            }
            continue;
        }
        if is_pem_private_begin(line) {
            out.push(REDACTED_LINE.to_string());
            // Keep `in_pem = true` unless an end marker appears on the same line.
            if !is_pem_private_end(line) {
                in_pem = true;
            }
            continue;
        }
        if classify(line) == Some(Exclusion::Secret) {
            out.push(REDACTED_LINE.to_string());
        } else {
            out.push(line.clone());
        }
    }
    out
}

/// Scrubs a single or multi-line string using [`scrub_lines`].
pub fn scrub_text(text: &str) -> String {
    if !text.contains('\n') {
        tick(text.len());
        return if is_pem_private_begin(text) || classify(text) == Some(Exclusion::Secret) {
            REDACTED_LINE.to_string()
        } else {
            text.to_string()
        };
    }
    let lines: Vec<String> = text.lines().map(ToString::to_string).collect();
    scrub_lines(&lines).join("\n")
}
```

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test -q --lib pane::redact`
Expected: PASS (including `masked_text_never_returned` and `classify_is_linear`).

- [ ] **Step 5: Commit**

```bash
git add src/pane/redact.rs
git commit -m "feat(redact): add linear-time scrub_lines and scrub_text with PEM block tracking"
```

---

### Task 3: `AdviceBundle` Builder, Proposal Validator, Stale-Hash Cache & `DirectorOp` Advice Arms

**Files:**
- Create: `src/wm/director/advisor.rs`
- Modify: `src/wm/director/mod.rs` (export `pub mod advisor;`, add `DirectorOp` advice variants, `advice_requests: BTreeSet<PaneTargetKey>` on `DirectorState`, `set_advice` / `clear_advice` / `request_advice` / `take_advice_requests` / `invalidate_stale_advice` methods, and `WindowManager::apply` handling for the new `DirectorOp` variants)

**Interfaces:**
- Consumes:
  - Spec 1 types in `src/wm/director/mod.rs`: `PaneTargetKey`, `BlockerSnapshot`, `PromptChoice`, `AdviceAction`, `RiskClass`, `AdviceProposal`, `DirectorState`, `DirectorOp`, `Action::Director`
  - `crate::pane::redact::{scrub_lines, scrub_text}` (Task 2)
  - `crate::wm::WindowManager` unblock/interrupt/reply-bar helpers from Spec 1
- Produces:
  - `pub const ADVICE_BUNDLE_VERSION: u32 = 1;`
  - `pub const MAX_RATIONALE_CHARS: usize = 200;`
  - `pub const MAX_ADVICE_PROPOSALS: usize = 8;`
  - `pub const MAX_ADVICE_PAYLOAD_BYTES: usize = 16 * 1024;`
  - `pub const REDACTED_ECHO_TAIL: &str = "[redacted: !ECHO password prompt]";`
  - `pub struct AdviceTarget { pub origin: String, pub session: String, pub pane_id: PaneId, pub coords: String }`
  - `pub struct AdviceRecentContext { pub last_command: Option<String>, pub cwd: Option<String>, pub git_branch: Option<String> }`
  - `pub struct AdvicePrecedent { pub blocker_kind: String, pub tool_id: Option<String>, pub action: AdviceAction, pub payload: String, pub rationale: String }`
  - `pub struct AdviceBundle { pub bundle_version: u32, pub target: AdviceTarget, pub tool_id: Option<String>, pub blocker_kind: String, pub password_locked: bool, pub read_only: bool, pub prompt_hash: u64, pub prompt_tail: Vec<String>, pub parsed_choices: Vec<PromptChoice>, pub recent_context: AdviceRecentContext, pub precedents: Vec<AdvicePrecedent> }`
  - `pub fn build_advice_bundle(snapshot: &BlockerSnapshot, recent_context: AdviceRecentContext, precedents: Vec<AdvicePrecedent>) -> Option<AdviceBundle>`
  - `pub fn redact_inspect_snapshot(snapshot: &BlockerSnapshot) -> BlockerSnapshot`
  - `pub fn validate_and_normalize_proposals(raw: Vec<AdviceProposal>, default_source: &str, now_ms: u64) -> Result<Vec<AdviceProposal>, String>`
  - `pub fn parse_advisor_response(raw_stdout: &[u8], default_source: &str, now_ms: u64) -> Result<Vec<AdviceProposal>, String>`
  - `pub fn top_proposal(snapshot: &BlockerSnapshot) -> Option<&AdviceProposal>`
  - `pub fn can_auto_accept(snapshot: &BlockerSnapshot, proposal: &AdviceProposal) -> bool`
  - `pub fn invalidate_stale_advice(snapshot: &mut BlockerSnapshot, new_hash: u64)`
  - `DirectorOp::{SetAdvice { target: PaneTargetKey, prompt_hash: u64, proposals: Vec<AdviceProposal> }, ClearAdvice { target: PaneTargetKey }, RequestAdvice { target: Option<PaneTargetKey> }, AcceptTopAdvice, CopyTopAdviceToReply}`
  - `DirectorState::{set_advice, clear_advice, request_advice, take_advice_requests}`
  - `WindowManager::director_recent_context(&self, target: &PaneTargetKey) -> AdviceRecentContext`
  - `DirectorState::upsert_snapshot(&mut self, snapshot: BlockerSnapshot)` (Spec 1 scanner insertion hook; calls `advisor::invalidate_stale_advice` when `prompt_hash` changes)

- [ ] **Step 1: Write failing unit tests in `src/wm/director/advisor.rs`**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::wm::director::BlockerKind;

    fn sample_snapshot(password_locked: bool, read_only: bool, prompt_hash: u64) -> BlockerSnapshot {
        BlockerSnapshot {
            origin: "local".to_string(),
            session: "main".to_string(),
            pane_id: 7,
            pane_key: "local:main:7".to_string(),
            coords: "D:(1,0,0,7)".to_string(),
            tool_id: Some("claude".to_string()),
            binding_kind: "auto".to_string(),
            state: "blocked".to_string(),
            blocker_kind: BlockerKind::ToolApproval,
            password_locked,
            read_only,
            prompt_tail: vec![
                "Allow bash tool?".to_string(),
                "API_KEY=hunter2secret123".to_string(),
                "1. Allow once".to_string(),
            ],
            prompt_hash,
            parsed_choices: vec![PromptChoice {
                key: "1".to_string(),
                label: "Allow TOKEN=abcdef123456".to_string(),
                payload: "1".to_string(),
                risk_hint: "safe_read".to_string(),
            }],
            blocked_since_ms: 1000,
            snoozed_until_ms: None,
            advice: Vec::new(),
        }
    }

    fn safe_proposal(rank: u8, risk_class: RiskClass, action: AdviceAction, payload: &str) -> AdviceProposal {
        AdviceProposal {
            id: format!("p{rank}"),
            rank,
            action,
            payload: payload.to_string(),
            confidence: 0.9,
            risk_class,
            rationale: "Read-only check".to_string(),
            source: "mcp:claude-advisor".to_string(),
            created_at_ms: 2000,
        }
    }

    #[test]
    fn excludes_password_locked_from_bundle_and_redacts_inspect() {
        let locked = sample_snapshot(true, false, 42);
        let ctx = AdviceRecentContext {
            last_command: Some("sudo ls".to_string()),
            cwd: Some("/tmp".to_string()),
            git_branch: Some("main".to_string()),
        };
        assert!(build_advice_bundle(&locked, ctx, Vec::new()).is_none());

        let redacted = redact_inspect_snapshot(&locked);
        assert_eq!(redacted.prompt_tail, vec![REDACTED_ECHO_TAIL.to_string()]);
        assert!(redacted.parsed_choices.is_empty());
        assert!(redacted.advice.is_empty());
    }

    #[test]
    fn scrubs_all_text_fields_in_advice_bundle() {
        let snap = sample_snapshot(false, false, 99);
        let ctx = AdviceRecentContext {
            last_command: Some("curl -H 'Authorization: Bearer tok_1234567890'".to_string()),
            cwd: Some("/home/u/repo".to_string()),
            git_branch: Some("feat/director".to_string()),
        };
        let bundle = build_advice_bundle(&snap, ctx, Vec::new()).expect("bundle");
        assert_eq!(bundle.bundle_version, 1);
        assert_eq!(bundle.prompt_tail[1], "[redacted]");
        assert_eq!(bundle.parsed_choices[0].label, "[redacted]");
        assert_eq!(bundle.recent_context.last_command.as_deref(), Some("[redacted]"));
        assert_eq!(bundle.recent_context.cwd.as_deref(), Some("/home/u/repo"));
        assert!(bundle.precedents.is_empty());
    }

    #[test]
    fn parses_strict_json_and_truncates_rationale() {
        let long_rationale = "r".repeat(250);
        let raw = serde_json::json!({
            "proposals": [{
                "id": "a1",
                "rank": 1,
                "action": { "send_choice": "1" },
                "payload": "1",
                "confidence": 0.85,
                "risk_class": "safe_read",
                "rationale": long_rationale,
                "source": "",
                "created_at_ms": 0
            }]
        })
        .to_string();
        let out = parse_advisor_response(raw.as_bytes(), "cmd:claude", 5555).unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].rationale.chars().count(), MAX_RATIONALE_CHARS);
        assert_eq!(out[0].source, "cmd:claude");
        assert_eq!(out[0].created_at_ms, 5555);

        let unknown_field = r#"{"proposals":[],"extra":1}"#;
        assert!(parse_advisor_response(unknown_field.as_bytes(), "cmd:claude", 1).is_err());
    }

    #[test]
    fn stale_hash_invalidates_advice_and_auto_accept_enforces_safety() {
        let mut snap = sample_snapshot(false, false, 10);
        snap.advice = vec![safe_proposal(1, RiskClass::SafeRead, AdviceAction::SendChoice("1".into()), "1")];
        assert!(can_auto_accept(&snap, top_proposal(&snap).unwrap()));

        invalidate_stale_advice(&mut snap, 10);
        assert_eq!(snap.advice.len(), 1);

        invalidate_stale_advice(&mut snap, 11);
        assert!(snap.advice.is_empty());
        assert_eq!(snap.prompt_hash, 11);

        let destr = safe_proposal(1, RiskClass::Destructive, AdviceAction::SendText("rm -rf /".into()), "rm -rf /");
        assert!(!can_auto_accept(&snap, &destr));

        let esc = safe_proposal(1, RiskClass::SafeRead, AdviceAction::EscalateHuman, "");
        assert!(!can_auto_accept(&snap, &esc));

        let locked = sample_snapshot(true, false, 11);
        let safe = safe_proposal(1, RiskClass::SafeRead, AdviceAction::SendChoice("y".into()), "y");
        assert!(!can_auto_accept(&locked, &safe));

        let ro = sample_snapshot(false, true, 11);
        assert!(!can_auto_accept(&ro, &safe));
    }
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -q --lib wm::director::advisor::tests`
Expected: FAIL (`module advisor not found`).

- [ ] **Step 3: Implement `src/wm/director/advisor.rs` and add `DirectorState` / `DirectorOp` hooks in `src/wm/director/mod.rs`**

Create `src/wm/director/advisor.rs`:

```rust
//! Pluggable Advisor Agent payload builder, redactor, validator, and stale-hash rules (Spec 3).

use serde::{Deserialize, Serialize};

use crate::pane::redact::{scrub_lines, scrub_text};
use crate::pane::PaneId;

use super::{AdviceAction, AdviceProposal, BlockerSnapshot, PromptChoice, RiskClass};

pub const ADVICE_BUNDLE_VERSION: u32 = 1;
pub const MAX_RATIONALE_CHARS: usize = 200;
pub const MAX_ADVICE_PROPOSALS: usize = 8;
pub const MAX_ADVICE_PAYLOAD_BYTES: usize = 16 * 1024;
pub const REDACTED_ECHO_TAIL: &str = "[redacted: !ECHO password prompt]";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdviceTarget {
    pub origin: String,
    pub session: String,
    pub pane_id: PaneId,
    pub coords: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdviceRecentContext {
    pub last_command: Option<String>,
    pub cwd: Option<String>,
    pub git_branch: Option<String>,
}

/// Matching historical human decision injected by Spec 4 (always empty in Spec 3 standalone).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdvicePrecedent {
    pub blocker_kind: String,
    pub tool_id: Option<String>,
    pub action: AdviceAction,
    pub payload: String,
    pub rationale: String,
}

/// Bounded, secret-scrubbed input JSON sent to external MCP advisors or `[director] advisor_cmd`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdviceBundle {
    pub bundle_version: u32,
    pub target: AdviceTarget,
    pub tool_id: Option<String>,
    pub blocker_kind: String,
    pub password_locked: bool,
    pub read_only: bool,
    pub prompt_hash: u64,
    pub prompt_tail: Vec<String>,
    pub parsed_choices: Vec<PromptChoice>,
    pub recent_context: AdviceRecentContext,
    pub precedents: Vec<AdvicePrecedent>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AdvisorResponseEnvelope {
    proposals: Vec<AdviceProposal>,
}

/// Builds a redacted `AdviceBundle`, or returns `None` when `snapshot.password_locked` (`!ECHO`).
pub fn build_advice_bundle(
    snapshot: &BlockerSnapshot,
    recent_context: AdviceRecentContext,
    precedents: Vec<AdvicePrecedent>,
) -> Option<AdviceBundle> {
    if snapshot.password_locked {
        return None;
    }
    let scrubbed_choices = snapshot
        .parsed_choices
        .iter()
        .map(|c| PromptChoice {
            key: c.key.clone(),
            label: scrub_text(&c.label),
            payload: scrub_text(&c.payload),
            risk_hint: c.risk_hint.clone(),
        })
        .collect();
    let scrubbed_context = AdviceRecentContext {
        last_command: recent_context.last_command.as_deref().map(scrub_text),
        cwd: recent_context.cwd.as_deref().map(scrub_text),
        git_branch: recent_context.git_branch.as_deref().map(scrub_text),
    };
    let scrubbed_precedents = precedents
        .into_iter()
        .map(|p| AdvicePrecedent {
            blocker_kind: p.blocker_kind,
            tool_id: p.tool_id,
            action: p.action,
            payload: scrub_text(&p.payload),
            rationale: scrub_text(&p.rationale),
        })
        .collect();
    Some(AdviceBundle {
        bundle_version: ADVICE_BUNDLE_VERSION,
        target: AdviceTarget {
            origin: snapshot.origin.clone(),
            session: snapshot.session.clone(),
            pane_id: snapshot.pane_id,
            coords: snapshot.coords.clone(),
        },
        tool_id: snapshot.tool_id.clone(),
        blocker_kind: format!("{:?}", snapshot.blocker_kind),
        password_locked: false,
        read_only: snapshot.read_only,
        prompt_hash: snapshot.prompt_hash,
        prompt_tail: scrub_lines(&snapshot.prompt_tail),
        parsed_choices: scrubbed_choices,
        recent_context: scrubbed_context,
        precedents: scrubbed_precedents,
    })
}

/// Returns a copy of `snapshot` safe for `director.inspect` API responses.
/// On `!ECHO` (`password_locked`) panes, replaces `prompt_tail` and drops choices/advice.
pub fn redact_inspect_snapshot(snapshot: &BlockerSnapshot) -> BlockerSnapshot {
    let mut copy = snapshot.clone();
    if copy.password_locked {
        copy.prompt_tail = vec![REDACTED_ECHO_TAIL.to_string()];
        copy.parsed_choices.clear();
        copy.advice.clear();
        return copy;
    }
    copy.prompt_tail = scrub_lines(&copy.prompt_tail);
    for choice in &mut copy.parsed_choices {
        choice.label = scrub_text(&choice.label);
        choice.payload = scrub_text(&choice.payload);
    }
    copy
}

/// Validates proposal fields, truncates `rationale` to 200 chars, fills default `source`/`created_at_ms`, and sorts by rank.
pub fn validate_and_normalize_proposals(
    raw: Vec<AdviceProposal>,
    default_source: &str,
    now_ms: u64,
) -> Result<Vec<AdviceProposal>, String> {
    if raw.len() > MAX_ADVICE_PROPOSALS {
        return Err(format!("too many advice proposals ({} > {MAX_ADVICE_PROPOSALS})", raw.len()));
    }
    let mut out = Vec::with_capacity(raw.len());
    for mut p in raw {
        if p.id.trim().is_empty() {
            return Err("advice proposal 'id' must not be empty".to_string());
        }
        if !p.confidence.is_finite() || !(0.0..=1.0).contains(&p.confidence) {
            return Err(format!("advice proposal '{}' confidence must be within 0.0..=1.0", p.id));
        }
        if p.payload.len() > MAX_ADVICE_PAYLOAD_BYTES {
            return Err(format!("advice proposal '{}' payload exceeds {MAX_ADVICE_PAYLOAD_BYTES} bytes", p.id));
        }
        if p.payload.contains('\0') {
            return Err(format!("advice proposal '{}' payload must not contain NUL bytes", p.id));
        }
        if let AdviceAction::SendChoice(ref k) = p.action
            && k.trim().is_empty()
        {
            return Err(format!("advice proposal '{}' send_choice key must not be empty", p.id));
        }
        p.rationale = p.rationale.chars().take(MAX_RATIONALE_CHARS).collect();
        if p.source.trim().is_empty() {
            p.source = default_source.to_string();
        }
        if p.created_at_ms == 0 {
            p.created_at_ms = now_ms;
        }
        out.push(p);
    }
    out.sort_by(|a, b| a.rank.cmp(&b.rank).then_with(|| a.id.cmp(&b.id)));
    Ok(out)
}

/// Strictly parses `{ "proposals": [...] }` returned on `advisor_cmd` stdout.
pub fn parse_advisor_response(
    raw_stdout: &[u8],
    default_source: &str,
    now_ms: u64,
) -> Result<Vec<AdviceProposal>, String> {
    let envelope: AdvisorResponseEnvelope = serde_json::from_slice(raw_stdout)
        .map_err(|e| format!("invalid advisor JSON response: {e}"))?;
    validate_and_normalize_proposals(envelope.proposals, default_source, now_ms)
}

/// Returns the primary (lowest `rank`) proposal attached to `snapshot`.
pub fn top_proposal(snapshot: &BlockerSnapshot) -> Option<&AdviceProposal> {
    snapshot.advice.iter().min_by_key(|p| p.rank)
}

/// True only when console `a` may execute `proposal` directly without manual reply-bar review.
pub fn can_auto_accept(snapshot: &BlockerSnapshot, proposal: &AdviceProposal) -> bool {
    !snapshot.password_locked
        && !snapshot.read_only
        && proposal.risk_class != RiskClass::Destructive
        && !matches!(proposal.action, AdviceAction::EscalateHuman)
}

/// Clears cached `advice` whenever a snapshot's `prompt_hash` changes.
pub fn invalidate_stale_advice(snapshot: &mut BlockerSnapshot, new_hash: u64) {
    if snapshot.prompt_hash != new_hash {
        snapshot.advice.clear();
        snapshot.prompt_hash = new_hash;
    }
}
```

In `src/wm/director/mod.rs`:
- Add `pub mod advisor;`.
- Add `advice_requests: std::collections::BTreeSet<PaneTargetKey>` on `DirectorState` (initialized empty).
- Add variants to `DirectorOp`:
  ```rust
  SetAdvice {
      target: PaneTargetKey,
      prompt_hash: u64,
      proposals: Vec<AdviceProposal>,
  },
  ClearAdvice {
      target: PaneTargetKey,
  },
  RequestAdvice {
      /// `None` targets the currently selected console row (used by keybinding `g`).
      target: Option<PaneTargetKey>,
  },
  AcceptTopAdvice,
  CopyTopAdviceToReply,
  ```
- Add methods on `DirectorState`:
  ```rust
  /// Stores proposals iff `target` exists, is not `!ECHO` locked, and `prompt_hash` still matches.
  pub fn set_advice(
      &mut self,
      target: &PaneTargetKey,
      prompt_hash: u64,
      proposals: Vec<AdviceProposal>,
  ) -> Result<bool, String> {
      let snap = self
          .snapshots
          .get_mut(target)
          .ok_or_else(|| format!("director target not found: {}:{}", target.1, target.2))?;
      if snap.password_locked || snap.prompt_hash != prompt_hash {
          return Ok(false);
      }
      let now_ms = std::time::SystemTime::now()
          .duration_since(std::time::UNIX_EPOCH)
          .map_or(0, |d| d.as_millis() as u64);
      snap.advice = advisor::validate_and_normalize_proposals(proposals, "mcp:advisor", now_ms)?;
      Ok(true)
  }

  /// Clears attached proposals for `target`.
  pub fn clear_advice(&mut self, target: &PaneTargetKey) -> Result<(), String> {
      let snap = self
          .snapshots
          .get_mut(target)
          .ok_or_else(|| format!("director target not found: {}:{}", target.1, target.2))?;
      snap.advice.clear();
      Ok(())
  }

  /// Enqueues an advice request unless `target` is `!ECHO` password-locked.
  pub fn request_advice(&mut self, target: &PaneTargetKey) -> Result<bool, String> {
      let snap = self
          .snapshots
          .get(target)
          .ok_or_else(|| format!("director target not found: {}:{}", target.1, target.2))?;
      if snap.password_locked {
          return Ok(false);
      }
      self.advice_requests.insert(target.clone());
      Ok(true)
  }

  /// Drains pending advice requests for the background `AdvisorWorker`.
  pub fn take_advice_requests(&mut self) -> Vec<PaneTargetKey> {
      std::mem::take(&mut self.advice_requests).into_iter().collect()
  }

  /// Inserts or updates a snapshot, clearing cached `advice` whenever `prompt_hash` changed.
  pub fn upsert_snapshot(&mut self, mut snapshot: BlockerSnapshot) {
      let key = (snapshot.origin.clone(), snapshot.session.clone(), snapshot.pane_id);
      if let Some(existing) = self.snapshots.get_mut(&key) {
          let new_hash = snapshot.prompt_hash;
          advisor::invalidate_stale_advice(existing, new_hash);
          snapshot.advice = std::mem::take(&mut existing.advice);
      }
      self.snapshots.insert(key, snapshot);
  }
  ```
- On `WindowManager` in `src/wm/director/mod.rs`:
  ```rust
  /// Builds `AdviceRecentContext` from the target pane's last OSC-133 command block and cwd (if local).
  pub fn director_recent_context(&self, target: &PaneTargetKey) -> advisor::AdviceRecentContext {
      if target.0 != "local" {
          return advisor::AdviceRecentContext::default();
      }
      let Some(pane) = self.pane(target.2) else {
          return advisor::AdviceRecentContext::default();
      };
      let last_command = pane
          .vt()
          .command_blocks()
          .last()
          .map(|b| b.command.clone())
          .filter(|s| !s.is_empty());
      advisor::AdviceRecentContext {
          last_command,
          cwd: None,
          git_branch: None,
      }
  }
  ```
- In `BlockerScanner` update path in `src/wm/director/mod.rs`, call `advisor::invalidate_stale_advice(existing, new_hash)` whenever updating an existing snapshot.
- In `WindowManager::apply` arm for `Action::Director(op)`:
  - `DirectorOp::SetAdvice { target, prompt_hash, proposals }` -> calls `self.director.set_advice(&target, prompt_hash, proposals)`; records status (`"advice attached"` or `"stale advice ignored"`).
  - `DirectorOp::ClearAdvice { target }` -> calls `self.director.clear_advice(&target)`.
  - `DirectorOp::RequestAdvice { target }` -> resolves `target.or_else(|| self.director.selected_target())`, calls `self.director.request_advice(&t)`; on `Ok(false)` sets status `"!ECHO locked: advice skipped"`.
  - `DirectorOp::AcceptTopAdvice` -> looks up selected snapshot + `advisor::top_proposal(snap)`:
    - If `advisor::can_auto_accept(snap, prop)`: executes `SendChoice(k)` / `SendText(t)` via Spec 1's `director_unblock_target`, or `Interrupt` via Spec 1's `director_interrupt_target`.
    - Else loads `prop.payload` into the console inline reply bar with warning banner (`"warning: confirm manually (destructive)"`, `"!ECHO locked"`, `"read-only PROT"`, or `"escalated to human"`).
  - `DirectorOp::CopyTopAdviceToReply` -> loads `prop.payload` into the console inline reply bar for human editing.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test -q --lib wm::director::advisor::tests`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/wm/director/advisor.rs src/wm/director/mod.rs
git commit -m "feat(director): add AdviceBundle builder, validator, stale-hash cache, and DirectorOp advice arms"
```

---

### Task 4: `AutomationEvent::DirectorBlockerDetected` Event Bus Variant

**Files:**
- Modify: `src/api/playbook.rs:56-63,153-162` (add `DirectorBlockerDetected` variant and `to_json` arm)

**Interfaces:**
- Consumes: `crate::api::json::JsonValue`
- Produces:
  - `AutomationEvent::DirectorBlockerDetected { origin: String, session: String, pane_id: usize, tool_id: Option<String>, blocker_kind: String }`
  - JSON representation: `{"type":"director_blocker_detected","origin":...,"session":...,"pane_id":...,"tool_id":...,"blocker_kind":...}` (automatically streamed by `events.poll` and `GET /events` SSE in `src/api/http.rs:530,552`).

- [ ] **Step 1: Write failing unit test in `src/api/playbook.rs`**

Add inside `#[cfg(test)] mod tests` at the bottom of `src/api/playbook.rs`:

```rust
    #[test]
    fn director_blocker_detected_serializes_expected_json() {
        let ev = AutomationEvent::DirectorBlockerDetected {
            origin: "local".to_string(),
            session: "build".to_string(),
            pane_id: 12,
            tool_id: Some("grok-build".to_string()),
            blocker_kind: "ToolApproval".to_string(),
        };
        let j = ev.to_json();
        assert_eq!(j.get("type").and_then(JsonValue::as_str), Some("director_blocker_detected"));
        assert_eq!(j.get("origin").and_then(JsonValue::as_str), Some("local"));
        assert_eq!(j.get("session").and_then(JsonValue::as_str), Some("build"));
        assert_eq!(j.get("pane_id").and_then(JsonValue::as_usize), Some(12));
        assert_eq!(j.get("tool_id").and_then(JsonValue::as_str), Some("grok-build"));
        assert_eq!(j.get("blocker_kind").and_then(JsonValue::as_str), Some("ToolApproval"));

        let no_tool = AutomationEvent::DirectorBlockerDetected {
            origin: "daemon:build".to_string(),
            session: "s1".to_string(),
            pane_id: 3,
            tool_id: None,
            blocker_kind: "YesNo".to_string(),
        };
        assert!(matches!(no_tool.to_json().get("tool_id"), Some(JsonValue::Null)));
    }
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -q --lib api::playbook::tests::director_blocker_detected_serializes_expected_json`
Expected: FAIL (`DirectorBlockerDetected` variant not found).

- [ ] **Step 3: Add `DirectorBlockerDetected` variant and `to_json` arm in `src/api/playbook.rs`**

After line 62 (`WatchdogAlert { ... },`):

```rust
    /// Blocked pane detected by the Director scanner (Spec 3 Path A advisor trigger).
    DirectorBlockerDetected {
        origin: String,
        session: String,
        pane_id: usize,
        tool_id: Option<String>,
        blocker_kind: String,
    },
```

After line 159 (`Self::WatchdogAlert { ... } => ...`):

```rust
            Self::DirectorBlockerDetected {
                origin,
                session,
                pane_id,
                tool_id,
                blocker_kind,
            } => JsonValue::obj([
                ("type", JsonValue::String("director_blocker_detected".to_string())),
                ("origin", JsonValue::String(origin.clone())),
                ("session", JsonValue::String(session.clone())),
                ("pane_id", JsonValue::Number(*pane_id as i64)),
                (
                    "tool_id",
                    tool_id
                        .as_ref()
                        .map_or(JsonValue::Null, |t| JsonValue::String(t.clone())),
                ),
                ("blocker_kind", JsonValue::String(blocker_kind.clone())),
            ]),
```

- [ ] **Step 4: Run test to verify pass**

Run: `cargo test -q --lib api::playbook::tests::director_blocker_detected_serializes_expected_json`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/api/playbook.rs
git commit -m "feat(api): add AutomationEvent::DirectorBlockerDetected"
```

---

### Task 5: Headless `[director] advisor_cmd` Process-Group Worker

**Files:**
- Create: `src/wm/director/advisor_worker.rs`
- Modify: `src/wm/director/mod.rs` (add `pub mod advisor_worker;`)

**Interfaces:**
- Consumes:
  - `crate::config::DirectorConfig` (Task 1)
  - `crate::wm::director::advisor::{AdviceBundle, parse_advisor_response}` (Task 3)
  - `crate::wm::director::{AdviceProposal, DirectorOp, PaneTargetKey}` (Spec 1 / Task 3)
- Produces:
  - `pub const MAX_ADVISOR_OUTPUT_BYTES: usize = 256 * 1024;`
  - `pub struct AdvisorJob { pub target: PaneTargetKey, pub bundle: AdviceBundle }`
  - `pub struct AdvisorOutcome { pub target: PaneTargetKey, pub prompt_hash: u64, pub result: Result<Vec<AdviceProposal>, String> }`
  - `pub struct AdvisorWorker` with `pub fn spawn(config: &DirectorConfig) -> Option<Self>`, `pub fn enqueue(&self, job: AdvisorJob) -> bool`, `pub fn try_recv(&mut self) -> Option<AdvisorOutcome>`
  - `pub async fn run_advisor_cmd(cmd: &[String], bundle: &AdviceBundle, timeout: Duration, default_source: &str) -> Result<Vec<AdviceProposal>, String>`
  - `pub fn pump_advisor_requests(wm: &mut crate::wm::WindowManager, worker: &AdvisorWorker)`
  - `pub fn drain_advisor_outcomes(wm: &mut crate::wm::WindowManager, worker: &mut AdvisorWorker)`

- [ ] **Step 1: Write failing unit tests in `src/wm/director/advisor_worker.rs`**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::wm::director::advisor::{AdviceRecentContext, AdviceTarget};
    use crate::wm::director::{AdviceAction, RiskClass};

    fn test_bundle(password_locked: bool) -> AdviceBundle {
        AdviceBundle {
            bundle_version: 1,
            target: AdviceTarget {
                origin: "local".to_string(),
                session: "s1".to_string(),
                pane_id: 4,
                coords: "D:(1,0,0,4)".to_string(),
            },
            tool_id: Some("claude".to_string()),
            blocker_kind: "ToolApproval".to_string(),
            password_locked,
            read_only: false,
            prompt_hash: 777,
            prompt_tail: vec!["Allow edit?".to_string()],
            parsed_choices: Vec::new(),
            recent_context: AdviceRecentContext::default(),
            precedents: Vec::new(),
        }
    }

    #[tokio::test]
    async fn skips_password_locked_and_parses_mock_advisor_stdin_stdout() {
        let locked = test_bundle(true);
        let cmd = vec!["sh".to_string(), "-c".to_string(), "exit 99".to_string()];
        let err = run_advisor_cmd(&cmd, &locked, Duration::from_secs(2), "cmd:sh")
            .await
            .unwrap_err();
        assert!(err.contains("!ECHO"));

        #[cfg(unix)]
        {
            let dir = tempfile::tempdir().unwrap();
            let marker = dir.path().join("stdin.json");
            let script = format!(
                "cat > '{}' && printf '%s' '{{\"proposals\":[{{\"id\":\"p1\",\"rank\":1,\"action\":{{\"send_choice\":\"1\"}},\"payload\":\"1\",\"confidence\":0.9,\"risk_class\":\"safe_read\",\"rationale\":\"ok\",\"source\":\"\",\"created_at_ms\":100}}]}}'",
                marker.display()
            );
            let cmd = vec!["sh".to_string(), "-c".to_string(), script];
            let proposals = run_advisor_cmd(&cmd, &test_bundle(false), Duration::from_secs(5), "cmd:mock")
                .await
                .unwrap();
            assert_eq!(proposals.len(), 1);
            assert_eq!(proposals[0].action, AdviceAction::SendChoice("1".to_string()));
            assert_eq!(proposals[0].risk_class, RiskClass::SafeRead);
            assert_eq!(proposals[0].source, "cmd:mock");
            let sent: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&marker).unwrap()).unwrap();
            assert_eq!(sent["bundle_version"], 1);
            assert_eq!(sent["prompt_hash"], 777);
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn kills_process_group_on_timeout() {
        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("child.pid");
        let script = format!("sleep 30 & echo $! > '{}' && wait", pid_file.display());
        let cmd = vec!["sh".to_string(), "-c".to_string(), script];
        let err = run_advisor_cmd(&cmd, &test_bundle(false), Duration::from_millis(250), "cmd:slow")
            .await
            .unwrap_err();
        assert!(err.contains("timed out"), "unexpected error: {err}");
        if let Ok(raw_pid) = std::fs::read_to_string(&pid_file)
            && let Ok(pid) = raw_pid.trim().parse::<i32>()
        {
            tokio::time::sleep(Duration::from_millis(100)).await;
            // SAFETY: signal 0 only probes existence.
            let alive = unsafe { libc::kill(pid, 0) } == 0;
            assert!(!alive, "descendant pid {pid} survived PGID SIGKILL");
        }
    }
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -q --lib wm::director::advisor_worker::tests`
Expected: FAIL (`module advisor_worker not found`).

- [ ] **Step 3: Implement `src/wm/director/advisor_worker.rs` and export in `src/wm/director/mod.rs`**

Create `src/wm/director/advisor_worker.rs`:

```rust
//! Bounded, debounced headless `[director] advisor_cmd` subprocess worker (Spec 3 Path B).
//!
//! Security invariants (`SEC-R01..04`):
//! - Never runs on `password_locked` (`!ECHO`) bundles.
//! - Passes `AdviceBundle` JSON on stdin only (never CLI argv).
//! - Unix: spawns with `process_group(0)` and sends `SIGKILL` to `-pgid` on timeout BEFORE reap.
//! - Caps stdout/stderr reads to `MAX_ADVISOR_OUTPUT_BYTES` (256 KiB).

use std::collections::HashMap;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio::sync::{mpsc, Semaphore};

use crate::action::Action;
use crate::config::DirectorConfig;
use crate::wm::WindowManager;

use super::advisor::{build_advice_bundle, parse_advisor_response, AdviceBundle};
use super::{AdviceProposal, DirectorOp, PaneTargetKey};

pub const MAX_ADVISOR_OUTPUT_BYTES: usize = 256 * 1024;
const JOB_QUEUE_CAPACITY: usize = 64;
const OUTCOME_QUEUE_CAPACITY: usize = 64;

pub struct AdvisorJob {
    pub target: PaneTargetKey,
    pub bundle: AdviceBundle,
}

pub struct AdvisorOutcome {
    pub target: PaneTargetKey,
    pub prompt_hash: u64,
    pub result: Result<Vec<AdviceProposal>, String>,
}

pub struct AdvisorWorker {
    tx: mpsc::Sender<AdvisorJob>,
    rx: mpsc::Receiver<AdvisorOutcome>,
}

#[cfg(unix)]
fn kill_process_group(pgid: Option<u32>) {
    if let Some(pid) = pgid.and_then(|p| i32::try_from(p).ok()).filter(|&p| p > 1) {
        // SAFETY: child leads its own group via `process_group(0)`, and has not yet been reaped
        // via `wait()`, so the kernel cannot have reused `pid` for an unrelated group.
        unsafe { libc::kill(-pid, libc::SIGKILL) };
    }
}

#[cfg(not(unix))]
fn kill_process_group(_pgid: Option<u32>) {}

async fn read_capped<R: AsyncRead + Unpin>(reader: Option<R>, limit: usize) -> Result<Vec<u8>, String> {
    let Some(r) = reader else {
        return Ok(Vec::new());
    };
    let mut buf = Vec::new();
    r.take((limit + 1) as u64)
        .read_to_end(&mut buf)
        .await
        .map_err(|e| format!("advisor read failed: {e}"))?;
    if buf.len() > limit {
        return Err(format!("advisor output exceeds {limit} bytes"));
    }
    Ok(buf)
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Runs one headless advisor subprocess invocation with stdin JSON, bounded output, and timeout PGID kill.
pub async fn run_advisor_cmd(
    cmd: &[String],
    bundle: &AdviceBundle,
    timeout: Duration,
    default_source: &str,
) -> Result<Vec<AdviceProposal>, String> {
    if bundle.password_locked {
        return Err("refusing to dispatch !ECHO password_locked bundle to advisor_cmd".to_string());
    }
    let (exe, args) = cmd
        .split_first()
        .filter(|(e, _)| !e.trim().is_empty())
        .ok_or_else(|| "director.advisor_cmd is empty".to_string())?;
    let payload = serde_json::to_vec(bundle)
        .map_err(|e| format!("failed to encode AdviceBundle: {e}"))?;

    let mut command = Command::new(exe);
    command
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);

    let mut child = command
        .spawn()
        .map_err(|e| format!("failed to spawn advisor_cmd '{exe}': {e}"))?;
    let pgid = child.id();
    let mut stdin = child.stdin.take();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let run = async {
        if let Some(mut s) = stdin.take() {
            let _ = s.write_all(&payload).await;
            let _ = s.flush().await;
            // Dropping `s` sends EOF so stdin-reading advisors finish reading immediately.
        }
        let (out_res, err_res, status_res) = tokio::join!(
            read_capped(stdout, MAX_ADVISOR_OUTPUT_BYTES),
            read_capped(stderr, MAX_ADVISOR_OUTPUT_BYTES),
            child.wait(),
        );
        let status = status_res.map_err(|e| format!("advisor wait failed: {e}"))?;
        let out = out_res?;
        let err = err_res?;
        if !status.success() {
            let snippet: String = String::from_utf8_lossy(&err)
                .chars()
                .filter(|c| !c.is_control())
                .take(160)
                .collect();
            return Err(format!("advisor exited with {status}: {snippet}"));
        }
        parse_advisor_response(&out, default_source, now_epoch_ms())
    };

    match tokio::time::timeout(timeout, run).await {
        Ok(res) => res,
        Err(_) => {
            // Signal the entire process group BEFORE reaping the leader.
            kill_process_group(pgid);
            #[cfg(not(unix))]
            let _ = child.kill().await;
            let _ = child.wait().await;
            Err(format!("advisor timed out after {}s", timeout.as_secs()))
        }
    }
}

impl AdvisorWorker {
    /// Spawns the background debounced worker if `config.advisor_cmd` is non-empty.
    pub fn spawn(config: &DirectorConfig) -> Option<Self> {
        if config.advisor_cmd.is_empty() || config.validate().is_err() {
            return None;
        }
        let cmd = config.advisor_cmd.clone();
        let source = config.advisor_source_label().unwrap_or_else(|| "cmd:advisor".to_string());
        let debounce = Duration::from_millis(config.advisor_debounce_ms);
        let timeout = Duration::from_secs(config.advisor_timeout_secs);
        let permits = Arc::new(Semaphore::new(config.max_concurrent_advisor));
        let (tx, mut rx) = mpsc::channel::<AdvisorJob>(JOB_QUEUE_CAPACITY);
        let (out_tx, out_rx) = mpsc::channel::<AdvisorOutcome>(OUTCOME_QUEUE_CAPACITY);

        tokio::spawn(async move {
            let mut pending: HashMap<PaneTargetKey, tokio::task::AbortHandle> = HashMap::new();
            while let Some(job) = rx.recv().await {
                if job.bundle.password_locked {
                    continue;
                }
                if let Some(prev) = pending.remove(&job.target) {
                    prev.abort();
                }
                let cmd = cmd.clone();
                let source = source.clone();
                let permits = permits.clone();
                let out_tx = out_tx.clone();
                let target_key = job.target.clone();
                let handle = tokio::spawn(async move {
                    if !debounce.is_zero() {
                        tokio::time::sleep(debounce).await;
                    }
                    let Ok(_permit) = permits.acquire_owned().await else {
                        return;
                    };
                    let hash = job.bundle.prompt_hash;
                    let result = run_advisor_cmd(&cmd, &job.bundle, timeout, &source).await;
                    let _ = out_tx
                        .send(AdvisorOutcome {
                            target: job.target,
                            prompt_hash: hash,
                            result,
                        })
                        .await;
                })
                .abort_handle();
                pending.insert(target_key, handle);
            }
            for (_, handle) in pending.drain() {
                handle.abort();
            }
        });

        Some(Self { tx, rx: out_rx })
    }

    /// Non-blocking enqueue; returns `false` if the bounded queue is full or the worker stopped.
    pub fn enqueue(&self, job: AdvisorJob) -> bool {
        if job.bundle.password_locked {
            return false;
        }
        self.tx.try_send(job).is_ok()
    }

    /// Non-blocking poll for completed advisor outcomes.
    pub fn try_recv(&mut self) -> Option<AdvisorOutcome> {
        self.rx.try_recv().ok()
    }
}

/// Drains queued `DirectorState` advice requests and submits redacted bundles to `worker`.
pub fn pump_advisor_requests(wm: &mut WindowManager, worker: &AdvisorWorker) {
    let targets = wm.director_mut().take_advice_requests();
    for target in targets {
        let Some(snap) = wm.director().snapshot(&target) else {
            continue;
        };
        let ctx = wm.director_recent_context(&target);
        if let Some(bundle) = build_advice_bundle(snap, ctx, Vec::new()) {
            let _ = worker.enqueue(AdvisorJob { target, bundle });
        }
    }
}

/// Applies completed advisor outcomes through `WindowManager::apply(Action::Director(..))`.
pub fn drain_advisor_outcomes(wm: &mut WindowManager, worker: &mut AdvisorWorker) {
    while let Some(outcome) = worker.try_recv() {
        match outcome.result {
            Ok(proposals) => {
                let _ = wm.apply(Action::Director(DirectorOp::SetAdvice {
                    target: outcome.target,
                    prompt_hash: outcome.prompt_hash,
                    proposals,
                }));
            }
            Err(err) => {
                tracing::debug!(error = %err, "director advisor_cmd failed");
            }
        }
    }
}
```

In `src/wm/director/mod.rs`, add: `pub mod advisor_worker;`.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test -q --lib wm::director::advisor_worker::tests`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/wm/director/advisor_worker.rs src/wm/director/mod.rs
git commit -m "feat(director): add debounced advisor_cmd worker with Unix process-group timeout kill"
```

---

### Task 6: `director.advice.{set,clear,request}` RPC, HTTP, MCP, CLI & Colon Surfaces (`UNI-R01`)

**Files:**
- Create: `src/api/rpc_director_advice.rs`
- Modify: `src/api/mod.rs` (add `mod rpc_director_advice;` and `mod mcp_director;`)
- Modify: `src/api/rpc.rs` (append `"director.advice.set"`, `"director.advice.clear"`, `"director.advice.request"` to `RPC_METHODS`)
- Modify: `src/api/rpc_dispatch.rs` (add 3 thin delegating arms matching `RPC_METHODS`)
- Modify: `src/api/http_web.rs:83-105` (add `POST /api/director/advice`, `DELETE /api/director/advice`, `POST /api/director/advice/request` + `405` arm)
- Create: `src/api/mcp_director.rs`
- Modify: `src/api/mcp.rs:115-120` (extend `bilterm_director` routing via `mcp_director::director_advice_method`)
- Create: `src/cli/director_cmd.rs`
- Modify: `src/cli/mod.rs:24,68-69` (add `"director"` to `CLI_COMMANDS` if not already present, `"json"` to `VALUE_FLAGS`, `"stdin"` to `BOOL_FLAGS`, dispatch `director` advice subcommands)
- Create: `src/colon_command/parse_director.rs` (or extend Spec 1's file if present)
- Create: `src/colon_command/execute_director.rs` (or extend Spec 1's file if present)
- Modify: `src/colon_command/mod.rs` (wire `:director advice ...`)

**Interfaces:**
- Consumes:
  - `Action::Director(DirectorOp::{SetAdvice, ClearAdvice, RequestAdvice, AcceptTopAdvice, CopyTopAdviceToReply})` (Task 3)
  - `crate::wm::director::advisor::{build_advice_bundle, redact_inspect_snapshot, validate_and_normalize_proposals, AdviceRecentContext}` (Task 3)
- Produces:
  - RPC methods: `"director.advice.set"`, `"director.advice.clear"`, `"director.advice.request"`
  - HTTP REST: `POST /api/director/advice`, `DELETE /api/director/advice`, `POST /api/director/advice/request`
  - MCP tool action values on `bilterm_director`: `"advice_set"`, `"advice_clear"`, `"advice_request"`
  - CLI: `bilterm director advice-set <TARGET> (--json <JSON> | --stdin)`, `bilterm director advice-clear <TARGET>`, `bilterm director advice-request <TARGET>`
  - Colon: `:director advice set <target> <json>`, `:director advice clear <target>`, `:director advice request <target>`, `:director advice accept`, `:director advice copy`
  - Helper `pub(super) fn inspect_payload(snapshot: &BlockerSnapshot, ctx: AdviceRecentContext) -> JsonValue` for Spec 1's `director.inspect` (redacts `prompt_tail` and emits `advice_bundle: null` when `password_locked == true`).

- [ ] **Step 1: Write failing tests in `src/api/rpc_director_advice.rs` and `src/cli/director_cmd.rs`**

In `src/api/rpc_director_advice.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::wm::director::{BlockerKind, BlockerSnapshot};

    #[test]
    fn parse_target_supports_colon_triples_and_object_fields() {
        let p = JsonValue::parse(r#"{"origin":"local","session":"main","pane_id":5}"#).unwrap();
        assert_eq!(parse_target(&p).unwrap(), ("local".into(), "main".into(), 5));

        let s = JsonValue::parse(r#"{"target":"daemon:build:work:9"}"#).unwrap();
        assert_eq!(parse_target(&s).unwrap(), ("daemon:build".into(), "work".into(), 9));
    }

    #[test]
    fn inspect_payload_redacts_password_locked_tail_and_omits_bundle() {
        let locked = BlockerSnapshot {
            origin: "local".into(),
            session: "main".into(),
            pane_id: 2,
            pane_key: "local:main:2".into(),
            coords: "D:(1,0,0,2)".into(),
            tool_id: None,
            binding_kind: "auto".into(),
            state: "blocked".to_string(),
            blocker_kind: BlockerKind::SudoPassword,
            password_locked: true,
            read_only: false,
            prompt_tail: vec!["[sudo] password for bill:".into()],
            prompt_hash: 1,
            parsed_choices: Vec::new(),
            blocked_since_ms: 1,
            snoozed_until_ms: None,
            advice: Vec::new(),
        };
        let out = inspect_payload(&locked, AdviceRecentContext::default());
        assert_eq!(
            out.get("prompt_tail").and_then(JsonValue::as_array).unwrap()[0].as_str(),
            Some("[redacted: !ECHO password prompt]")
        );
        assert!(matches!(out.get("advice_bundle"), Some(JsonValue::Null)));
    }
}
```

In `src/cli/director_cmd.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_director_advice_subcommands() {
        let env = CliEnv::default();
        let req = parse_director(
            &split_args(&["advice-request".into(), "local:main:4".into()]).unwrap(),
            &env,
        )
        .unwrap();
        assert_eq!(req.method, "director.advice.request");
        assert_eq!(req.params.get("target").and_then(JsonValue::as_str), Some("local:main:4"));

        let clr = parse_director(
            &split_args(&["advice-clear".into(), "local:main:4".into()]).unwrap(),
            &env,
        )
        .unwrap();
        assert_eq!(clr.method, "director.advice.clear");

        let set = parse_director(
            &split_args(&[
                "advice-set".into(),
                "local:main:4".into(),
                "--json".into(),
                r#"{"prompt_hash":7,"proposals":[]}"#.into(),
            ])
            .unwrap(),
            &env,
        )
        .unwrap();
        assert_eq!(set.method, "director.advice.set");
        assert_eq!(set.params.get("prompt_hash").and_then(JsonValue::as_usize), Some(7));
    }
}
```

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -q --lib api::rpc_director_advice::tests && cargo test -q --lib cli::director_cmd::tests`
Expected: FAIL (modules not found).

- [ ] **Step 3: Implement `rpc_director_advice.rs`, `mcp_director.rs`, `director_cmd.rs`, colon parser/executor, and thin wiring edits**

Create `src/api/rpc_director_advice.rs`:

```rust
//! JSON-RPC handlers for `director.advice.{set,clear,request}` and redacted `director.inspect` payloads.

use std::time::{SystemTime, UNIX_EPOCH};

use super::json::JsonValue;
use super::rpc::{AutomationControlPlane, SnapshotPolicy};
use crate::action::Action;
use crate::wm::director::advisor::{
    build_advice_bundle, redact_inspect_snapshot, validate_and_normalize_proposals,
    AdviceRecentContext,
};
use crate::wm::director::{AdviceProposal, BlockerSnapshot, DirectorOp, PaneTargetKey};

/// Parses either `{"target":"origin:session:pane_id"}` or `{"origin","session","pane_id"}`.
pub(super) fn parse_target(params: &JsonValue) -> Result<PaneTargetKey, String> {
    if let Some(raw) = params.get("target").and_then(JsonValue::as_str) {
        let mut parts = raw.rsplitn(3, ':');
        let pane_str = parts.next().ok_or("target must be origin:session:pane_id")?;
        let session = parts.next().ok_or("target must be origin:session:pane_id")?;
        let origin = parts.next().ok_or("target must be origin:session:pane_id")?;
        let pane_id = pane_str
            .parse::<usize>()
            .map_err(|_| format!("invalid pane_id in target '{raw}'"))?;
        return Ok((origin.to_string(), session.to_string(), pane_id));
    }
    let origin = params
        .get("origin")
        .and_then(JsonValue::as_str)
        .unwrap_or("local")
        .to_string();
    let session = params
        .get("session")
        .and_then(JsonValue::as_str)
        .ok_or("missing 'session' or 'target' parameter")?
        .to_string();
    let pane_id = params
        .get("pane_id")
        .and_then(JsonValue::as_usize)
        .ok_or("missing 'pane_id' or 'target' parameter")?;
    Ok((origin, session, pane_id))
}

/// Builds a redacted `director.inspect` JSON payload including `advice_bundle` (`null` on `!ECHO`).
pub(super) fn inspect_payload(snapshot: &BlockerSnapshot, ctx: AdviceRecentContext) -> JsonValue {
    let safe = redact_inspect_snapshot(snapshot);
    let bundle = build_advice_bundle(snapshot, ctx, Vec::new())
        .and_then(|b| serde_json::to_string(&b).ok())
        .and_then(|s| JsonValue::parse(&s))
        .unwrap_or(JsonValue::Null);
    let advice_json = serde_json::to_string(&safe.advice)
        .ok()
        .and_then(|s| JsonValue::parse(&s))
        .unwrap_or_else(|| JsonValue::Array(Vec::new()));
    JsonValue::obj([
        ("origin", JsonValue::String(safe.origin)),
        ("session", JsonValue::String(safe.session)),
        ("pane_id", JsonValue::Number(safe.pane_id as i64)),
        ("password_locked", JsonValue::Bool(safe.password_locked)),
        ("read_only", JsonValue::Bool(safe.read_only)),
        ("prompt_hash", JsonValue::Number(safe.prompt_hash as i64)),
        (
            "prompt_tail",
            JsonValue::Array(safe.prompt_tail.into_iter().map(JsonValue::String).collect()),
        ),
        ("advice", advice_json),
        ("advice_bundle", bundle),
    ])
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

impl AutomationControlPlane {
    /// `director.advice.set {target | origin/session/pane_id, prompt_hash, proposals}`.
    pub(super) fn rpc_director_advice_set(&mut self, params: &JsonValue) -> Result<JsonValue, String> {
        let target = parse_target(params)?;
        let prompt_hash = params
            .get("prompt_hash")
            .and_then(JsonValue::as_i64)
            .map(|n| n as u64)
            .ok_or("missing 'prompt_hash' parameter")?;
        let raw_proposals = params
            .get("proposals")
            .ok_or("missing 'proposals' array parameter")?
            .to_json_string();
        let parsed: Vec<AdviceProposal> = serde_json::from_str(&raw_proposals)
            .map_err(|e| format!("invalid 'proposals' schema: {e}"))?;
        let proposals = validate_and_normalize_proposals(parsed, "mcp:advisor", now_ms())?;
        let count = proposals.len();
        self.apply_with_policy(
            Action::Director(DirectorOp::SetAdvice {
                target: target.clone(),
                prompt_hash,
                proposals,
            }),
            SnapshotPolicy::Confined,
        )?;
        let stored = self
            .wm
            .director()
            .snapshot(&target)
            .is_some_and(|s| s.prompt_hash == prompt_hash && !s.password_locked && s.advice.len() == count);
        Ok(JsonValue::obj([
            ("status", JsonValue::String(if stored { "attached" } else { "ignored_stale_or_locked" }.to_string())),
            ("count", JsonValue::Number(if stored { count } else { 0 } as i64)),
        ]))
    }

    /// `director.advice.clear {target | origin/session/pane_id}`.
    pub(super) fn rpc_director_advice_clear(&mut self, params: &JsonValue) -> Result<JsonValue, String> {
        let target = parse_target(params)?;
        self.apply_with_policy(
            Action::Director(DirectorOp::ClearAdvice { target }),
            SnapshotPolicy::Confined,
        )?;
        Ok(JsonValue::obj([("status", JsonValue::String("cleared".to_string()))]))
    }

    /// `director.advice.request {target | origin/session/pane_id}`.
    pub(super) fn rpc_director_advice_request(&mut self, params: &JsonValue) -> Result<JsonValue, String> {
        let target = parse_target(params)?;
        let locked = self
            .wm
            .director()
            .snapshot(&target)
            .ok_or_else(|| format!("director target not found: {}:{}", target.1, target.2))?
            .password_locked;
        if locked {
            return Ok(JsonValue::obj([("status", JsonValue::String("skipped_echo_lock".to_string()))]));
        }
        self.apply_with_policy(
            Action::Director(DirectorOp::RequestAdvice { target: Some(target) }),
            SnapshotPolicy::Confined,
        )?;
        Ok(JsonValue::obj([("status", JsonValue::String("queued".to_string()))]))
    }
}
```

Create `src/api/mcp_director.rs`:

```rust
//! MCP action-to-RPC mapping helpers for `bilterm_director` advice actions (keeps `mcp.rs` lean).

use super::json::JsonValue;

/// Maps `bilterm_director` advice `action` arguments to their JSON-RPC method names.
pub(super) fn director_advice_method(args: &JsonValue) -> Option<&'static str> {
    match args.get("action").and_then(JsonValue::as_str)? {
        "advice_set" => Some("director.advice.set"),
        "advice_clear" => Some("director.advice.clear"),
        "advice_request" => Some("director.advice.request"),
        _ => None,
    }
}
```

Create `src/cli/director_cmd.rs`:

```rust
//! `bilterm director advice-set|advice-clear|advice-request` CLI subcommands (`UNI-R01`).

use std::io::Read;

use super::{base_params, split_args, str_val, CliEnv, Parsed, RpcCall};
use crate::api::JsonValue;

fn call(method: &str, params: JsonValue) -> RpcCall {
    RpcCall { method: method.to_string(), params, poll: None }
}

pub(super) fn parse_director(p: &Parsed, env: &CliEnv) -> Result<RpcCall, String> {
    let (sub, rest) = p.pos.split_first().ok_or("director needs a subcommand")?;
    let target = rest
        .first()
        .ok_or_else(|| format!("director {sub} needs a TARGET (origin:session:pane_id)"))?;
    match sub.as_str() {
        "advice-set" => {
            let raw = if p.has("stdin") {
                let mut s = String::new();
                std::io::stdin()
                    .read_to_string(&mut s)
                    .map_err(|e| format!("failed to read stdin: {e}"))?;
                s
            } else if let Some(j) = p.flag("json") {
                j.to_string()
            } else {
                return Err("director advice-set requires --stdin or --json <PAYLOAD>".to_string());
            };
            let JsonValue::Object(mut obj) =
                JsonValue::parse(&raw).ok_or("director advice-set payload must be a JSON object")?
            else {
                return Err("director advice-set payload must be a JSON object".to_string());
            };
            obj.insert("target".to_string(), str_val(target));
            if let Some(pane) = env.pane_id {
                obj.insert("from_pane".to_string(), JsonValue::Number(pane as i64));
            }
            Ok(call("director.advice.set", JsonValue::Object(obj)))
        }
        "advice-clear" => Ok(call("director.advice.clear", base_params(env, vec![("target", str_val(target))]))),
        "advice-request" => Ok(call("director.advice.request", base_params(env, vec![("target", str_val(target))]))),
        other => Err(format!("unknown director advice subcommand '{other}'")),
    }
}
```

Create `src/colon_command/parse_director.rs`:

```rust
//! Parser for `:director advice set|clear|request|accept|copy` (`UNI-R01`).

use crate::action::Action;
use crate::wm::director::{AdviceProposal, DirectorOp, PaneTargetKey};

fn parse_target_triple(raw: &str) -> Result<PaneTargetKey, String> {
    let mut parts = raw.rsplitn(3, ':');
    let pane_str = parts.next().ok_or("target must be origin:session:pane_id")?;
    let session = parts.next().ok_or("target must be origin:session:pane_id")?;
    let origin = parts.next().ok_or("target must be origin:session:pane_id")?;
    let pane_id = pane_str
        .parse::<usize>()
        .map_err(|_| format!("invalid pane_id in target '{raw}'"))?;
    Ok((origin.to_string(), session.to_string(), pane_id))
}

pub(super) fn parse_director_advice(args: &[&str]) -> Result<Action, String> {
    match args {
        ["accept"] => Ok(Action::Director(DirectorOp::AcceptTopAdvice)),
        ["copy"] => Ok(Action::Director(DirectorOp::CopyTopAdviceToReply)),
        ["clear", target] => Ok(Action::Director(DirectorOp::ClearAdvice {
            target: parse_target_triple(target)?,
        })),
        ["request"] => Ok(Action::Director(DirectorOp::RequestAdvice { target: None })),
        ["request", target] => Ok(Action::Director(DirectorOp::RequestAdvice {
            target: Some(parse_target_triple(target)?),
        })),
        ["set", target, hash_str, json_rest @ ..] if !json_rest.is_empty() => {
            let prompt_hash = hash_str
                .parse::<u64>()
                .map_err(|_| format!("invalid prompt_hash '{hash_str}'"))?;
            let joined = json_rest.join(" ");
            let proposals: Vec<AdviceProposal> = serde_json::from_str(&joined)
                .map_err(|e| format!("invalid proposals JSON: {e}"))?;
            Ok(Action::Director(DirectorOp::SetAdvice {
                target: parse_target_triple(target)?,
                prompt_hash,
                proposals,
            }))
        }
        _ => Err("usage: :director advice set <target> <hash> <json> | clear <target> | request [target] | accept | copy".to_string()),
    }
}
```

Create `src/colon_command/execute_director.rs`:

```rust
//! Execution shim forwarding `:director advice ...` through `WindowManager::apply`.

use crate::action::Action;
use crate::wm::WindowManager;

pub(super) fn execute_director_advice(wm: &mut WindowManager, action: Action) -> Result<(), String> {
    wm.apply(action).map(|_| ()).map_err(|e| e.to_string())
}
```

Wire the thin entries:
- `src/api/mod.rs`: add `mod rpc_director_advice;` and `mod mcp_director;`.
- `src/api/rpc.rs`: append `"director.advice.set", "director.advice.clear", "director.advice.request",` to `RPC_METHODS`.
- `src/api/rpc_dispatch.rs` (just above line 620 `_ => Err(format!("Method not found: {method}"))`):
  ```rust
            "director.advice.set" => self.rpc_director_advice_set(params),
            "director.advice.clear" => self.rpc_director_advice_clear(params),
            "director.advice.request" => self.rpc_director_advice_request(params),
  ```
- `src/api/http_web.rs` (inside `match (method, segs.as_slice())` near line 102):
  ```rust
        ("POST", ["director", "advice"]) => match std::str::from_utf8(body).ok().and_then(JsonValue::parse) {
            Some(params) => rpc(tx, "director.advice.set", params).await,
            None => Err("advice body must be a JSON object".to_string()),
        },
        ("DELETE", ["director", "advice"]) => match std::str::from_utf8(body).ok().and_then(JsonValue::parse) {
            Some(params) => rpc(tx, "director.advice.clear", params).await,
            None => Err("advice body must be a JSON object".to_string()),
        },
        ("POST", ["director", "advice", "request"]) => match std::str::from_utf8(body).ok().and_then(JsonValue::parse) {
            Some(params) => rpc(tx, "director.advice.request", params).await,
            None => Err("advice request body must be a JSON object".to_string()),
        },
        (_, ["director", "advice", ..]) => return (405, error_body("method not allowed").1),
  ```
- `src/api/mcp.rs`: in the `bilterm_director` arm, fall back to `super::mcp_director::director_advice_method(&args)`.
- `src/cli/mod.rs`: ensure `"director"` is in `CLI_COMMANDS`, add `"json"` to `VALUE_FLAGS`, `"stdin"` to `BOOL_FLAGS`, and add `mod director_cmd;` routing `"director"` to `director_cmd::parse_director`.
- `src/colon_command/mod.rs`: add `mod parse_director; mod execute_director;` and route `:director advice ...` through `parse_director_advice` / `execute_director_advice`.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test -q --lib api::rpc_director_advice::tests && cargo test -q --lib cli::director_cmd::tests && ./scripts/verify.sh --only t:api_conformance`
Expected: PASS (drift check confirms `RPC_METHODS` matches `dispatch_method`).

- [ ] **Step 5: Commit**

```bash
git add src/api/mod.rs src/api/rpc_director_advice.rs src/api/rpc.rs src/api/rpc_dispatch.rs src/api/http_web.rs src/api/mcp_director.rs src/api/mcp.rs src/cli/director_cmd.rs src/cli/mod.rs src/colon_command/parse_director.rs src/colon_command/execute_director.rs src/colon_command/mod.rs
git commit -m "feat(director): expose advice set/clear/request across RPC, HTTP, MCP, CLI, and colon"
```

---

### Task 7: Unblock Console Advice Card UI & `a` / `A` / `g` Keybindings

**Files:**
- Create: `src/ui/director_console_advice.rs`
- Modify: `src/ui/director_console.rs` (call `render_advice_badge` on left queue rows and `render_advice_card` on right detail pane)
- Create: `src/input/director_console_keys.rs`
- Modify: `src/input/keymap_tables.rs` (add `DIRECTOR_ADVICE_BINDINGS` table and lookup preserving `SHIFT` for `'a'` vs `'A'`)

**Interfaces:**
- Consumes:
  - `crate::wm::director::advisor::{can_auto_accept, top_proposal}` (Task 3)
  - `crate::wm::director::{AdviceProposal, BlockerSnapshot, DirectorOp, RiskClass}` (Spec 1 / Task 3)
  - `crate::ui::theme::ThemePalette`
- Produces:
  - `pub fn advice_badge(snapshot: &BlockerSnapshot) -> &'static str`
  - `pub fn risk_badge(risk: &RiskClass) -> &'static str`
  - `pub fn render_advice_card(snapshot: &BlockerSnapshot, area: Rect, buf: &mut Buffer, palette: &ThemePalette)`
  - `DIRECTOR_ADVICE_BINDINGS` & `pub fn director_advice_key_action(key: KeyEvent) -> Option<Action>`

- [ ] **Step 1: Write failing unit tests in `src/ui/director_console_advice.rs` and `src/input/director_console_keys.rs`**

In `src/ui/director_console_advice.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::theme::ThemePreset;
    use crate::wm::director::{AdviceAction, BlockerKind};
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    fn snap_with(risk: RiskClass, locked: bool, read_only: bool) -> BlockerSnapshot {
        BlockerSnapshot {
            origin: "local".into(),
            session: "s1".into(),
            pane_id: 1,
            pane_key: "local:s1:1".into(),
            coords: "D:(1,0,0,1)".into(),
            tool_id: Some("claude".into()),
            binding_kind: "auto".into(),
            state: "blocked".to_string(),
            blocker_kind: BlockerKind::ToolApproval,
            password_locked: locked,
            read_only,
            prompt_tail: vec!["Allow?".into()],
            prompt_hash: 1,
            parsed_choices: Vec::new(),
            blocked_since_ms: 0,
            snoozed_until_ms: None,
            advice: vec![AdviceProposal {
                id: "p1".into(),
                rank: 1,
                action: AdviceAction::SendChoice("1".into()),
                payload: "1".into(),
                confidence: 0.92,
                risk_class: risk,
                rationale: "Matches approved read".into(),
                source: "mcp:claude".into(),
                created_at_ms: 0,
            }],
        }
    }

    #[test]
    fn badge_and_card_reflect_risk_and_lock_state() {
        assert_eq!(advice_badge(&snap_with(RiskClass::SafeRead, false, false)), "[★]");
        assert_eq!(advice_badge(&snap_with(RiskClass::Destructive, false, false)), "[!]");
        assert_eq!(advice_badge(&snap_with(RiskClass::SafeRead, true, false)), "[!]");
        assert_eq!(advice_badge(&snap_with(RiskClass::SafeRead, false, true)), "[!]");

        let backend = TestBackend::new(60, 5);
        let mut terminal = Terminal::new(backend).unwrap();
        let pal = ThemePreset::TurboBlue.palette();
        let snap = snap_with(RiskClass::SafeRead, false, false);
        terminal
            .draw(|f| render_advice_card(&snap, f.area(), f.buffer_mut(), &pal))
            .unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(text.contains("SAFE"));
        assert!(text.contains("92%"));
        assert!(text.contains("Matches approved read"));
        assert!(text.contains("[a] Accept"));
    }
}
```

In `src/input/director_console_keys.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    #[test]
    fn distinguishes_lowercase_a_uppercase_a_and_g() {
        assert_eq!(
            handle_director_advice_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE)),
            Some(Action::Director(DirectorOp::AcceptTopAdvice))
        );
        assert_eq!(
            handle_director_advice_key(KeyEvent::new(KeyCode::Char('A'), KeyModifiers::SHIFT)),
            Some(Action::Director(DirectorOp::CopyTopAdviceToReply))
        );
        assert_eq!(
            handle_director_advice_key(KeyEvent::new(KeyCode::Char('A'), KeyModifiers::NONE)),
            Some(Action::Director(DirectorOp::CopyTopAdviceToReply))
        );
        assert_eq!(
            handle_director_advice_key(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE)),
            Some(Action::Director(DirectorOp::RequestAdvice { target: None }))
        );
    }
}
```

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -q --lib ui::director_console_advice::tests && cargo test -q --lib input::director_console_keys::tests`
Expected: FAIL (modules not found).

- [ ] **Step 3: Implement `src/ui/director_console_advice.rs`, `src/input/director_console_keys.rs`, and hook into `director_console.rs` and `keymap_tables.rs`**

Create `src/ui/director_console_advice.rs`:

```rust
//! Advice card & left-pane badge renderer for Spec 1's Central Unblock Console (Spec 3).

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph, Widget, Wrap};

use crate::ui::theme::ThemePalette;
use crate::wm::director::advisor::{can_auto_accept, top_proposal};
use crate::wm::director::{BlockerSnapshot, RiskClass};

/// Compact queue-row badge: `"[★]"` when a safe auto-acceptable proposal is attached, `"[!]"` on warning, `""` if none.
pub fn advice_badge(snapshot: &BlockerSnapshot) -> &'static str {
    let Some(prop) = top_proposal(snapshot) else {
        return "";
    };
    if can_auto_accept(snapshot, prop) {
        "[★]"
    } else {
        "[!]"
    }
}

/// Short uppercase risk badge shown in the advice card header.
pub fn risk_badge(risk: &RiskClass) -> &'static str {
    match risk {
        RiskClass::SafeRead => "SAFE",
        RiskClass::WorkspaceWrite => "WRITE",
        RiskClass::Destructive => "DESTR!",
        RiskClass::Unknown => "UNKN",
    }
}

/// Renders the primary `AdviceProposal` card inside `area` on the console right pane.
pub fn render_advice_card(
    snapshot: &BlockerSnapshot,
    area: Rect,
    buf: &mut Buffer,
    palette: &ThemePalette,
) {
    if area.height < 3 || area.width < 12 {
        return;
    }
    let Some(prop) = top_proposal(snapshot) else {
        Paragraph::new(Line::from("No advice attached — press [g] to request"))
            .block(Block::default().borders(Borders::ALL).title(" Advisor "))
            .render(area, buf);
        return;
    };
    let auto_ok = can_auto_accept(snapshot, prop);
    let pct = (prop.confidence.clamp(0.0, 1.0) * 100.0).round() as u8;
    let action_hint = if auto_ok {
        "[a] Accept  [A] Edit  [g] Re-ask"
    } else {
        "[a] Review in reply  [A] Edit  [g] Re-ask"
    };
    let header = Line::from(vec![
        Span::styled(
            format!("#{} {} {}%", prop.rank, risk_badge(&prop.risk_class), pct),
            Style::default().fg(palette.title_fg).add_modifier(Modifier::BOLD),
        ),
        Span::raw(format!("  {}", prop.source)),
    ]);
    let body = Line::from(prop.rationale.as_str());
    let footer = Line::from(action_hint);
    Paragraph::new(vec![header, body, footer])
        .wrap(Wrap { trim: true })
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(if auto_ok { " Advisor [★] " } else { " Advisor [!] " })
                .border_style(Style::default().fg(palette.active_border_fg)),
        )
        .render(area, buf);
}
```

In `src/input/keymap_tables.rs`, append:

```rust
/// Declarative advice key table for Spec 1's Unblock Console (`a` accept, `A` edit, `g` re-request).
/// Unlike `tmux_manager_key_action`, preserves case/`SHIFT` so `'a'` and `'A'` never collide.
pub const DIRECTOR_ADVICE_BINDINGS: &[(KeyModifiers, KeyCode, Action)] = &[
    (KeyModifiers::NONE, KeyCode::Char('a'), Action::Director(crate::wm::director::DirectorOp::AcceptTopAdvice)),
    (KeyModifiers::SHIFT, KeyCode::Char('A'), Action::Director(crate::wm::director::DirectorOp::CopyTopAdviceToReply)),
    (KeyModifiers::NONE, KeyCode::Char('A'), Action::Director(crate::wm::director::DirectorOp::CopyTopAdviceToReply)),
    (KeyModifiers::NONE, KeyCode::Char('g'), Action::Director(crate::wm::director::DirectorOp::RequestAdvice { target: None })),
];

pub fn director_advice_key_action(key: KeyEvent) -> Option<Action> {
    DIRECTOR_ADVICE_BINDINGS
        .iter()
        .find(|(m, c, _)| *m == key.modifiers && *c == key.code)
        .map(|(_, _, action)| action.clone())
}
```

Create `src/input/director_console_keys.rs`:

```rust
//! Key helper forwarding Unblock Console advice keys (`a`, `A`, `g`) via `keymap_tables`.

use crossterm::event::KeyEvent;

use crate::action::Action;

pub fn handle_director_advice_key(key: KeyEvent) -> Option<Action> {
    super::keymap_tables::director_advice_key_action(key)
}
```

In `src/ui/director_console.rs`:
- Append `crate::ui::director_console_advice::advice_badge(snap)` to each left-pane queue item.
- Carve a 5-row bottom band in the right pane above the reply bar for `crate::ui::director_console_advice::render_advice_card(snap, card_area, buf, palette)`.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test -q --lib ui::director_console_advice::tests && cargo test -q --lib input::director_console_keys::tests`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/ui/director_console_advice.rs src/ui/director_console.rs src/input/director_console_keys.rs src/input/keymap_tables.rs
git commit -m "feat(ui): render advisor proposal cards and bind a/A/g keys in Unblock Console"
```

---

### Task 8: Runtime Worker Pump, `action_tests` Coverage & `tests/director_advisor_surfaces.rs` Integration Suite

**Files:**
- Modify: `src/api/host_tick.rs` (hold optional `advisor_worker: Option<AdvisorWorker>` on host tick state, call `pump_advisor_requests` and `drain_advisor_outcomes` each tick)
- Modify: `src/action_tests.rs` (add sample `Action::Director(DirectorOp::...)` arms in `every_action_is_reachable_from_keymap_colon_or_rpc`)
- Create: `tests/director_advisor_surfaces.rs`

**Interfaces:**
- Consumes: Tasks 1–7 end-to-end
- Produces:
  - End-to-end verified `UNI-R01` advice parity across RPC, HTTP, MCP, CLI, colon, keybindings (`a`/`A`/`g`), stale-hash invalidation, `!ECHO` exclusion, secret redaction, `config_write_denied`, and mock `advisor_cmd` stdin/stdout + timeout PGID kill.

- [ ] **Step 1: Write `tests/director_advisor_surfaces.rs`**

```rust
//! Integration parity & safety tests for Spec 3 (Pluggable Advisor Agent).

use std::time::Duration;

use bilterm::action::Action;
use bilterm::api::{AutomationControlPlane, AutomationEvent, JsonValue};
use bilterm::config::BiltermConfig;
use bilterm::pane::redact::scrub_lines;
use bilterm::wm::director::advisor::{
    build_advice_bundle, can_auto_accept, redact_inspect_snapshot, AdviceRecentContext,
};
use bilterm::wm::director::advisor_worker::run_advisor_cmd;
use bilterm::wm::director::{AdviceAction, AdviceProposal, BlockerKind, BlockerSnapshot, RiskClass};
use bilterm::wm::WindowManager;

fn make_blocker(pane_id: usize, hash: u64, locked: bool, read_only: bool) -> BlockerSnapshot {
    BlockerSnapshot {
        origin: "local".into(),
        session: "main".into(),
        pane_id,
        pane_key: format!("local:main:{pane_id}"),
        coords: format!("D:(1,0,0,{pane_id})"),
        tool_id: Some("claude".into()),
        binding_kind: "auto".into(),
        state: "blocked".to_string(),
        blocker_kind: BlockerKind::ToolApproval,
        password_locked: locked,
        read_only,
        prompt_tail: vec![
            "Run tool?".into(),
            "PASSWORD=topsecret".into(),
            "1. Allow once".into(),
        ],
        prompt_hash: hash,
        parsed_choices: Vec::new(),
        blocked_since_ms: 100,
        snoozed_until_ms: None,
        advice: Vec::new(),
    }
}

#[test]
fn director_config_is_not_api_writable_and_validates() {
    let mut wm = WindowManager::new_headless(24, 80);
    wm.config_mut().api.allow_config_write = true;
    assert!(wm
        .config_write_denied(&Action::ConfigSet("director.advisor_cmd".into(), "[\"sh\"]".into()))
        .is_some());
    assert!(BiltermConfig::from_toml_str("[director]\nmax_concurrent_advisor = 2\n")
        .unwrap()
        .director
        .validate()
        .is_ok());
}

#[test]
fn stale_hash_and_echo_lock_enforced_across_rpc_and_mcp() {
    let mut plane = AutomationControlPlane::new_headless(24, 80);
    let target = ("local".to_string(), "main".to_string(), 1usize);
    plane.wm.director_mut().upsert_snapshot(make_blocker(1, 500, false, false));

    let set_params = JsonValue::parse(
        r#"{"target":"local:main:1","prompt_hash":999,"proposals":[{"id":"p1","rank":1,"action":{"send_choice":"1"},"payload":"1","confidence":0.8,"risk_class":"safe_read","rationale":"stale","source":"mcp:test","created_at_ms":10}]}"#,
    )
    .unwrap();
    let stale_res = plane.dispatch_method("director.advice.set", &set_params).unwrap();
    assert_eq!(stale_res.get("status").and_then(JsonValue::as_str), Some("ignored_stale_or_locked"));
    assert!(plane.wm.director().snapshot(&target).unwrap().advice.is_empty());

    let fresh_params = JsonValue::parse(
        r#"{"target":"local:main:1","prompt_hash":500,"proposals":[{"id":"p1","rank":1,"action":{"send_choice":"1"},"payload":"1","confidence":0.95,"risk_class":"safe_read","rationale":"ok","source":"mcp:test","created_at_ms":10}]}"#,
    )
    .unwrap();
    let ok_res = plane.dispatch_method("director.advice.set", &fresh_params).unwrap();
    assert_eq!(ok_res.get("status").and_then(JsonValue::as_str), Some("attached"));
    assert_eq!(plane.wm.director().snapshot(&target).unwrap().advice.len(), 1);

    let mcp_req = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"bilterm_director","arguments":{"action":"advice_clear","target":"local:main:1"}}}"#;
    let resp = plane.handle_mcp_line(mcp_req).unwrap();
    assert!(resp.contains("cleared"), "unexpected MCP reply: {resp}");
    assert!(plane.wm.director().snapshot(&target).unwrap().advice.is_empty());

    // !ECHO lock exclusion
    let locked_snap = make_blocker(2, 600, true, false);
    assert!(build_advice_bundle(&locked_snap, AdviceRecentContext::default(), Vec::new()).is_none());
    assert_eq!(redact_inspect_snapshot(&locked_snap).prompt_tail, vec!["[redacted: !ECHO password prompt]"]);
    plane.wm.director_mut().upsert_snapshot(locked_snap);
    let req_res = plane
        .dispatch_method("director.advice.request", &JsonValue::parse(r#"{"target":"local:main:2"}"#).unwrap())
        .unwrap();
    assert_eq!(req_res.get("status").and_then(JsonValue::as_str), Some("skipped_echo_lock"));

    // Scrubbing & destructive gate
    let scrubbed = scrub_lines(&["ok".into(), "PASSWORD=secret".into()]);
    assert_eq!(scrubbed, vec!["ok", "[redacted]"]);
    let destr = AdviceProposal {
        id: "d1".into(),
        rank: 1,
        action: AdviceAction::SendText("rm -rf /tmp/x".into()),
        payload: "rm -rf /tmp/x".into(),
        confidence: 0.9,
        risk_class: RiskClass::Destructive,
        rationale: "deletes files".into(),
        source: "mcp:test".into(),
        created_at_ms: 1,
    };
    assert!(!can_auto_accept(&make_blocker(1, 500, false, false), &destr));

    // AutomationEvent JSON contract
    let ev = AutomationEvent::DirectorBlockerDetected {
        origin: "local".into(),
        session: "main".into(),
        pane_id: 1,
        tool_id: Some("claude".into()),
        blocker_kind: "ToolApproval".into(),
    };
    assert_eq!(ev.to_json().get("type").and_then(JsonValue::as_str), Some("director_blocker_detected"));
}

#[cfg(unix)]
#[tokio::test]
async fn advisor_cmd_receives_redacted_stdin_and_timeout_kills_process() {
    let snap = make_blocker(3, 888, false, false);
    let bundle = build_advice_bundle(&snap, AdviceRecentContext::default(), Vec::new()).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let captured = dir.path().join("bundle.json");
    let script = format!(
        "cat > '{}' && printf '%s' '{{\"proposals\":[]}}'",
        captured.display()
    );
    let cmd = vec!["sh".into(), "-c".into(), script];
    let res = run_advisor_cmd(&cmd, &bundle, Duration::from_secs(5), "cmd:sh").await.unwrap();
    assert!(res.is_empty());
    let body = std::fs::read_to_string(&captured).unwrap();
    assert!(!body.contains("topsecret"));
    assert!(body.contains("[redacted]"));

    let slow = vec!["sh".into(), "-c".into(), "sleep 30".into()];
    let err = run_advisor_cmd(&slow, &bundle, Duration::from_millis(200), "cmd:slow")
        .await
        .unwrap_err();
    assert!(err.contains("timed out"));
}
```

- [ ] **Step 2: Run integration test to confirm initial compile/failures (wire `host_tick.rs` & `action_tests.rs`)**

Run: `cargo test -q --test director_advisor_surfaces`
Expected: FAIL before `host_tick.rs` pump and `action_tests.rs` samples are added (or FAIL on compile if Spec 1 prerequisites are not yet merged).

- [ ] **Step 3: Wire `src/api/host_tick.rs` worker pump and add `Action::Director` advice samples in `src/action_tests.rs`**

In `src/api/host_tick.rs`, store `advisor_worker: Option<crate::wm::director::advisor_worker::AdvisorWorker>` initialized via `AdvisorWorker::spawn(&plane.wm.config().director)` and on each host tick run:

```rust
if let Some(worker) = self.advisor_worker.as_mut() {
    crate::wm::director::advisor_worker::pump_advisor_requests(&mut plane.wm, worker);
    crate::wm::director::advisor_worker::drain_advisor_outcomes(&mut plane.wm, worker);
}
```

In `src/action_tests.rs::every_action_is_reachable_from_keymap_colon_or_rpc`, append samples for:
- `Action::Director(DirectorOp::SetAdvice { target: ("local".into(), "main".into(), 1), prompt_hash: 1, proposals: Vec::new() })`
- `Action::Director(DirectorOp::ClearAdvice { target: ("local".into(), "main".into(), 1) })`
- `Action::Director(DirectorOp::RequestAdvice { target: None })`
- `Action::Director(DirectorOp::AcceptTopAdvice)`
- `Action::Director(DirectorOp::CopyTopAdviceToReply)`

- [ ] **Step 4: Run targeted verification gates**

Run: `./scripts/verify.sh --only clippy unit t:api_conformance t:director_advisor_surfaces`
Expected: `PASS 4/4 ...`

Run: `cargo test -q --lib action_tests::every_action_is_reachable_from_keymap_colon_or_rpc`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/api/host_tick.rs src/action_tests.rs tests/director_advisor_surfaces.rs
git commit -m "test(director): wire advisor worker tick and add UNI-R01 advice parity suite"
```

---

## Self-Review Checklist

- **Spec coverage:**
  - `AdviceBundle` builder & secret redactor (`src/wm/director/advisor.rs`, `src/pane/redact.rs`): Tasks 2–3.
  - `director.advice.{set,clear,request}` RPC/HTTP/MCP/CLI/colon surfaces + `Action::Director(DirectorOp::...)`: Tasks 3, 6.
  - `AutomationEvent::DirectorBlockerDetected` emitted to `events.poll` / SSE: Task 4.
  - `[director] advisor_cmd` headless worker (config-only, non-API-writable, `max_concurrent_advisor = 2`, `advisor_debounce_ms = 800`, `advisor_timeout_secs = 20`, stdin-only JSON, strict `{ "proposals": [...] }` parsing, Unix `process_group(0)` + `SIGKILL` on timeout): Tasks 1, 5, 8.
  - `!ECHO` (`password_locked`) exclusion from `AdviceBundle`, `advisor_cmd`, and `director.inspect` tail redaction: Tasks 3, 5, 6, 8.
  - Stale-hash (`prompt_hash`) proposal invalidation: Tasks 3, 8.
  - Unblock Console card UI & `a` / `A` / `g` keys with destructive/`!ECHO`/read-only safety check: Task 7.
  - Required tests (stale-hash, `!ECHO` exclusion, `redact.rs` scrubbing, mock `advisor_cmd` JSON + timeout kill, MCP/RPC parity): Task 8.
- **Placeholder scan:** Zero TODO/TBD/"similar to Task N" placeholders; every task contains runnable code blocks, verification commands, and commit commands.
- **Type consistency:** `DirectorConfig`, `scrub_lines`/`scrub_text`, `AdviceBundle`, `AdviceTarget`, `AdviceRecentContext`, `AdvicePrecedent`, `validate_and_normalize_proposals`, `parse_advisor_response`, `can_auto_accept`, `top_proposal`, `DirectorOp` advice variants, `AdvisorWorker`, `run_advisor_cmd`, `AutomationEvent::DirectorBlockerDetected`, and `RPC_METHODS` match identically across Tasks 1–8.
