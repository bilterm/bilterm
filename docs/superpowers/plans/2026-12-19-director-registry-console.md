# Central Tool Registry, Blocker Inspector & Unblock Console Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build Bilterm's unified runtime/config `ToolRegistry`, incremental active+parked+federated `BlockerSnapshot` scanner (`DirectorState`), and split-pane `Modal::DirectorConsole` unblock console with full `UNI-R01` parity across keybindings, `:colon`, palette/menu, JSON-RPC, HTTP REST, MCP, and CLI.

**Architecture:** `DirectorState` (stored privately on `WindowManager` under `ARCH-R02`) owns both `ToolRegistry` and the cached `BTreeMap<PaneTargetKey, BlockerSnapshot>` plus federated `DaemonHealth` state and console UI state, keeping `src/wm/mod.rs` additions at exactly 5 lines. `ApprovalRule` matching uses a zero-dependency linear-time `PatternMatcher` (`Contains`, `Prefix`, `Suffix`, `ChoiceMenu`, `Wildcard`) because `Cargo.toml` has no `regex` crate. All mutations lower to `Action::ToolRegistry(ToolRegistryOp)` and `Action::Director(DirectorOp)` through `WindowManager::apply`.

**Tech Stack:** Rust 1.88+ (Edition 2024), `ratatui 0.30.0`, `crossterm 0.29.0`, `tokio 1.44.0`, `serde 1.0`, `serde_json 1.0`, `toml 0.8`, `crate::secure_fs`, `crate::pane::redact`, `crate::wm::prompt_queue::strip_ansi`, `scripts/verify.sh`.

## Global Constraints

- **Zero new dependencies:** `Cargo.toml` has NO `regex` crate; `ApprovalRule` uses a linear-time `PatternMatcher` (`Contains`, `Prefix`, `Suffix`, `ChoiceMenu`, `Wildcard`) in `src/wm/tool_registry/matcher.rs`.
- **Module size ceilings (`ARCH-R04`):** New files stay well under 600 lines. Current verified sizes:
  - `src/wm/mod.rs`: `1151` lines (hard backstop `1200`) — **add `<= 5` lines**.
  - `src/ui/mod.rs`: `1048` lines — **add `<= 4` lines**.
  - `src/input/mod.rs`: `998` lines — **add `<= 4` lines**.
- **Shared type names (consumed by Specs 2–4):**
  - `src/wm/tool_registry/`: `ToolKind`, `ApprovalRule`, `PromptChoiceTemplate`, `ToolDescriptor`, `PaneToolBinding`, `ToolRegistry`
  - `src/wm/director/`: `BlockerKind`, `PromptChoice`, `PaneTargetKey`, `BlockerSnapshot`, `DaemonHealth`, `AdviceAction`, `RiskClass`, `AdviceProposal`, `DirectorState`
  - `src/action.rs`: `Action::ToolRegistry(ToolRegistryOp)`, `Action::Director(DirectorOp)`
- **Backward compatibility:** Preserve `AgentsSection` (`[agents.<name>]` in `src/config/agents.rs:218`) and all 15 existing `AGENTS` entries in `src/wm/agent_registry.rs:56-72` untouched (so `agent_registry::tests::table_is_consistent` stays green, including `"grok-build"` inside `AGENTS["grok"].names`). Add `[tools.<name>]` (`ToolsSection`) and `[director]` (`DirectorConfig`) alongside `[agents]` on `BiltermConfig` (`src/config/mod.rs:44`); `ToolRegistry` adds `grok-build` as its own preset and checks `grok-build` before `grok`.
- **Keybinding collision fix (verified):** `Ctrl+X u` is **already bound** to `Action::RemoteLink(RemoteLinkOp::Prefill)` (`src/input/keymap_tables.rs:45`), and `Ctrl+Alt+U` is already bound to `Action::WebOpenExternal` (`src/input/keymap_tables.rs:270`). Every ASCII letter in `DEFAULT_LEADER_BINDINGS` is already taken. Bind `Modal::DirectorConsole` toggle to **`Ctrl+X Home`** (`KeyCode::Home` is free in `DEFAULT_LEADER_BINDINGS`) without breaking `RemoteLinkOp::Prefill`.
- **Security (`SEC-R01..04`):**
  - Validate `tool_id` and daemon peer names with `crate::secure_fs::validate_safe_name`.
  - Cap `approval_rules` (`MAX_APPROVAL_RULES = 16`, `MAX_PATTERN_CHARS = 128`, `MAX_CHOICES_PER_RULE = 9`, `MAX_WILDCARDS = 4`).
  - Persist runtime registry JSON via `crate::secure_fs::private_dir_in` (`0700`) and `crate::secure_fs::write_private_file` (`0600` atomic temp+rename).
  - Scrub `prompt_tail` lines via `crate::wm::prompt_queue::strip_ansi` and `crate::pane::redact::classify` (replace any `Exclusion::Secret` line with `"[redacted]"`). Cap at `40` non-empty rows and `8192` bytes.
  - Refuse batch unblock and blind `y`/`n`/`1..9` shortcuts on `password_locked` (`!ECHO`) and `read_only` (`PROT`) panes unless explicit foreground reply flag is set (never allowed in batch unblock).
  - Add `"director.unblock"` and `"director.batch_unblock"` to `PTY_REQUIRED_METHODS` in `src/api/rpc_dispatch.rs:19` so `no_host_ptys` daemons refuse with `no_host_ptys`.
- **State encapsulation (`ARCH-R02`):** `Modal::DirectorConsole` is mutually exclusive with all other `Modal` variants; `director` field on `WindowManager` stays private.
- **Verification discipline:** Use `scripts/verify.sh --only <stage>` during development and `scripts/verify.sh` / `scripts/ci-local.sh --quick` at the end.

## Parallel Execution Map

| Wave | Tasks | Parallel? | Disjoint File Sets | Dependency |
|------|-------|-----------|-------------------|------------|
| **Wave 1** | Task 1 (`tool_registry`), Task 2 (`director` core + scanner), Task 3 (`director/federation`) | Yes (3 subagents) | T1: `src/config/tools.rs`, `src/wm/tool_registry/{mod,types,matcher,presets,persist}.rs`<br>T2: `src/config/director.rs`, `src/wm/director/{mod,types,scanner}.rs`<br>T3: `src/wm/director/federation.rs` | None (T2 declares `pub mod federation;` stub or T3 exports standalone functions wired in T4; keep exact module interface below) |
| **Wave 2** | Task 4 (config root, `Action`, `WindowManager` wiring, `Op` executors) | No (1 integration task) | `src/config/mod.rs`, `src/action.rs`, `src/wm/tool_registry/op.rs`, `src/wm/director/op.rs`, `src/wm/mod.rs`, `src/wm/agent_state.rs`, `src/wm/pty_drain.rs`, `src/wm/z_stack.rs`, `src/wm/overlays.rs`, `src/wm/director/apply.rs` | Needs Wave 1 |
| **Wave 3** | Task 5 (TUI + input + keymap + menu), Task 6 (`:colon` + completion), Task 7 (RPC + HTTP + MCP + CLI) | Yes (3 subagents) | T5: `src/ui/director_console.rs`, `src/ui/mod.rs`, `src/input/director_console.rs`, `src/input/mod.rs`, `src/input/modal_palette.rs`, `src/input/mouse_wm.rs`, `src/input/keymap_tables.rs`, `src/ui/menu_model.rs`<br>T6: `src/colon_command/{parse_director,execute_director,mod,parse,execute_wm}.rs`, `src/pane/completion.rs`<br>T7: `src/api/{rpc_director,rpc,rpc_dispatch,mod,http_web,mcp}.rs`, `src/cli/{director_cmd,mod}.rs` | Needs Wave 2 |
| **Wave 4** | Task 8 (Parity tests + E2E integration suite + final gate) | No (1 verification task) | `src/action_tests.rs`, `tests/director_surfaces.rs` | Needs Wave 3 |

*Wave 1 Note:* Task 1 creates `src/wm/tool_registry/mod.rs` without `op.rs`; Task 2 creates `src/wm/director/mod.rs` without `op.rs` / `apply.rs` / `federation.rs`; Task 3 creates `src/wm/director/federation.rs` as a self-contained module using `crate::wm::director::types::*` (imported after Wave 1 merge in Task 4 when `src/wm/director/mod.rs` adds `pub mod federation; pub mod op; mod apply;`). Wait — if running Task 1/2/3 concurrently in one branch with `cargo test`, Tasks 2 and 3 reference `types.rs` / `ToolRegistry`; either run Task 1 -> (Task 2 || Task 3) or let Wave 1 create the files and compile-verify each module as Task 4 integrates `mod.rs`. Best reliable order inside Wave 1 when running parallel worktrees:
- **Wave 1a (parallel):** Task 1 (`tool_registry` + `config/tools.rs`) and Task 2 (`director/types.rs` + `config/director.rs`).
- **Wave 1b (parallel, compiles cleanly against 1a):** `director/scanner.rs` (part of Task 2) and `director/federation.rs` (Task 3).
The exact `Interfaces` block on each task makes both execution schedules work cleanly.

---

### Task 1: `ToolRegistry`, `ToolsSection`, Linear-Time `PatternMatcher`, Built-in Presets & `0600` Persistence

**Files:**
- Create: `src/config/tools.rs`
- Create: `src/wm/tool_registry/types.rs`
- Create: `src/wm/tool_registry/matcher.rs`
- Create: `src/wm/tool_registry/presets.rs`
- Create: `src/wm/tool_registry/persist.rs`
- Create: `src/wm/tool_registry/mod.rs`

**Interfaces:**
- Consumes: `crate::config::agents::{AgentProfile, AgentsSection}`, `crate::secure_fs::{validate_safe_name, private_dir_in, write_private_file}`
- Produces:
  - `src/config/tools.rs`: `pub struct ToolConfigEntry`, `pub struct ApprovalRuleConfig`, `pub struct ChoiceTemplateConfig`, `pub struct ToolsSection(pub BTreeMap<String, ToolConfigEntry>)` (with `is_empty(&self) -> bool`, `Deref`/`DerefMut`)
  - `src/wm/tool_registry/types.rs`:
    - `pub enum ToolKind { Agent, Build, Server, Custom }`
    - `pub enum BlockerKind { SudoPassword, McpPermission, FileWrite, ToolApproval, YesNo, Custom(String), Stall }`
    - `pub enum RiskClass { SafeRead, WorkspaceWrite, ShellExec, Destructive, SecretInput }`
    - `pub struct PromptChoiceTemplate { pub key: String, pub label: String, pub risk: RiskClass }`
    - `pub struct ApprovalRule { pub id: String, pub blocker_kind: BlockerKind, pub line_pattern: String, pub choices: Vec<PromptChoiceTemplate>, pub allow_free_text: bool }`
    - `pub struct ToolDescriptor { pub id: String, pub label: String, pub kind: ToolKind, pub match_argv: Vec<String>, pub match_titles: Vec<String>, pub match_env: Vec<String>, pub working_patterns: Vec<String>, pub blocked_patterns: Vec<String>, pub error_patterns: Vec<String>, pub approval_rules: Vec<ApprovalRule>, pub supports_osc133: bool, pub supports_resume: bool }`
    - `pub enum PaneToolBinding { Auto { tool_id: String }, Pinned { tool_id: String, registered_by: String, meta: BTreeMap<String, String> } }`
  - `src/wm/tool_registry/matcher.rs`: `pub enum PatternMatcher { Contains(String), Prefix(String), Suffix(String), ChoiceMenu(String), Wildcard(Vec<String>) }` with `compile(raw: &str) -> Result<Self, String>` and `is_match(&self, haystack_lower: &str) -> bool`
  - `src/wm/tool_registry/presets.rs`: `pub fn builtin_tools() -> Vec<ToolDescriptor>` (16 presets: all 15 existing `AGENTS` + `grok-build`)
  - `src/wm/tool_registry/persist.rs`: `pub fn load_runtime_tools(state_dir: &Path) -> Result<Vec<ToolDescriptor>, String>`, `pub fn save_runtime_tools(state_dir: &Path, tools: &[ToolDescriptor]) -> Result<(), String>`
  - `src/wm/tool_registry/mod.rs`: `pub struct ToolRegistry` with:
    - `pub fn new_with_builtins() -> Self`
    - `pub fn merge_config(&mut self, agents: &AgentsSection, tools: &ToolsSection) -> Vec<String>`
    - `pub fn register_runtime(&mut self, desc: ToolDescriptor) -> Result<(), String>`
    - `pub fn unregister_runtime(&mut self, id: &str) -> Result<bool, String>`
    - `pub fn get(&self, id: &str) -> Option<&ToolDescriptor>`
    - `pub fn list(&self) -> Vec<&ToolDescriptor>`
    - `pub fn compiled_rules(&self, id: &str) -> &[(ApprovalRule, PatternMatcher)]`
    - `pub fn default_rules(&self) -> &[(ApprovalRule, PatternMatcher)]`
    - `pub fn bind_pinned(&mut self, pane_id: PaneId, tool_id: &str, registered_by: String, meta: BTreeMap<String, String>) -> Result<(), String>`
    - `pub fn unbind(&mut self, pane_id: PaneId) -> bool`
    - `pub fn binding(&self, pane_id: PaneId) -> Option<&PaneToolBinding>`
    - `pub fn detect_and_update_auto(&mut self, pane_id: PaneId, argv: Option<&str>, title: &str, env_tool: Option<&str>) -> Option<String>`
    - `pub fn remove_pane(&mut self, pane_id: PaneId)`
    - `pub fn load_runtime_from(&mut self, state_dir: &Path) -> Result<usize, String>`
    - `pub fn save_runtime_to(&self, state_dir: &Path) -> Result<(), String>`
    - `pub fn runtime_count(&self) -> usize`

- [ ] **Step 1: Write the failing unit tests in `src/wm/tool_registry/mod.rs`**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::agents::{AgentProfile, AgentsSection};
    use crate::config::tools::{ToolConfigEntry, ToolsSection};

    #[test]
    fn builtins_include_all_15_agents_plus_grok_build() {
        let reg = ToolRegistry::new_with_builtins();
        for id in [
            "claude", "codex", "gemini", "agy", "cursor-agent", "grok", "grok-build",
            "pi", "opencode", "aider", "goose", "amp", "qwen", "crush", "copilot", "ollama",
        ] {
            assert!(reg.get(id).is_some(), "missing built-in tool {id}");
        }
        assert!(reg.list().len() >= 16);
    }

    #[test]
    fn pattern_matcher_supports_all_forms_and_rejects_bad_patterns() {
        assert!(PatternMatcher::compile("contains:allow tool").unwrap().is_match("please allow tool x"));
        assert!(PatternMatcher::compile("prefix:[sudo]").unwrap().is_match("[sudo] password for u:"));
        assert!(PatternMatcher::compile("suffix:password:").unwrap().is_match("enter password:"));
        assert!(PatternMatcher::compile("choice:1.").unwrap().is_match("❯ 1. yes"));
        assert!(PatternMatcher::compile("wild:allow*session*").unwrap().is_match("allow mcp for session now"));
        assert!(!PatternMatcher::compile("wild:allow*session*").unwrap().is_match("deny once"));
        assert!(PatternMatcher::compile("").is_err());
        assert!(PatternMatcher::compile(&"a".repeat(MAX_PATTERN_CHARS + 1)).is_err());
        assert!(PatternMatcher::compile("wild:a*b*c*d*e*f").is_err());
        assert!(PatternMatcher::compile("badkind:foo").is_err());
    }

    #[test]
    fn register_validates_id_and_rule_patterns_and_persists_0600() {
        let dir = tempfile::tempdir().unwrap();
        let mut reg = ToolRegistry::new_with_builtins();

        let mut bad_id = sample_tool("../escape", "prefix:ok");
        assert!(reg.register_runtime(bad_id.clone()).is_err());
        bad_id.id = "custom-cli".to_string();
        bad_id.approval_rules[0].line_pattern = "wild:a*b*c*d*e*f".to_string();
        let err = reg.register_runtime(bad_id).unwrap_err();
        assert!(err.contains("approval_rules"), "{err}");

        let ok = sample_tool("custom-cli", "contains:approve deploy");
        reg.register_runtime(ok).unwrap();
        reg.save_runtime_to(dir.path()).unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let file = dir.path().join("tools").join("runtime.json");
            let mode = std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "runtime.json must be 0600");
        }

        let mut reloaded = ToolRegistry::new_with_builtins();
        assert_eq!(reloaded.load_runtime_from(dir.path()).unwrap(), 1);
        assert!(reloaded.get("custom-cli").is_some());
    }

    #[test]
    fn config_precedence_and_pinned_binding_beat_heuristics() {
        let mut reg = ToolRegistry::new_with_builtins();
        let mut agents = AgentsSection::default();
        agents.insert("mybot".into(), AgentProfile {
            matches: vec!["mybot".into()],
            blocked: vec!["waiting approval".into()],
            ..Default::default()
        });
        let mut tools = ToolsSection::default();
        tools.0.insert("mybot".into(), ToolConfigEntry {
            label: Some("MyBot Pro".into()),
            blocked_patterns: vec!["needs confirm".into()],
            ..Default::default()
        });
        let errs = reg.merge_config(&agents, &tools);
        assert!(errs.is_empty(), "{errs:?}");
        let d = reg.get("mybot").unwrap();
        assert_eq!(d.label, "MyBot Pro");
        assert!(d.blocked_patterns.contains(&"needs confirm".into()));

        assert_eq!(
            reg.detect_and_update_auto(1, Some("grok-build --watch"), "term", None).as_deref(),
            Some("grok-build")
        );
        reg.bind_pinned(1, "pi", "dispatch".into(), BTreeMap::new()).unwrap();
        assert_eq!(
            reg.detect_and_update_auto(1, Some("grok-build --watch"), "grok-build", Some("claude")).as_deref(),
            Some("pi"),
            "pinned binding must beat heuristics and env"
        );
        assert!(reg.unbind(1));
        assert_eq!(
            reg.detect_and_update_auto(1, Some("grok-build --watch"), "term", None).as_deref(),
            Some("grok-build")
        );
    }

    fn sample_tool(id: &str, pat: &str) -> ToolDescriptor {
        ToolDescriptor {
            id: id.into(),
            label: id.into(),
            kind: ToolKind::Custom,
            match_argv: vec![id.into()],
            match_titles: vec![],
            match_env: vec![],
            working_patterns: vec!["running".into()],
            blocked_patterns: vec!["approve".into()],
            error_patterns: vec!["error:".into()],
            approval_rules: vec![ApprovalRule {
                id: "r1".into(),
                blocker_kind: BlockerKind::ToolApproval,
                line_pattern: pat.into(),
                choices: vec![PromptChoiceTemplate {
                    key: "1".into(),
                    label: "Allow once".into(),
                    risk: RiskClass::SafeRead,
                }],
                allow_free_text: false,
            }],
            supports_osc133: false,
            supports_resume: false,
        }
    }
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -q --lib tool_registry`
Expected: FAIL — `unresolved import` / module `tool_registry` does not exist yet.

- [ ] **Step 3: Implement `src/config/tools.rs` and `src/wm/tool_registry/{types,matcher,presets,persist,mod}.rs`**

`src/config/tools.rs`:
```rust
//! `[tools.<name>]` TOML configuration schema (Spec 1).

use std::collections::BTreeMap;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChoiceTemplateConfig {
    pub key: String,
    pub label: String,
    pub risk: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ApprovalRuleConfig {
    pub id: String,
    pub blocker_kind: Option<String>,
    pub line_pattern: String,
    pub choices: Vec<ChoiceTemplateConfig>,
    pub allow_free_text: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolConfigEntry {
    pub label: Option<String>,
    pub kind: Option<String>,
    pub match_argv: Vec<String>,
    pub match_titles: Vec<String>,
    pub match_env: Vec<String>,
    pub working_patterns: Vec<String>,
    pub blocked_patterns: Vec<String>,
    pub error_patterns: Vec<String>,
    pub approval_rules: Vec<ApprovalRuleConfig>,
    pub supports_osc133: Option<bool>,
    pub supports_resume: Option<bool>,
}

/// The `[tools]` table (`[tools.<name>]`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ToolsSection(pub BTreeMap<String, ToolConfigEntry>);

impl ToolsSection {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl std::ops::Deref for ToolsSection {
    type Target = BTreeMap<String, ToolConfigEntry>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for ToolsSection {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}
```

`src/wm/tool_registry/types.rs`:
```rust
//! Shared data model for `ToolRegistry` and `DirectorState` (Specs 1–4).

use std::collections::BTreeMap;
use serde::{Deserialize, Serialize};

pub const MAX_APPROVAL_RULES: usize = 16;
pub const MAX_PATTERN_CHARS: usize = 128;
pub const MAX_CHOICES_PER_RULE: usize = 9;
pub const MAX_WILDCARDS: usize = 4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolKind {
    #[default]
    Agent,
    Build,
    Server,
    Custom,
}

impl ToolKind {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "agent" => Some(Self::Agent),
            "build" => Some(Self::Build),
            "server" => Some(Self::Server),
            "custom" => Some(Self::Custom),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Agent => "agent",
            Self::Build => "build",
            Self::Server => "server",
            Self::Custom => "custom",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum BlockerKind {
    SudoPassword,
    McpPermission,
    FileWrite,
    ToolApproval,
    YesNo,
    Custom(String),
    Stall,
}

impl BlockerKind {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "sudo" | "sudo_password" => Self::SudoPassword,
            "mcp" | "mcp_permission" => Self::McpPermission,
            "file_write" | "filewrite" => Self::FileWrite,
            "tool" | "tool_approval" => Self::ToolApproval,
            "yes_no" | "yesno" | "yn" => Self::YesNo,
            "stall" => Self::Stall,
            other => Self::Custom(other.to_string()),
        }
    }

    pub fn badge(&self) -> String {
        match self {
            Self::SudoPassword => "[!ECHO]".to_string(),
            Self::McpPermission => "[MCP]".to_string(),
            Self::FileWrite => "[WRITE]".to_string(),
            Self::ToolApproval => "[PERM]".to_string(),
            Self::YesNo => "[y/N]".to_string(),
            Self::Stall => "[STALL]".to_string(),
            Self::Custom(s) => format!("[{}]", s.to_ascii_uppercase()),
        }
    }

    pub fn as_key(&self) -> String {
        match self {
            Self::SudoPassword => "sudo_password".to_string(),
            Self::McpPermission => "mcp_permission".to_string(),
            Self::FileWrite => "file_write".to_string(),
            Self::ToolApproval => "tool_approval".to_string(),
            Self::YesNo => "yes_no".to_string(),
            Self::Stall => "stall".to_string(),
            Self::Custom(s) => format!("custom:{s}"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskClass {
    #[default]
    SafeRead,
    WorkspaceWrite,
    ShellExec,
    Destructive,
    SecretInput,
}

impl RiskClass {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "safe_read" | "saferead" | "read" => Self::SafeRead,
            "workspace_write" | "workspacewrite" | "write" => Self::WorkspaceWrite,
            "shell_exec" | "shellexec" | "exec" => Self::ShellExec,
            "destructive" | "danger" => Self::Destructive,
            "secret_input" | "secretinput" | "secret" => Self::SecretInput,
            _ => Self::WorkspaceWrite,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::SafeRead => "safe_read",
            Self::WorkspaceWrite => "workspace_write",
            Self::ShellExec => "shell_exec",
            Self::Destructive => "destructive",
            Self::SecretInput => "secret_input",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptChoiceTemplate {
    pub key: String,
    pub label: String,
    pub risk: RiskClass,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalRule {
    pub id: String,
    pub blocker_kind: BlockerKind,
    pub line_pattern: String,
    pub choices: Vec<PromptChoiceTemplate>,
    pub allow_free_text: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolDescriptor {
    pub id: String,
    pub label: String,
    pub kind: ToolKind,
    pub match_argv: Vec<String>,
    pub match_titles: Vec<String>,
    pub match_env: Vec<String>,
    pub working_patterns: Vec<String>,
    pub blocked_patterns: Vec<String>,
    pub error_patterns: Vec<String>,
    pub approval_rules: Vec<ApprovalRule>,
    pub supports_osc133: bool,
    pub supports_resume: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "binding", rename_all = "snake_case")]
pub enum PaneToolBinding {
    Auto {
        tool_id: String,
    },
    Pinned {
        tool_id: String,
        registered_by: String,
        #[serde(default)]
        meta: BTreeMap<String, String>,
    },
}

impl PaneToolBinding {
    pub fn tool_id(&self) -> &str {
        match self {
            Self::Auto { tool_id } | Self::Pinned { tool_id, .. } => tool_id,
        }
    }

    pub fn kind_str(&self) -> &'static str {
        match self {
            Self::Auto { .. } => "auto",
            Self::Pinned { .. } => "pinned",
        }
    }
}
```

`src/wm/tool_registry/matcher.rs`:
```rust
//! Linear-time, zero-dependency pattern matcher for `ApprovalRule` (no `regex` crate).
//!
//! Supported forms (case-insensitive against pre-lowercased VT lines):
//! - `contains:<text>` (or bare `<text>` without a `:` prefix)
//! - `prefix:<text>`
//! - `suffix:<text>`
//! - `choice:<token>` (matches numbered menu prefixes like `1.`, `❯ 1.`, `[1]`, `(1)`)
//! - `wild:<a*b*c>` (ordered non-backtracking wildcard scan; at most `MAX_WILDCARDS` `*`)

use super::types::{MAX_PATTERN_CHARS, MAX_WILDCARDS};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PatternMatcher {
    Contains(String),
    Prefix(String),
    Suffix(String),
    ChoiceMenu(String),
    Wildcard(Vec<String>),
}

impl PatternMatcher {
    /// Compiles and bounds-checks one rule pattern.
    pub fn compile(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err("pattern must not be empty".to_string());
        }
        if trimmed.chars().count() > MAX_PATTERN_CHARS {
            return Err(format!("pattern exceeds {MAX_PATTERN_CHARS} chars"));
        }
        let lower = trimmed.to_lowercase();
        if let Some((tag, body)) = lower.split_once(':') {
            let body = body.trim();
            if body.is_empty() {
                return Err(format!("pattern '{tag}:' body must not be empty"));
            }
            return match tag {
                "contains" => Ok(Self::Contains(body.to_string())),
                "prefix" => Ok(Self::Prefix(body.to_string())),
                "suffix" => Ok(Self::Suffix(body.to_string())),
                "choice" => Ok(Self::ChoiceMenu(body.to_string())),
                "wild" => compile_wildcard(body),
                _ => Err(format!(
                    "unknown pattern prefix '{tag}:' (use contains:, prefix:, suffix:, choice:, or wild:)"
                )),
            };
        }
        Ok(Self::Contains(lower))
    }

    /// Evaluates against a single ANSI-stripped, lower-cased VT row in O(n) time.
    pub fn is_match(&self, line_lower: &str) -> bool {
        let t = line_lower.trim();
        match self {
            Self::Contains(needle) => t.contains(needle.as_str()),
            Self::Prefix(p) => t.starts_with(p.as_str()),
            Self::Suffix(s) => t.ends_with(s.as_str()),
            Self::ChoiceMenu(tok) => {
                let stripped = t
                    .trim_start_matches(['❯', '>', '•', '*', ' '])
                    .trim_start_matches(['[', '(']);
                stripped.starts_with(tok.as_str())
            }
            Self::Wildcard(parts) => {
                let mut rest = t;
                for (idx, part) in parts.iter().enumerate() {
                    if part.is_empty() {
                        continue;
                    }
                    if idx == 0 && !parts[0].is_empty() {
                        // First literal segment may match anywhere only if leading `*` created empty part[0].
                        if let Some(after) = rest.strip_prefix(part.as_str()) {
                            rest = after;
                        } else {
                            return false;
                        }
                    } else if let Some(pos) = rest.find(part.as_str()) {
                        rest = &rest[pos + part.len()..];
                    } else {
                        return false;
                    }
                }
                true
            }
        }
    }
}

fn compile_wildcard(body: &str) -> Result<PatternMatcher, String> {
    let stars = body.chars().filter(|&c| c == '*').count();
    if stars > MAX_WILDCARDS {
        return Err(format!("wildcard pattern exceeds {MAX_WILDCARDS} '*' segments"));
    }
    let parts: Vec<String> = body.split('*').map(ToString::to_string).collect();
    if parts.iter().all(String::is_empty) {
        return Err("wildcard pattern must contain at least one literal segment".to_string());
    }
    Ok(PatternMatcher::Wildcard(parts))
}
```

`src/wm/tool_registry/presets.rs`:
```rust
//! Built-in `ToolDescriptor` presets: preserves all 15 `AGENTS` plus `grok-build`.

use super::types::{ApprovalRule, BlockerKind, PromptChoiceTemplate, RiskClass, ToolDescriptor, ToolKind};
use crate::wm::agent_registry::AGENTS;

fn choice(key: &str, label: &str, risk: RiskClass) -> PromptChoiceTemplate {
    PromptChoiceTemplate { key: key.into(), label: label.into(), risk }
}

/// Shared default approval grammars matched across any tool when no tool-specific rule hits.
pub fn default_approval_rules() -> Vec<ApprovalRule> {
    vec![
        ApprovalRule {
            id: "sudo-password".into(),
            blocker_kind: BlockerKind::SudoPassword,
            line_pattern: "wild:*password*:*".into(),
            choices: vec![],
            allow_free_text: false,
        },
        ApprovalRule {
            id: "sudo-bracket".into(),
            blocker_kind: BlockerKind::SudoPassword,
            line_pattern: "contains:[sudo] password for".into(),
            choices: vec![],
            allow_free_text: false,
        },
        ApprovalRule {
            id: "mcp-permission".into(),
            blocker_kind: BlockerKind::McpPermission,
            line_pattern: "wild:*mcp*allow*".into(),
            choices: vec![
                choice("1", "Allow once", RiskClass::SafeRead),
                choice("2", "Allow session", RiskClass::WorkspaceWrite),
                choice("n", "Deny", RiskClass::SafeRead),
            ],
            allow_free_text: false,
        },
        ApprovalRule {
            id: "file-write".into(),
            blocker_kind: BlockerKind::FileWrite,
            line_pattern: "contains:do you want to make this edit".into(),
            choices: vec![
                choice("1", "Allow edit", RiskClass::WorkspaceWrite),
                choice("2", "Allow session", RiskClass::WorkspaceWrite),
                choice("n", "Deny", RiskClass::SafeRead),
            ],
            allow_free_text: false,
        },
        ApprovalRule {
            id: "tool-approval".into(),
            blocker_kind: BlockerKind::ToolApproval,
            line_pattern: "contains:do you want to proceed".into(),
            choices: vec![
                choice("1", "Yes", RiskClass::WorkspaceWrite),
                choice("2", "Yes, always", RiskClass::ShellExec),
                choice("n", "No", RiskClass::SafeRead),
            ],
            allow_free_text: false,
        },
        ApprovalRule {
            id: "yes-no-bracket".into(),
            blocker_kind: BlockerKind::YesNo,
            line_pattern: "contains:[y/n]".into(),
            choices: vec![
                choice("y", "Yes", RiskClass::WorkspaceWrite),
                choice("n", "No", RiskClass::SafeRead),
            ],
            allow_free_text: false,
        },
        ApprovalRule {
            id: "yes-no-paren".into(),
            blocker_kind: BlockerKind::YesNo,
            line_pattern: "contains:(y/n)".into(),
            choices: vec![
                choice("y", "Yes", RiskClass::WorkspaceWrite),
                choice("n", "No", RiskClass::SafeRead),
            ],
            allow_free_text: false,
        },
        ApprovalRule {
            id: "numbered-menu-1".into(),
            blocker_kind: BlockerKind::ToolApproval,
            line_pattern: "choice:1.".into(),
            choices: vec![
                choice("1", "Option 1", RiskClass::WorkspaceWrite),
                choice("2", "Option 2", RiskClass::WorkspaceWrite),
                choice("3", "Option 3", RiskClass::SafeRead),
            ],
            allow_free_text: true,
        },
    ]
}

/// Returns all 16 built-in tool descriptors (`grok-build` placed before `grok` for exact match priority).
pub fn builtin_tools() -> Vec<ToolDescriptor> {
    let mut out = Vec::with_capacity(AGENTS.len() + 1);
    out.push(ToolDescriptor {
        id: "grok-build".into(),
        label: "grok-build".into(),
        kind: ToolKind::Build,
        match_argv: vec!["grok-build".into()],
        match_titles: vec!["grok-build".into()],
        match_env: vec!["BILTERM_TOOL=grok-build".into()],
        working_patterns: vec!["building".into(), "compiling".into(), "thinking".into()],
        blocked_patterns: vec!["do you want to proceed".into(), "[y/n]".into(), "allow tool".into()],
        error_patterns: vec!["error:".into(), "failed".into()],
        approval_rules: default_approval_rules(),
        supports_osc133: true,
        supports_resume: true,
    });
    for spec in AGENTS {
        let argv: Vec<String> = spec
            .names
            .iter()
            .filter(|&&n| n != "grok-build")
            .map(|&n| n.to_string())
            .collect();
        let titles = if spec.title_words { argv.clone() } else { Vec::new() };
        out.push(ToolDescriptor {
            id: spec.id.to_string(),
            label: spec.label.to_string(),
            kind: ToolKind::Agent,
            match_argv: argv,
            match_titles: titles,
            match_env: vec![format!("BILTERM_TOOL={}", spec.id)],
            working_patterns: vec!["thinking".into(), "working".into(), "running".into()],
            blocked_patterns: vec![
                "do you want to proceed".into(),
                "allow tool".into(),
                "approve this".into(),
                "[y/n]".into(),
                "(y/n)".into(),
            ],
            error_patterns: vec!["error:".into(), "failed".into()],
            approval_rules: default_approval_rules(),
            supports_osc133: true,
            supports_resume: matches!(spec.id, "claude" | "codex" | "gemini" | "agy" | "cursor-agent" | "grok"),
        });
    }
    out
}
```

`src/wm/tool_registry/persist.rs`:
```rust
//! Private `0600` persistence for runtime-registered `ToolDescriptor` entries.

use std::path::{Path, PathBuf};

use super::types::ToolDescriptor;
use crate::secure_fs::{private_dir_in, write_private_file};

pub fn runtime_tools_path(state_dir: &Path) -> Result<PathBuf, String> {
    let dir = private_dir_in(state_dir, "tools")
        .map_err(|e| format!("failed to ensure private tools dir: {e}"))?;
    Ok(dir.join("runtime.json"))
}

pub fn load_runtime_tools(state_dir: &Path) -> Result<Vec<ToolDescriptor>, String> {
    let path = state_dir.join("tools").join("runtime.json");
    let raw = match std::fs::read_to_string(&path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
    };
    serde_json::from_str(&raw).map_err(|e| format!("invalid {}: {e}", path.display()))
}

pub fn save_runtime_tools(state_dir: &Path, tools: &[ToolDescriptor]) -> Result<(), String> {
    let path = runtime_tools_path(state_dir)?;
    let bytes = serde_json::to_vec_pretty(tools)
        .map_err(|e| format!("failed to serialize runtime tools: {e}"))?;
    write_private_file(&path, &bytes)
        .map_err(|e| format!("failed to write {}: {e}", path.display()))
}
```

`src/wm/tool_registry/mod.rs`:
```rust
//! Central `ToolRegistry`: built-in presets, `[agents.*]`/`[tools.*]` config merge,
//! runtime CRUD with validated linear-time `PatternMatcher` rules, and hybrid per-pane binding.

pub mod matcher;
pub mod persist;
pub mod presets;
pub mod types;

use std::collections::BTreeMap;
use std::path::Path;

pub use matcher::PatternMatcher;
pub use types::{
    ApprovalRule, BlockerKind, MAX_APPROVAL_RULES, MAX_CHOICES_PER_RULE, MAX_PATTERN_CHARS,
    PaneToolBinding, PromptChoiceTemplate, RiskClass, ToolDescriptor, ToolKind,
};

use crate::config::agents::AgentsSection;
use crate::config::tools::{ApprovalRuleConfig, ToolConfigEntry, ToolsSection};
use crate::pane::PaneId;
use crate::secure_fs::validate_safe_name;

#[derive(Clone, Debug)]
pub struct ToolRegistry {
    descriptors: BTreeMap<String, ToolDescriptor>,
    /// Match precedence order (`grok-build` before `grok`, then sorted ids).
    match_order: Vec<String>,
    runtime_ids: Vec<String>,
    compiled: BTreeMap<String, Vec<(ApprovalRule, PatternMatcher)>>,
    default_compiled: Vec<(ApprovalRule, PatternMatcher)>,
    bindings: BTreeMap<PaneId, PaneToolBinding>,
}

impl Default for ToolRegistry {
    fn default() -> Self {
        Self::new_with_builtins()
    }
}

impl ToolRegistry {
    pub fn new_with_builtins() -> Self {
        let mut reg = Self {
            descriptors: BTreeMap::new(),
            match_order: Vec::new(),
            runtime_ids: Vec::new(),
            compiled: BTreeMap::new(),
            default_compiled: presets::default_approval_rules()
                .into_iter()
                .filter_map(|r| PatternMatcher::compile(&r.line_pattern).ok().map(|m| (r, m)))
                .collect(),
            bindings: BTreeMap::new(),
        };
        for desc in presets::builtin_tools() {
            let id = desc.id.clone();
            if let Ok(rules) = compile_rules(&desc.approval_rules) {
                reg.compiled.insert(id.clone(), rules);
                reg.match_order.push(id.clone());
                reg.descriptors.insert(id, desc);
            }
        }
        reg
    }

    pub fn merge_config(&mut self, agents: &AgentsSection, tools: &ToolsSection) -> Vec<String> {
        let mut errs = Vec::new();
        for (name, raw) in &agents.profiles {
            if let Err(e) = validate_safe_name(name) {
                errs.push(format!("[agents.{name}] invalid id: {e}"));
                continue;
            }
            let p = raw.sanitized();
            let entry = self.descriptors.entry(name.clone()).or_insert_with(|| ToolDescriptor {
                id: name.clone(),
                label: name.clone(),
                kind: ToolKind::Agent,
                match_argv: vec![name.to_lowercase()],
                match_titles: vec![name.to_lowercase()],
                match_env: vec![format!("BILTERM_TOOL={name}")],
                working_patterns: vec![],
                blocked_patterns: vec![],
                error_patterns: vec![],
                approval_rules: presets::default_approval_rules(),
                supports_osc133: false,
                supports_resume: false,
            });
            if let Some(l) = p.label {
                entry.label = l;
            }
            if !p.matches.is_empty() {
                entry.match_argv = p.matches;
            }
            if !p.working.is_empty() {
                entry.working_patterns = p.working;
            }
            if !p.blocked.is_empty() {
                entry.blocked_patterns = p.blocked;
            }
            if !self.match_order.contains(name) {
                self.match_order.push(name.clone());
            }
            if let Ok(rules) = compile_rules(&entry.approval_rules) {
                self.compiled.insert(name.clone(), rules);
            }
        }
        for (name, cfg) in &tools.0 {
            if let Err(e) = validate_safe_name(name) {
                errs.push(format!("[tools.{name}] invalid id: {e}"));
                continue;
            }
            match apply_tool_config(self.descriptors.get(name).cloned(), name, cfg) {
                Ok((desc, rules)) => {
                    self.compiled.insert(name.clone(), rules);
                    if !self.match_order.contains(name) {
                        self.match_order.insert(0, name.clone());
                    }
                    self.descriptors.insert(name.clone(), desc);
                }
                Err(e) => errs.push(format!("[tools.{name}] {e}")),
            }
        }
        errs
    }

    pub fn register_runtime(&mut self, desc: ToolDescriptor) -> Result<(), String> {
        validate_safe_name(&desc.id).map_err(|e| format!("tool_id invalid: {e}"))?;
        let rules = compile_rules(&desc.approval_rules)?;
        let id = desc.id.clone();
        self.compiled.insert(id.clone(), rules);
        self.descriptors.insert(id.clone(), desc);
        if !self.match_order.contains(&id) {
            self.match_order.insert(0, id.clone());
        }
        if !self.runtime_ids.contains(&id) {
            self.runtime_ids.push(id);
        }
        Ok(())
    }

    pub fn unregister_runtime(&mut self, id: &str) -> Result<bool, String> {
        validate_safe_name(id).map_err(|e| format!("tool_id invalid: {e}"))?;
        let Some(pos) = self.runtime_ids.iter().position(|x| x == id) else {
            return Ok(false);
        };
        self.runtime_ids.remove(pos);
        self.descriptors.remove(id);
        self.compiled.remove(id);
        self.match_order.retain(|x| x != id);
        self.bindings.retain(|_, b| b.tool_id() != id);
        Ok(true)
    }

    pub fn get(&self, id: &str) -> Option<&ToolDescriptor> {
        self.descriptors.get(id)
    }

    pub fn list(&self) -> Vec<&ToolDescriptor> {
        self.descriptors.values().collect()
    }

    pub fn runtime_count(&self) -> usize {
        self.runtime_ids.len()
    }

    pub fn compiled_rules(&self, id: &str) -> &[(ApprovalRule, PatternMatcher)] {
        self.compiled
            .get(id)
            .map(Vec::as_slice)
            .unwrap_or(self.default_compiled.as_slice())
    }

    pub fn default_rules(&self) -> &[(ApprovalRule, PatternMatcher)] {
        self.default_compiled.as_slice()
    }

    pub fn bind_pinned(
        &mut self,
        pane_id: PaneId,
        tool_id: &str,
        registered_by: String,
        meta: BTreeMap<String, String>,
    ) -> Result<(), String> {
        validate_safe_name(tool_id).map_err(|e| format!("tool_id invalid: {e}"))?;
        if !self.descriptors.contains_key(tool_id) {
            return Err(format!("unknown tool '{tool_id}'"));
        }
        self.bindings.insert(
            pane_id,
            PaneToolBinding::Pinned {
                tool_id: tool_id.to_string(),
                registered_by,
                meta,
            },
        );
        Ok(())
    }

    pub fn unbind(&mut self, pane_id: PaneId) -> bool {
        self.bindings.remove(&pane_id).is_some()
    }

    pub fn binding(&self, pane_id: PaneId) -> Option<&PaneToolBinding> {
        self.bindings.get(&pane_id)
    }

    pub fn remove_pane(&mut self, pane_id: PaneId) {
        self.bindings.remove(&pane_id);
    }

    /// Updates `PaneToolBinding::Auto` unless `pane_id` already has a `Pinned` binding.
    pub fn detect_and_update_auto(
        &mut self,
        pane_id: PaneId,
        argv: Option<&str>,
        title: &str,
        env_tool: Option<&str>,
    ) -> Option<String> {
        if let Some(b @ PaneToolBinding::Pinned { .. }) = self.bindings.get(&pane_id) {
            return Some(b.tool_id().to_string());
        }
        if let Some(env_id) = env_tool.map(str::trim).filter(|s| !s.is_empty())
            && self.descriptors.contains_key(env_id)
        {
            self.bindings.insert(pane_id, PaneToolBinding::Auto { tool_id: env_id.to_string() });
            return Some(env_id.to_string());
        }
        let argv_l = argv.unwrap_or("").to_lowercase();
        let title_l = title.to_lowercase();
        let matched = self.match_order.iter().find(|id| {
            let Some(d) = self.descriptors.get(*id) else { return false };
            d.match_argv.iter().any(|p| !p.is_empty() && argv_l.contains(&p.to_lowercase()))
                || d.match_titles.iter().any(|p| !p.is_empty() && title_l.contains(&p.to_lowercase()))
        });
        if let Some(id) = matched.cloned() {
            self.bindings.insert(pane_id, PaneToolBinding::Auto { tool_id: id.clone() });
            Some(id)
        } else {
            self.bindings.remove(&pane_id);
            None
        }
    }

    pub fn load_runtime_from(&mut self, state_dir: &Path) -> Result<usize, String> {
        let items = persist::load_runtime_tools(state_dir)?;
        let count = items.len();
        for desc in items {
            self.register_runtime(desc)?;
        }
        Ok(count)
    }

    pub fn save_runtime_to(&self, state_dir: &Path) -> Result<(), String> {
        let items: Vec<ToolDescriptor> = self
            .runtime_ids
            .iter()
            .filter_map(|id| self.descriptors.get(id).cloned())
            .collect();
        persist::save_runtime_tools(state_dir, &items)
    }
}

fn compile_rules(rules: &[ApprovalRule]) -> Result<Vec<(ApprovalRule, PatternMatcher)>, String> {
    if rules.len() > MAX_APPROVAL_RULES {
        return Err(format!("approval_rules exceeds {MAX_APPROVAL_RULES} entries"));
    }
    let mut out = Vec::with_capacity(rules.len());
    for (idx, rule) in rules.iter().enumerate() {
        if rule.choices.len() > MAX_CHOICES_PER_RULE {
            return Err(format!("approval_rules[{idx}].choices exceeds {MAX_CHOICES_PER_RULE}"));
        }
        let m = PatternMatcher::compile(&rule.line_pattern)
            .map_err(|e| format!("approval_rules[{idx}].line_pattern: {e}"))?;
        out.push((rule.clone(), m));
    }
    Ok(out)
}

fn apply_tool_config(
    base: Option<ToolDescriptor>,
    name: &str,
    cfg: &ToolConfigEntry,
) -> Result<(ToolDescriptor, Vec<(ApprovalRule, PatternMatcher)>), String> {
    let mut d = base.unwrap_or_else(|| ToolDescriptor {
        id: name.to_string(),
        label: name.to_string(),
        kind: ToolKind::Custom,
        match_argv: vec![name.to_lowercase()],
        match_titles: vec![],
        match_env: vec![format!("BILTERM_TOOL={name}")],
        working_patterns: vec![],
        blocked_patterns: vec![],
        error_patterns: vec![],
        approval_rules: presets::default_approval_rules(),
        supports_osc133: false,
        supports_resume: false,
    });
    if let Some(l) = cfg.label.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        d.label = l.to_string();
    }
    if let Some(k) = cfg.kind.as_deref() {
        d.kind = ToolKind::parse(k).ok_or_else(|| format!("unknown kind '{k}'"))?;
    }
    if !cfg.match_argv.is_empty() {
        d.match_argv = cfg.match_argv.clone();
    }
    if !cfg.match_titles.is_empty() {
        d.match_titles = cfg.match_titles.clone();
    }
    if !cfg.match_env.is_empty() {
        d.match_env = cfg.match_env.clone();
    }
    if !cfg.working_patterns.is_empty() {
        d.working_patterns = cfg.working_patterns.clone();
    }
    if !cfg.blocked_patterns.is_empty() {
        d.blocked_patterns = cfg.blocked_patterns.clone();
    }
    if !cfg.error_patterns.is_empty() {
        d.error_patterns = cfg.error_patterns.clone();
    }
    if !cfg.approval_rules.is_empty() {
        d.approval_rules = cfg.approval_rules.iter().map(rule_from_config).collect();
    }
    if let Some(v) = cfg.supports_osc133 {
        d.supports_osc133 = v;
    }
    if let Some(v) = cfg.supports_resume {
        d.supports_resume = v;
    }
    let compiled = compile_rules(&d.approval_rules)?;
    Ok((d, compiled))
}

fn rule_from_config(c: &ApprovalRuleConfig) -> ApprovalRule {
    ApprovalRule {
        id: c.id.clone(),
        blocker_kind: c
            .blocker_kind
            .as_deref()
            .map(BlockerKind::parse)
            .unwrap_or(BlockerKind::ToolApproval),
        line_pattern: c.line_pattern.clone(),
        choices: c
            .choices
            .iter()
            .map(|ch| PromptChoiceTemplate {
                key: ch.key.clone(),
                label: ch.label.clone(),
                risk: ch.risk.as_deref().map(RiskClass::parse).unwrap_or_default(),
            })
            .collect(),
        allow_free_text: c.allow_free_text,
    }
}
```
Append the `#[cfg(test)] mod tests` block from Step 1 to `src/wm/tool_registry/mod.rs`.

- [ ] **Step 4: Run tests to verify pass**

Note: wire `pub mod tools;` temporarily only in Task 4? No — to compile and run Task 1 standalone, add `pub mod tools;` to `src/config/mod.rs` and `pub mod tool_registry;` to `src/wm/mod.rs` only during integration, OR run Task 1 in Step 4 after the 2-line mod declarations (keep those 2 lines counted in the `<= 5` line budget for `src/wm/mod.rs`!).
Run: `cargo test -q --lib tool_registry`
Expected: PASS (4 passed).

- [ ] **Step 5: Commit**

```bash
git add src/config/tools.rs src/wm/tool_registry/
git commit -m "feat: add ToolRegistry with linear-time PatternMatcher and 0600 persistence"
```

---

### Task 2: `DirectorConfig`, `DirectorState` Types & Incremental `BlockerScanner`

**Files:**
- Create: `src/config/director.rs`
- Create: `src/wm/director/types.rs`
- Create: `src/wm/director/scanner.rs`
- Create: `src/wm/director/mod.rs`

**Interfaces:**
- Consumes: `crate::wm::tool_registry::{BlockerKind, RiskClass, ToolRegistry}`, `crate::wm::agent_state::AgentState`, `crate::wm::prompt_queue::strip_ansi`, `crate::pane::redact::{classify, Exclusion}`, `crate::pane::CompositePane`, `crate::wm::window_manage::BackgroundSessionState`
- Produces:
  - `src/config/director.rs`: `pub struct DirectorConfig { pub enabled: bool, pub sweep_batch_sessions: usize, pub sweep_interval_ms: u64, pub snooze_default_secs: u64, pub daemon_sockets: Vec<String> }`
  - `src/wm/director/types.rs`:
    - `pub type PaneTargetKey = (String /* origin */, String /* session */, PaneId);`
    - `pub struct PromptChoice { pub key: String, pub label: String, pub payload: String, pub risk_hint: String }`
    - `pub enum DaemonHealth { Healthy, Unreachable { reason: String, backoff_ms: u64 } }`
    - `pub enum AdviceAction { SendChoice(String), SendText(String), Interrupt, EscalateHuman }`
    - `pub struct AdviceProposal { pub id: String, pub rank: u8, pub action: AdviceAction, pub payload: String, pub confidence: f32, pub risk_class: RiskClass, pub rationale: String, pub source: String, pub created_at_ms: u64 }`
    - `pub struct BlockerSnapshot { pub origin: String, pub session: String, pub pane_id: PaneId, pub pane_key: String, pub coords: String, pub tool_id: Option<String>, pub binding_kind: String, pub state: String, pub blocker_kind: BlockerKind, pub password_locked: bool, pub read_only: bool, pub prompt_tail: Vec<String>, pub prompt_hash: u64, pub parsed_choices: Vec<PromptChoice>, pub blocked_since_ms: u64, pub snoozed_until_ms: Option<u64>, pub advice: Vec<AdviceProposal> }`
    - `pub struct DirectorConsoleState { pub selected: usize, pub filter: String, pub filter_active: bool, pub detail_scroll: usize, pub reply_open: bool, pub reply_text: String, pub multi_select: BTreeSet<PaneTargetKey>, pub last_message: Option<String> }`
  - `src/wm/director/scanner.rs`:
    - `pub const PROMPT_TAIL_ROWS: usize = 40;`
    - `pub const PROMPT_TAIL_MAX_BYTES: usize = 8 * 1024;`
    - `pub fn extract_prompt_tail(pane: &CompositePane) -> (Vec<String>, bool /* redacted_any */)`
    - `pub fn fnv1a_prompt_hash(tail: &[String], kind: &BlockerKind) -> u64`
    - `pub fn scan_pane(tools: &mut ToolRegistry, origin: &str, session: &str, pane: &CompositePane, pane_key: String, coords: String, now_ms: u64, prev: Option<&BlockerSnapshot>) -> Option<BlockerSnapshot>`
    - `pub struct BlockerScanner` with `sweep_batch(...)` skipping unchanged `(vt.generation(), echo_lock, read_only)` in O(1)
  - `src/wm/director/mod.rs`: `pub struct DirectorState` owning `pub(crate) tools: ToolRegistry`, `snapshots: BTreeMap<PaneTargetKey, BlockerSnapshot>`, `daemon_health: BTreeMap<String, DaemonHealth>`, `scanner: BlockerScanner`, `pub console: DirectorConsoleState`, `dirty_active: bool`

- [ ] **Step 1: Write the failing unit tests in `src/wm/director/scanner.rs`**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::pane::CompositePane;
    use crate::wm::tool_registry::ToolRegistry;

    #[test]
    fn extract_prompt_tail_strips_ansi_redacts_secrets_and_caps_40_rows_8kb() {
        let mut pane = CompositePane::new_headless(1, 50, 120);
        for i in 0..45 {
            pane.process_pty_output(format!("\x1b[32mline {i}\x1b[0m\r\n").as_bytes());
        }
        pane.process_pty_output(b"export API_TOKEN=hunter2-super-secret\r\n");
        let (tail, redacted) = extract_prompt_tail(&pane);
        assert!(redacted);
        assert_eq!(tail.len(), PROMPT_TAIL_ROWS);
        let bytes: usize = tail.iter().map(|s| s.len() + 1).sum();
        assert!(bytes <= PROMPT_TAIL_MAX_BYTES);
        assert!(!tail.iter().any(|l| l.contains("hunter2")));
        assert!(tail.iter().any(|l| l == "[redacted]"));
        assert!(!tail.iter().any(|l| l.contains("\x1b[")));
    }

    #[test]
    fn scan_pane_detects_blocker_and_preserves_advice_while_hash_matches() {
        let mut tools = ToolRegistry::new_with_builtins();
        let mut pane = CompositePane::new_headless(7, 24, 80);
        pane.process_pty_output(b"Allow MCP tool read_file?\r\n1. Allow once\r\n2. Allow session\r\n");
        let snap = scan_pane(
            &mut tools,
            "local",
            "main",
            &pane,
            "inst.7.1".into(),
            "D0:(W0,main,Y7,P7)".into(),
            1000,
            None,
        )
        .expect("blocked snapshot");
        assert_eq!(snap.blocker_kind, BlockerKind::McpPermission);
        assert_eq!(snap.parsed_choices.len(), 3);

        let mut with_advice = snap.clone();
        with_advice.advice.push(AdviceProposal {
            id: "adv-1".into(),
            rank: 1,
            action: AdviceAction::SendChoice("1".into()),
            payload: "1".into(),
            confidence: 0.92,
            risk_class: RiskClass::SafeRead,
            rationale: "Read-only lookup".into(),
            source: "advisor".into(),
            created_at_ms: 1000,
        });

        let same = scan_pane(
            &mut tools,
            "local",
            "main",
            &pane,
            "inst.7.1".into(),
            "D0:(W0,main,Y7,P7)".into(),
            2000,
            Some(&with_advice),
        )
        .unwrap();
        assert_eq!(same.blocked_since_ms, 1000);
        assert_eq!(same.advice.len(), 1);

        pane.process_pty_output(b"\r\nDo you want to proceed? [y/N]\r\n");
        let changed = scan_pane(
            &mut tools,
            "local",
            "main",
            &pane,
            "inst.7.1".into(),
            "D0:(W0,main,Y7,P7)".into(),
            3000,
            Some(&with_advice),
        )
        .unwrap();
        assert_ne!(changed.prompt_hash, snap.prompt_hash);
        assert!(changed.advice.is_empty(), "stale advice must invalidate on prompt_hash change");
    }

    #[test]
    fn scanner_skips_unchanged_generations_for_320_panes_under_budget() {
        let mut tools = ToolRegistry::new_with_builtins();
        let mut scanner = BlockerScanner::default();
        let panes: Vec<CompositePane> = (1..=320)
            .map(|id| {
                let mut p = CompositePane::new_headless(id, 24, 80);
                p.process_pty_output(b"Do you want to proceed? [y/N]\r\n");
                p
            })
            .collect();
        let mut cache = BTreeMap::new();
        for p in &panes {
            let key = ("local".into(), "s".into(), p.id());
            if let Some(s) = scanner.scan_if_changed(&mut tools, key.clone(), p, "k".into(), "c".into(), 100, cache.get(&key)) {
                cache.insert(key, s);
            }
        }
        assert_eq!(cache.len(), 320);

        let t0 = std::time::Instant::now();
        let mut rescanned = 0usize;
        for p in &panes {
            let key = ("local".into(), "s".into(), p.id());
            if scanner.scan_if_changed(&mut tools, key.clone(), p, "k".into(), "c".into(), 200, cache.get(&key)).is_some() {
                rescanned += 1;
            }
        }
        let elapsed = t0.elapsed();
        assert_eq!(rescanned, 0, "unchanged VT generation must skip in O(1)");
        assert!(elapsed.as_millis() < 50, "320-pane O(1) sweep took {}ms", elapsed.as_millis());
    }
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -q --lib director::scanner`
Expected: FAIL — module `director` does not exist yet.

- [ ] **Step 3: Implement `src/config/director.rs` and `src/wm/director/{types,scanner,mod}.rs`**

`src/config/director.rs`:
```rust
//! `[director]` TOML configuration (Spec 1).

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DirectorConfig {
    pub enabled: bool,
    pub sweep_batch_sessions: usize,
    pub sweep_interval_ms: u64,
    pub snooze_default_secs: u64,
    /// Optional explicit Unix socket paths for multi-daemon federation.
    pub daemon_sockets: Vec<String>,
}

impl Default for DirectorConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            sweep_batch_sessions: 16,
            sweep_interval_ms: 100,
            snooze_default_secs: 300,
            daemon_sockets: Vec::new(),
        }
    }
}
```

`src/wm/director/types.rs`:
```rust
//! Shared Director types exported to Specs 2–4.

use std::collections::BTreeSet;
use serde::{Deserialize, Serialize};

use crate::pane::PaneId;
use crate::wm::tool_registry::{BlockerKind, RiskClass};

/// Canonical cross-daemon pane key: `(origin, session, pane_id)`.
pub type PaneTargetKey = (String, String, PaneId);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptChoice {
    pub key: String,
    pub label: String,
    pub payload: String,
    pub risk_hint: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum DaemonHealth {
    Healthy,
    Unreachable { reason: String, backoff_ms: u64 },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdviceAction {
    SendChoice(String),
    SendText(String),
    Interrupt,
    EscalateHuman,
}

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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BlockerSnapshot {
    pub origin: String,
    pub session: String,
    pub pane_id: PaneId,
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

impl BlockerSnapshot {
    pub fn target_key(&self) -> PaneTargetKey {
        (self.origin.clone(), self.session.clone(), self.pane_id)
    }

    pub fn is_snoozed(&self, now_ms: u64) -> bool {
        self.snoozed_until_ms.is_some_and(|until| until > now_ms)
    }

    pub fn priority_rank(&self) -> u8 {
        match self.state.as_str() {
            "blocked" => 0,
            "errored" => 1,
            _ => 2,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DirectorConsoleState {
    pub selected: usize,
    pub filter: String,
    pub filter_active: bool,
    pub detail_scroll: usize,
    pub reply_open: bool,
    pub reply_text: String,
    pub multi_select: BTreeSet<PaneTargetKey>,
    pub last_message: Option<String>,
}
```

`src/wm/director/scanner.rs`:
```rust
//! Incremental `BlockerSnapshot` scanner across active and parked sessions.

use std::collections::BTreeMap;

use super::types::{BlockerSnapshot, PaneTargetKey, PromptChoice};
use crate::pane::redact::{Exclusion, classify};
use crate::pane::CompositePane;
use crate::wm::prompt_queue::strip_ansi;
use crate::wm::tool_registry::{BlockerKind, ToolRegistry};

pub const PROMPT_TAIL_ROWS: usize = 40;
pub const PROMPT_TAIL_MAX_BYTES: usize = 8 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PaneStamp {
    vt_gen: u64,
    echo_lock: bool,
    read_only: bool,
}

#[derive(Clone, Debug, Default)]
pub struct BlockerScanner {
    stamps: BTreeMap<PaneTargetKey, PaneStamp>,
    parked_cursor: usize,
    pub last_sweep_ms: u64,
}

impl BlockerScanner {
    pub fn forget_key(&mut self, key: &PaneTargetKey) {
        self.stamps.remove(key);
    }

    pub fn retain_origin_keys(&mut self, origin: &str, live: &std::collections::BTreeSet<PaneTargetKey>) {
        self.stamps.retain(|k, _| k.0 != origin || live.contains(k));
    }

    pub fn next_parked_slice(&mut self, total: usize, batch: usize) -> std::ops::Range<usize> {
        if total == 0 || batch == 0 {
            self.parked_cursor = 0;
            return 0..0;
        }
        let start = self.parked_cursor % total;
        let end = (start + batch).min(total);
        self.parked_cursor = if end >= total { 0 } else { end };
        start..end
    }

    /// Returns `Some(snapshot)` only when the pane stamp changed and it is blocked/errored,
    /// `None` when unchanged or not blocked. Callers use `is_unchanged` to decide eviction.
    pub fn scan_if_changed(
        &mut self,
        tools: &mut ToolRegistry,
        key: PaneTargetKey,
        pane: &CompositePane,
        pane_key: String,
        coords: String,
        now_ms: u64,
        prev: Option<&BlockerSnapshot>,
    ) -> Option<BlockerSnapshot> {
        let stamp = PaneStamp {
            vt_gen: pane.vt().generation(),
            echo_lock: pane.is_injection_password_locked(),
            read_only: pane.is_read_only(),
        };
        if self.stamps.get(&key) == Some(&stamp) {
            return None;
        }
        self.stamps.insert(key.clone(), stamp);
        scan_pane(tools, &key.0, &key.1, pane, pane_key, coords, now_ms, prev)
    }

    pub fn stamp_changed(&self, key: &PaneTargetKey, pane: &CompositePane) -> bool {
        let stamp = PaneStamp {
            vt_gen: pane.vt().generation(),
            echo_lock: pane.is_injection_password_locked(),
            read_only: pane.is_read_only(),
        };
        self.stamps.get(key) != Some(&stamp)
    }
}

/// Extracts up to `40` non-empty ANSI-stripped, secret-redacted trailing rows (`<= 8 KiB`).
pub fn extract_prompt_tail(pane: &CompositePane) -> (Vec<String>, bool) {
    let (rows, _) = pane.vt().size();
    let mut non_empty = Vec::new();
    let mut redacted = false;
    for r in 0..rows {
        let clean = strip_ansi(&pane.vt().row_text(r));
        let trimmed = clean.trim_end();
        if trimmed.trim().is_empty() {
            continue;
        }
        if classify(trimmed) == Some(Exclusion::Secret) {
            redacted = true;
            non_empty.push("[redacted]".to_string());
        } else {
            non_empty.push(trimmed.to_string());
        }
    }
    let start = non_empty.len().saturating_sub(PROMPT_TAIL_ROWS);
    let mut tail = non_empty.split_off(start);
    let mut total: usize = tail.iter().map(|s| s.len() + 1).sum();
    while total > PROMPT_TAIL_MAX_BYTES && !tail.is_empty() {
        total -= tail[0].len() + 1;
        tail.remove(0);
    }
    (tail, redacted)
}

/// Deterministic 64-bit FNV-1a hash of normalized `prompt_tail` + `blocker_kind`.
pub fn fnv1a_prompt_hash(tail: &[String], kind: &BlockerKind) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    let feed = |h: &mut u64, bytes: &[u8]| {
        for &b in bytes {
            *h ^= u64::from(b);
            *h = h.wrapping_mul(0x100000001b3);
        }
    };
    feed(&mut h, kind.as_key().as_bytes());
    feed(&mut h, b"\n");
    for line in tail {
        feed(&mut h, line.trim().to_ascii_lowercase().as_bytes());
        feed(&mut h, b"\n");
    }
    h
}

/// Builds a `BlockerSnapshot` if the pane matches a blocker rule, `!ECHO` lock, or error pattern.
#[allow(clippy::too_many_arguments)]
pub fn scan_pane(
    tools: &mut ToolRegistry,
    origin: &str,
    session: &str,
    pane: &CompositePane,
    pane_key: String,
    coords: String,
    now_ms: u64,
    prev: Option<&BlockerSnapshot>,
) -> Option<BlockerSnapshot> {
    let argv = pane.prompt().running_command.as_deref();
    let title = pane.title();
    let tool_id = tools.detect_and_update_auto(pane.id(), argv, title, None);
    let binding_kind = tools
        .binding(pane.id())
        .map(|b| b.kind_str().to_string())
        .unwrap_or_else(|| "auto".to_string());

    let (prompt_tail, _redacted) = extract_prompt_tail(pane);
    let lower_lines: Vec<String> = prompt_tail.iter().map(|l| l.to_lowercase()).collect();
    let password_locked = pane.is_injection_password_locked();
    let read_only = pane.is_read_only();

    let rules = tool_id
        .as_deref()
        .map(|id| tools.compiled_rules(id))
        .unwrap_or_else(|| tools.default_rules());

    let mut matched: Option<(BlockerKind, Vec<PromptChoice>, &'static str)> = None;
    if password_locked {
        matched = Some((BlockerKind::SudoPassword, vec![], "blocked"));
    } else {
        'outer: for (rule, matcher) in rules {
            for line in lower_lines.iter().rev().take(12) {
                if matcher.is_match(line) {
                    let choices = rule
                        .choices
                        .iter()
                        .map(|c| PromptChoice {
                            key: c.key.clone(),
                            label: c.label.clone(),
                            payload: format!("{}\r", c.key),
                            risk_hint: c.risk.as_str().to_string(),
                        })
                        .collect();
                    matched = Some((rule.blocker_kind.clone(), choices, "blocked"));
                    break 'outer;
                }
            }
        }
    }

    if matched.is_none()
        && let Some(desc) = tool_id.as_deref().and_then(|id| tools.get(id))
    {
        let tail_joined = lower_lines.iter().rev().take(6).cloned().collect::<Vec<_>>().join("\n");
        if desc.error_patterns.iter().any(|p| !p.is_empty() && tail_joined.contains(&p.to_lowercase())) {
            matched = Some((BlockerKind::Stall, vec![], "errored"));
        }
    }

    let (blocker_kind, parsed_choices, state) = matched?;
    let prompt_hash = fnv1a_prompt_hash(&prompt_tail, &blocker_kind);
    let (blocked_since_ms, snoozed_until_ms, advice) = match prev {
        Some(p) if p.prompt_hash == prompt_hash => {
            (p.blocked_since_ms, p.snoozed_until_ms, p.advice.clone())
        }
        Some(p) => (p.blocked_since_ms, None, Vec::new()),
        None => (now_ms, None, Vec::new()),
    };

    Some(BlockerSnapshot {
        origin: origin.to_string(),
        session: session.to_string(),
        pane_id: pane.id(),
        pane_key,
        coords,
        tool_id,
        binding_kind,
        state: state.to_string(),
        blocker_kind,
        password_locked,
        read_only,
        prompt_tail,
        prompt_hash,
        parsed_choices,
        blocked_since_ms,
        snoozed_until_ms,
        advice,
    })
}
```
Append the `#[cfg(test)] mod tests` block from Step 1 to `src/wm/director/scanner.rs`.

`src/wm/director/mod.rs`:
```rust
//! Director state: cached `BlockerSnapshot`s, `ToolRegistry`, federation health, and console UI state.

pub mod scanner;
pub mod types;

use std::collections::BTreeMap;

pub use scanner::BlockerScanner;
pub use types::{
    AdviceAction, AdviceProposal, BlockerSnapshot, DaemonHealth, DirectorConsoleState,
    PaneTargetKey, PromptChoice,
};
pub use crate::wm::tool_registry::{BlockerKind, RiskClass};

use crate::wm::tool_registry::ToolRegistry;

#[derive(Clone, Debug, Default)]
pub struct DirectorState {
    pub(crate) tools: ToolRegistry,
    pub(crate) snapshots: BTreeMap<PaneTargetKey, BlockerSnapshot>,
    pub(crate) daemon_health: BTreeMap<String, DaemonHealth>,
    pub(crate) scanner: BlockerScanner,
    pub console: DirectorConsoleState,
    pub(crate) dirty_active: bool,
}

impl DirectorState {
    pub fn mark_active_dirty(&mut self) {
        self.dirty_active = true;
    }

    pub fn tools(&self) -> &ToolRegistry {
        &self.tools
    }

    pub fn tools_mut(&mut self) -> &mut ToolRegistry {
        &mut self.tools
    }

    pub fn snapshots(&self) -> &BTreeMap<PaneTargetKey, BlockerSnapshot> {
        &self.snapshots
    }

    pub fn daemon_health(&self) -> &BTreeMap<String, DaemonHealth> {
        &self.daemon_health
    }

    pub fn queue_sorted(&self, filter: &str, now_ms: u64, include_snoozed: bool) -> Vec<&BlockerSnapshot> {
        let mut items: Vec<&BlockerSnapshot> = self
            .snapshots
            .values()
            .filter(|s| include_snoozed || !s.is_snoozed(now_ms))
            .filter(|s| matches_filter(s, filter))
            .collect();
        items.sort_by_key(|s| (s.priority_rank(), s.blocked_since_ms, s.origin.clone(), s.session.clone(), s.pane_id));
        items
    }

    pub fn set_advice(
        &mut self,
        key: &PaneTargetKey,
        prompt_hash: u64,
        proposals: Vec<AdviceProposal>,
    ) -> Result<(), String> {
        let snap = self
            .snapshots
            .get_mut(key)
            .ok_or_else(|| format!("no blocker snapshot for {}:{}:#{}", key.0, key.1, key.2))?;
        if snap.prompt_hash != prompt_hash {
            return Err("advice prompt_hash mismatch (stale proposal)".to_string());
        }
        snap.advice = proposals;
        snap.advice.sort_by_key(|a| a.rank);
        Ok(())
    }

    pub fn merge_daemon_snapshots(
        &mut self,
        daemon: &str,
        remote: Vec<BlockerSnapshot>,
        health: DaemonHealth,
    ) {
        let origin = format!("daemon:{daemon}");
        self.snapshots.retain(|k, _| k.0 != origin);
        for mut snap in remote {
            snap.origin = origin.clone();
            self.snapshots.insert(snap.target_key(), snap);
        }
        self.daemon_health.insert(daemon.to_string(), health);
    }
}

pub fn matches_filter(snap: &BlockerSnapshot, filter: &str) -> bool {
    let f = filter.trim().to_lowercase();
    if f.is_empty() {
        return true;
    }
    for tok in f.split_whitespace() {
        if let Some(v) = tok.strip_prefix("tool:") {
            if !snap.tool_id.as_deref().unwrap_or("").to_lowercase().contains(v) {
                return false;
            }
        } else if let Some(v) = tok.strip_prefix("session:") {
            if !snap.session.to_lowercase().contains(v) {
                return false;
            }
        } else if let Some(v) = tok.strip_prefix("daemon:") {
            if !snap.origin.to_lowercase().contains(v) {
                return false;
            }
        } else if let Some(v) = tok.strip_prefix("state:") {
            if v != "all" && snap.state.to_lowercase() != v {
                return false;
            }
        } else {
            let hay = format!(
                "{} {} {} {} {}",
                snap.origin,
                snap.session,
                snap.tool_id.as_deref().unwrap_or(""),
                snap.coords,
                snap.prompt_tail.join(" ")
            )
            .to_lowercase();
            if !hay.contains(tok) {
                return false;
            }
        }
    }
    true
}
```

- [ ] **Step 4: Run test to verify pass**

Run: `cargo test -q --lib director::scanner`
Expected: PASS (3 passed; `320`-pane O(1) rescan completes in `< 50ms`).

- [ ] **Step 5: Commit**

```bash
git add src/config/director.rs src/wm/director/mod.rs src/wm/director/types.rs src/wm/director/scanner.rs
git commit -m "feat: add DirectorState types and incremental BlockerScanner"
```

---

### Task 3: Multi-Daemon Federation (`src/wm/director/federation.rs`)

**Files:**
- Create: `src/wm/director/federation.rs`

**Interfaces:**
- Consumes: `crate::wm::director::types::{BlockerSnapshot, DaemonHealth}`, `crate::secure_fs::{private_runtime_dir, read_private_secret, validate_safe_name}`, `crate::api::JsonValue`
- Produces:
  - `pub const FEDERATION_TIMEOUT_MS: u64 = 500;`
  - `pub const BACKOFF_BASE_MS: u64 = 500;`
  - `pub const BACKOFF_MAX_MS: u64 = 30_000;`
  - `pub struct DaemonPeer { pub name: String, pub socket_path: PathBuf, pub token_path: Option<PathBuf> }`
  - `pub fn discover_daemon_peers(runtime_dir: &Path, configured: &[String]) -> Vec<DaemonPeer>`
  - `pub fn next_backoff_ms(prev_ms: u64) -> u64`
  - `pub async fn poll_peer_queue(peer: &DaemonPeer) -> Result<Vec<BlockerSnapshot>, String>`
  - `pub async fn forward_peer_rpc(peer: &DaemonPeer, method: &str, params: JsonValue) -> Result<JsonValue, String>`

- [ ] **Step 1: Write the failing unit tests (mock Unix socket + unreachable backoff)**

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_doubles_and_caps_at_30s() {
        assert_eq!(next_backoff_ms(0), 500);
        assert_eq!(next_backoff_ms(500), 1000);
        assert_eq!(next_backoff_ms(16_000), 30_000);
        assert_eq!(next_backoff_ms(30_000), 30_000);
    }

    #[test]
    fn discovers_daemons_dir_sockets_and_configured_peers() {
        let dir = crate::secure_fs::short_tempdir();
        let daemons = dir.path().join("daemons");
        std::fs::create_dir_all(&daemons).unwrap();
        let sock_a = daemons.join("alpha.sock");
        std::fs::write(&sock_a, b"").unwrap();
        let sock_b = dir.path().join("beta.sock");
        std::fs::write(&sock_b, b"").unwrap();

        let peers = discover_daemon_peers(dir.path(), &[sock_b.display().to_string()]);
        let names: Vec<&str> = peers.iter().map(|p| p.name.as_str()).collect();
        assert!(names.contains(&"alpha"), "{names:?}");
        assert!(names.contains(&"beta"), "{names:?}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn polls_mock_unix_socket_and_reports_unreachable_without_panicking() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        use tokio::net::UnixListener;

        let dir = crate::secure_fs::short_tempdir();
        let sock = dir.path().join("mockd.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        let srv = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let (r, mut w) = stream.into_split();
            let mut lines = BufReader::new(r).lines();
            let req = lines.next_line().await.unwrap().unwrap();
            assert!(req.contains("director.queue"));
            let resp = r#"{"jsonrpc":"2.0","id":1,"result":{"items":[{"origin":"local","session":"s1","pane_id":2,"pane_key":"k","coords":"D0:(W0,s1,Y2,P2)","tool_id":"pi","binding_kind":"auto","state":"blocked","blocker_kind":{"kind":"yes_no"},"password_locked":false,"read_only":false,"prompt_tail":["Proceed? [y/N]"],"prompt_hash":42,"parsed_choices":[],"blocked_since_ms":100,"snoozed_until_ms":null,"advice":[]}]}}"#;
            w.write_all(format!("{resp}\n").as_bytes()).await.unwrap();
        });

        let peer = DaemonPeer { name: "mockd".into(), socket_path: sock, token_path: None };
        let items = poll_peer_queue(&peer).await.unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].tool_id.as_deref(), Some("pi"));
        srv.await.unwrap();

        let dead = DaemonPeer { name: "dead".into(), socket_path: dir.path().join("missing.sock"), token_path: None };
        assert!(poll_peer_queue(&dead).await.is_err());
    }
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -q --lib director::federation`
Expected: FAIL — `src/wm/director/federation.rs` does not exist.

- [ ] **Step 3: Implement `src/wm/director/federation.rs`**

```rust
//! Multi-daemon federation over local Unix JSON-RPC sockets (Spec 1 §3.2).

use std::path::{Path, PathBuf};
use std::time::Duration;

use super::types::BlockerSnapshot;
use crate::api::JsonValue;
use crate::secure_fs::{read_private_secret, validate_safe_name};

pub const FEDERATION_TIMEOUT_MS: u64 = 500;
pub const BACKOFF_BASE_MS: u64 = 500;
pub const BACKOFF_MAX_MS: u64 = 30_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DaemonPeer {
    pub name: String,
    pub socket_path: PathBuf,
    pub token_path: Option<PathBuf>,
}

pub fn next_backoff_ms(prev_ms: u64) -> u64 {
    if prev_ms == 0 {
        BACKOFF_BASE_MS
    } else {
        prev_ms.saturating_mul(2).min(BACKOFF_MAX_MS)
    }
}

/// Discovers sibling sockets under `<runtime_dir>/daemons/*.sock` plus explicit configured paths.
pub fn discover_daemon_peers(runtime_dir: &Path, configured: &[String]) -> Vec<DaemonPeer> {
    let mut out = Vec::new();
    let daemons_dir = runtime_dir.join("daemons");
    if let Ok(rd) = std::fs::read_dir(&daemons_dir) {
        for entry in rd.flatten() {
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("sock") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else { continue };
            if validate_safe_name(stem).is_err() {
                continue;
            }
            let token_path = daemons_dir.join(format!("{stem}.token"));
            out.push(DaemonPeer {
                name: stem.to_string(),
                socket_path: path,
                token_path: token_path.exists().then_some(token_path),
            });
        }
    }
    for raw in configured {
        let path = PathBuf::from(raw.trim());
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else { continue };
        if validate_safe_name(stem).is_err() {
            continue;
        }
        if out.iter().any(|p| p.socket_path == path) {
            continue;
        }
        let token = path.with_extension("token");
        out.push(DaemonPeer {
            name: stem.to_string(),
            socket_path: path,
            token_path: token.exists().then_some(token),
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Queries a remote daemon's `director.queue` RPC within `FEDERATION_TIMEOUT_MS`.
pub async fn poll_peer_queue(peer: &DaemonPeer) -> Result<Vec<BlockerSnapshot>, String> {
    let result = forward_peer_rpc(
        peer,
        "director.queue",
        JsonValue::obj([("include_snoozed", JsonValue::Bool(true))]),
    )
    .await?;
    let items_val = result
        .get("items")
        .ok_or_else(|| format!("daemon '{}' director.queue missing 'items'", peer.name))?;
    serde_json::from_str(&items_val.to_json_string())
        .map_err(|e| format!("daemon '{}' invalid items payload: {e}", peer.name))
}

/// Sends a single length-bounded JSON-RPC 2.0 request over `peer.socket_path` (500ms timeout).
#[cfg(unix)]
pub async fn forward_peer_rpc(
    peer: &DaemonPeer,
    method: &str,
    params: JsonValue,
) -> Result<JsonValue, String> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixStream;

    let token = match peer.token_path.as_deref() {
        Some(p) => Some(read_private_secret(p).map_err(|e| format!("token read failed: {e}"))?),
        None => None,
    };
    let mut fields = vec![
        ("jsonrpc".to_string(), JsonValue::String("2.0".into())),
        ("id".to_string(), JsonValue::Number(1)),
        ("method".to_string(), JsonValue::String(method.into())),
        ("params".to_string(), params),
    ];
    if let Some(tok) = token {
        let tok_str = std::str::from_utf8(tok.as_bytes())
            .map_err(|_| "token file is not valid UTF-8".to_string())?
            .trim()
            .to_string();
        fields.push(("token".to_string(), JsonValue::String(tok_str)));
    }
    let line = format!("{}\n", JsonValue::obj(fields).to_json_string());
    let timeout = Duration::from_millis(FEDERATION_TIMEOUT_MS);

    tokio::time::timeout(timeout, async {
        let stream = UnixStream::connect(&peer.socket_path)
            .await
            .map_err(|e| format!("connect {}: {e}", peer.socket_path.display()))?;
        let (r, mut w) = stream.into_split();
        w.write_all(line.as_bytes())
            .await
            .map_err(|e| format!("write {}: {e}", peer.socket_path.display()))?;
        w.flush()
            .await
            .map_err(|e| format!("flush {}: {e}", peer.socket_path.display()))?;
        let mut resp_line = String::new();
        BufReader::new(r)
            .read_line(&mut resp_line)
            .await
            .map_err(|e| format!("read {}: {e}", peer.socket_path.display()))?;
        let val = JsonValue::parse(&resp_line)
            .ok_or_else(|| format!("daemon '{}' returned invalid JSON", peer.name))?;
        if let Some(err) = val.get("error") {
            let msg = err
                .get("message")
                .and_then(JsonValue::as_str)
                .unwrap_or("remote RPC error");
            return Err(format!("daemon '{}': {msg}", peer.name));
        }
        val.get("result")
            .cloned()
            .ok_or_else(|| format!("daemon '{}' response missing 'result'", peer.name))
    })
    .await
    .map_err(|_| format!("daemon '{}' timed out after {FEDERATION_TIMEOUT_MS}ms", peer.name))?
}

#[cfg(not(unix))]
pub async fn forward_peer_rpc(
    peer: &DaemonPeer,
    _method: &str,
    _params: JsonValue,
) -> Result<JsonValue, String> {
    Err(format!("unix socket federation unsupported for '{}'", peer.name))
}
```
Add `pub mod federation;` to `src/wm/director/mod.rs` and append tests from Step 1.

- [ ] **Step 4: Run test to verify pass**

Run: `cargo test -q --lib director::federation`
Expected: PASS (3 passed).

- [ ] **Step 5: Commit**

```bash
git add src/wm/director/federation.rs src/wm/director/mod.rs
git commit -m "feat: add multi-daemon federation socket poller with backoff"
```

---

### Task 4: Wire `BiltermConfig`, `Action`, `WindowManager` (`<= 5` lines in `wm/mod.rs`), `ToolRegistryOp` & `DirectorOp`

**Files:**
- Create: `src/wm/tool_registry/op.rs`
- Create: `src/wm/director/op.rs`
- Create: `src/wm/director/apply.rs`
- Modify: `src/config/mod.rs` (`pub mod tools; pub mod director;`, fields on `BiltermConfig`)
- Modify: `src/action.rs` (`Action::ToolRegistry(ToolRegistryOp)`, `Action::Director(DirectorOp)`, `colon_form_or_summary` arms)
- Modify: `src/wm/mod.rs` (**exact 5 lines added**)
- Modify: `src/wm/agent_state.rs` (1 line inside `tick_agent_ui`)
- Modify: `src/wm/pty_drain.rs` (1 line marking `self.director.mark_active_dirty()` when `out.changed`)
- Modify: `src/wm/z_stack.rs` (1 match arm for `Modal::DirectorConsole`)
- Modify: `src/wm/overlays.rs` (1 match arm `| Modal::DirectorConsole`)

**Interfaces:**
- Consumes: Tasks 1–3
- Produces:
  - `ToolRegistryOp`: `Register { tool: ToolDescriptor }`, `Unregister { id: String }`, `List`, `Bind { pane_id: Option<PaneId>, tool_id: String, registered_by: String }`, `Unbind { pane_id: Option<PaneId> }`, `Status`
  - `DirectorOp`: `Open`, `Close`, `Toggle`, `Status`, `Queue { filter: Option<String>, include_snoozed: bool }`, `Inspect { key: PaneTargetKey }`, `Unblock { key: PaneTargetKey, choice: Option<String>, text: Option<String>, force_echo_lock: bool }`, `BatchUnblock { keys: Vec<PaneTargetKey>, choice: String }`, `Snooze { key: PaneTargetKey, secs: Option<u64> }`, `SetAdvice { target: PaneTargetKey, prompt_hash: u64, proposals: Vec<AdviceProposal> }`
  - `WindowManager::director(&self) -> &DirectorState`
  - `WindowManager::director_mut(&mut self) -> &mut DirectorState`
  - `WindowManager::is_director_console_visible(&self) -> bool`
  - `WindowManager::tool_registry_apply(&mut self, op: ToolRegistryOp) -> Result<String, String>`
  - `WindowManager::director_apply(&mut self, op: DirectorOp) -> Result<String, String>`
  - `WindowManager::refresh_director_snapshots(&mut self, force_all: bool)`
  - `WindowManager::tick_director(&mut self, now: Instant) -> bool`
  - `WindowManager::director_on_pane_removed(&mut self, id: PaneId)`

- [ ] **Step 1: Write the failing unit tests in `src/wm/director/apply.rs`**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::Action;
    use crate::wm::WindowManager;

    #[test]
    fn batch_unblock_refuses_password_locked_and_read_only_panes() {
        let mut wm = WindowManager::new_headless(24, 80);
        let id = wm.active_pane_id();
        wm.pane_mut(id).unwrap().process_pty_output(b"[sudo] password for root:\r\n");
        wm.pane_mut(id).unwrap().set_read_only(true);
        wm.refresh_director_snapshots(true);

        let key = ("local".to_string(), wm.config().history_session.clone(), id);
        wm.director_mut().snapshots.insert(key.clone(), BlockerSnapshot {
            origin: "local".into(),
            session: wm.config().history_session.clone(),
            pane_id: id,
            pane_key: wm.pane_key(id).unwrap_or_default(),
            coords: "D0:(W0,main,Y1,P1)".into(),
            tool_id: None,
            binding_kind: "auto".into(),
            state: "blocked".into(),
            blocker_kind: BlockerKind::SudoPassword,
            password_locked: true,
            read_only: true,
            prompt_tail: vec!["[sudo] password for root:".into()],
            prompt_hash: 1,
            parsed_choices: vec![],
            blocked_since_ms: 1,
            snoozed_until_ms: None,
            advice: vec![],
        });

        let err = wm.director_apply(DirectorOp::BatchUnblock {
            keys: vec![key.clone()],
            choice: "y".into(),
        }).unwrap_err();
        assert!(err.contains("refused"), "{err}");

        let err_single = wm.director_apply(DirectorOp::Unblock {
            key,
            choice: Some("y".into()),
            text: None,
            force_echo_lock: false,
        }).unwrap_err();
        assert!(err_single.contains("PROT") || err_single.contains("ECHO"), "{err_single}");
    }

    #[test]
    fn modal_director_console_toggle_is_mutually_exclusive() {
        let mut wm = WindowManager::new_headless(24, 80);
        wm.apply(Action::HelpToggle).unwrap();
        assert!(wm.is_help_visible());
        wm.apply(Action::Director(DirectorOp::Open)).unwrap();
        assert!(wm.is_director_console_visible());
        assert!(!wm.is_help_visible(), "Modal::DirectorConsole must replace Help");
        wm.apply(Action::Director(DirectorOp::Toggle)).unwrap();
        assert!(!wm.is_director_console_visible());
    }
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -q --lib director::apply`
Expected: FAIL — `Action::Director`, `DirectorOp`, and `Modal::DirectorConsole` do not exist.

- [ ] **Step 3: Implement `op.rs` files, `apply.rs`, and wire config/action/`wm/mod.rs`**

`src/wm/tool_registry/op.rs`:
```rust
//! Action operations for `ToolRegistry`.

use serde::{Deserialize, Serialize};
use super::types::ToolDescriptor;
use crate::pane::PaneId;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ToolRegistryOp {
    Register { tool: ToolDescriptor },
    Unregister { id: String },
    List,
    Bind { pane_id: Option<PaneId>, tool_id: String, registered_by: String },
    Unbind { pane_id: Option<PaneId> },
    Status,
}

impl ToolRegistryOp {
    pub fn colon_form(&self) -> String {
        match self {
            Self::Register { tool } => format!(":tool register {}", tool.id),
            Self::Unregister { id } => format!(":tool unregister {id}"),
            Self::List => ":tool list".to_string(),
            Self::Bind { pane_id, tool_id, .. } => match pane_id {
                Some(p) => format!(":tool bind {p} {tool_id}"),
                None => format!(":tool bind {tool_id}"),
            },
            Self::Unbind { pane_id } => match pane_id {
                Some(p) => format!(":tool unbind {p}"),
                None => ":tool unbind".to_string(),
            },
            Self::Status => ":tool status".to_string(),
        }
    }
}
```

`src/wm/director/op.rs`:
```rust
//! Action operations for `DirectorState` and `Modal::DirectorConsole`.

use serde::{Deserialize, Serialize};
use super::types::{AdviceProposal, PaneTargetKey};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum DirectorOp {
    Open,
    Close,
    Toggle,
    Status,
    Queue { filter: Option<String>, include_snoozed: bool },
    Inspect { key: PaneTargetKey },
    Unblock { key: PaneTargetKey, choice: Option<String>, text: Option<String>, force_echo_lock: bool },
    BatchUnblock { keys: Vec<PaneTargetKey>, choice: String },
    Snooze { key: PaneTargetKey, secs: Option<u64> },
    SetAdvice { target: PaneTargetKey, prompt_hash: u64, proposals: Vec<AdviceProposal> },
}

impl DirectorOp {
    pub fn colon_form(&self) -> String {
        match self {
            Self::Open => ":director".to_string(),
            Self::Close => ":director close".to_string(),
            Self::Toggle => ":unblock".to_string(),
            Self::Status => ":director status".to_string(),
            Self::Queue { .. } => ":director queue".to_string(),
            Self::Inspect { key } => format!(":director inspect {}:{}:{}", key.0, key.1, key.2),
            Self::Unblock { key, choice, .. } => match choice {
                Some(c) => format!(":director unblock {}:{}:{} {c}", key.0, key.1, key.2),
                None => format!(":director unblock {}:{}:{}", key.0, key.1, key.2),
            },
            Self::BatchUnblock { .. } => ":director batch".to_string(),
            Self::Snooze { key, secs } => format!(":director snooze {}:{}:{} {}", key.0, key.1, key.2, secs.unwrap_or(300)),
            Self::SetAdvice { target, .. } => format!(":director advice {}:{}:{}", target.0, target.1, target.2),
        }
    }
}
```

`src/wm/director/apply.rs`:
```rust
//! `WindowManager` encapsulated methods for `DirectorState` and `ToolRegistry`.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use super::op::DirectorOp;
use super::types::BlockerSnapshot;
use super::DirectorState;
use crate::pane::{CompositePane, PaneId};
use crate::wm::tool_registry::op::ToolRegistryOp;
use crate::wm::{Modal, WindowManager};

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

impl WindowManager {
    pub fn director(&self) -> &DirectorState {
        &self.director
    }

    pub fn director_mut(&mut self) -> &mut DirectorState {
        &mut self.director
    }

    pub fn is_director_console_visible(&self) -> bool {
        matches!(self.modal, Modal::DirectorConsole)
    }

    pub fn director_on_pane_removed(&mut self, id: PaneId) {
        self.director.tools.remove_pane(id);
        let session = self.config.history_session.clone();
        let key = ("local".to_string(), session, id);
        self.director.snapshots.remove(&key);
        self.director.scanner.forget_key(&key);
        self.director.console.multi_select.remove(&key);
    }

    pub fn tick_director(&mut self, _now: Instant) -> bool {
        if !self.config.director.enabled {
            return false;
        }
        let now_ms = now_epoch_ms();
        let interval = self.config.director.sweep_interval_ms;
        let due = now_ms.saturating_sub(self.director.scanner.last_sweep_ms) >= interval;
        if !self.director.dirty_active && !due {
            return false;
        }
        let before = self.director.snapshots.len();
        self.refresh_director_snapshots(false);
        self.director.dirty_active = false;
        self.is_director_console_visible() && (due || self.director.snapshots.len() != before)
    }

    /// Scans active `self.panes` and a bounded batch (or all, when `force_all`) of parked
    /// `self.window_manage.background_sessions`.
    pub fn refresh_director_snapshots(&mut self, force_all: bool) {
        let now_ms = now_epoch_ms();
        let active_session = self.config.history_session.clone();
        let mut live_local = BTreeSet::new();

        for (&id, pane) in &self.panes {
            let key = ("local".to_string(), active_session.clone(), id);
            live_local.insert(key.clone());
            if !force_all && !self.director.scanner.stamp_changed(&key, pane) {
                continue;
            }
            let pk = self.pane_key(id).unwrap_or_default();
            let coords = self
                .coord_of(id)
                .and_then(|c| c.format(crate::wm::coordinates::CoordDisplayStyle::DaemonTuple))
                .unwrap_or_else(|| format!("D0:(W0,{active_session},Y{id},P{id})"));
            let prev = self.director.snapshots.get(&key);
            match self.director.scanner.scan_if_changed(
                &mut self.director.tools,
                key.clone(),
                pane,
                pk,
                coords,
                now_ms,
                prev,
            ) {
                Some(snap) => {
                    self.director.snapshots.insert(key, snap);
                }
                None => {
                    self.director.snapshots.remove(&key);
                }
            }
        }

        let session_names: Vec<String> = self.window_manage.background_sessions.keys().cloned().collect();
        let range = if force_all {
            0..session_names.len()
        } else {
            self.director
                .scanner
                .next_parked_slice(session_names.len(), self.config.director.sweep_batch_sessions)
        };
        for s_name in &session_names[range] {
            let Some(bg) = self.window_manage.background_sessions.get(s_name) else { continue };
            for (&id, pane) in &bg.panes {
                let key = ("local".to_string(), s_name.clone(), id);
                live_local.insert(key.clone());
                if !force_all && !self.director.scanner.stamp_changed(&key, pane) {
                    continue;
                }
                let coords = format!("D0:(W0,{s_name},Y{id},P{id})");
                let prev = self.director.snapshots.get(&key);
                match self.director.scanner.scan_if_changed(
                    &mut self.director.tools,
                    key.clone(),
                    pane,
                    format!("parked.{s_name}.{id}"),
                    coords,
                    now_ms,
                    prev,
                ) {
                    Some(snap) => {
                        self.director.snapshots.insert(key, snap);
                    }
                    None => {
                        self.director.snapshots.remove(&key);
                    }
                }
            }
        }

        if force_all {
            self.director.snapshots.retain(|k, _| k.0 != "local" || live_local.contains(k));
            self.director.scanner.retain_origin_keys("local", &live_local);
        }
        self.director.scanner.last_sweep_ms = now_ms;
    }

    pub fn tool_registry_apply(&mut self, op: ToolRegistryOp) -> Result<String, String> {
        let out = match op {
            ToolRegistryOp::Register { tool } => {
                let id = tool.id.clone();
                self.director.tools.register_runtime(tool)?;
                serde_json::json!({ "status": "registered", "id": id }).to_string()
            }
            ToolRegistryOp::Unregister { id } => {
                let removed = self.director.tools.unregister_runtime(&id)?;
                serde_json::json!({ "status": if removed { "unregistered" } else { "not_found" }, "id": id }).to_string()
            }
            ToolRegistryOp::List => {
                let items: Vec<_> = self.director.tools.list().into_iter().cloned().collect();
                serde_json::to_string(&serde_json::json!({ "tools": items }))
                    .map_err(|e| e.to_string())?
            }
            ToolRegistryOp::Bind { pane_id, tool_id, registered_by } => {
                let pid = pane_id.unwrap_or_else(|| self.active_pane_id());
                self.director.tools.bind_pinned(pid, &tool_id, registered_by, BTreeMap::new())?;
                serde_json::json!({ "status": "bound", "pane_id": pid, "tool_id": tool_id }).to_string()
            }
            ToolRegistryOp::Unbind { pane_id } => {
                let pid = pane_id.unwrap_or_else(|| self.active_pane_id());
                let removed = self.director.tools.unbind(pid);
                serde_json::json!({ "status": if removed { "unbound" } else { "not_bound" }, "pane_id": pid }).to_string()
            }
            ToolRegistryOp::Status => serde_json::json!({
                "total": self.director.tools.list().len(),
                "runtime": self.director.tools.runtime_count(),
            })
            .to_string(),
        };
        self.set_command_data(out.clone());
        Ok(out)
    }

    pub fn director_apply(&mut self, op: DirectorOp) -> Result<String, String> {
        let now_ms = now_epoch_ms();
        let out = match op {
            DirectorOp::Open => {
                self.refresh_director_snapshots(true);
                self.modal = Modal::DirectorConsole;
                serde_json::json!({ "open": true }).to_string()
            }
            DirectorOp::Close => {
                if matches!(self.modal, Modal::DirectorConsole) {
                    self.modal = Modal::None;
                }
                serde_json::json!({ "open": false }).to_string()
            }
            DirectorOp::Toggle => {
                if self.is_director_console_visible() {
                    self.modal = Modal::None;
                } else {
                    self.refresh_director_snapshots(true);
                    self.modal = Modal::DirectorConsole;
                }
                serde_json::json!({ "open": self.is_director_console_visible() }).to_string()
            }
            DirectorOp::Status => {
                let count = self.director.queue_sorted("", now_ms, false).len();
                serde_json::json!({
                    "open": self.is_director_console_visible(),
                    "blocked_count": count,
                    "total_snapshots": self.director.snapshots.len(),
                    "daemons": self.director.daemon_health,
                })
                .to_string()
            }
            DirectorOp::Queue { filter, include_snoozed } => {
                self.refresh_director_snapshots(true);
                let f = filter.unwrap_or_default();
                let items: Vec<&BlockerSnapshot> = self.director.queue_sorted(&f, now_ms, include_snoozed);
                serde_json::to_string(&serde_json::json!({
                    "items": items,
                    "daemons": self.director.daemon_health,
                }))
                .map_err(|e| e.to_string())?
            }
            DirectorOp::Inspect { key } => {
                let snap = self
                    .director
                    .snapshots
                    .get(&key)
                    .ok_or_else(|| format!("snapshot not found for {}:{}:{}", key.0, key.1, key.2))?;
                serde_json::to_string(snap).map_err(|e| e.to_string())?
            }
            DirectorOp::Unblock { key, choice, text, force_echo_lock } => {
                let payload = match (text, choice) {
                    (Some(t), _) => format!("{t}\r"),
                    (None, Some(c)) => {
                        if let Some(snap) = self.director.snapshots.get(&key)
                            && let Some(m) = snap.parsed_choices.iter().find(|p| p.key.eq_ignore_ascii_case(&c))
                        {
                            m.payload.clone()
                        } else {
                            format!("{c}\r")
                        }
                    }
                    (None, None) => return Err("unblock requires 'choice' or 'text'".to_string()),
                };
                self.send_unblock_payload(&key, payload.as_bytes(), force_echo_lock)?;
                serde_json::json!({ "status": "sent", "origin": key.0, "session": key.1, "pane_id": key.2 }).to_string()
            }
            DirectorOp::BatchUnblock { keys, choice } => {
                let payload = format!("{choice}\r");
                let mut sent = Vec::new();
                let mut refused = Vec::new();
                for k in keys {
                    match self.send_unblock_payload(&k, payload.as_bytes(), false) {
                        Ok(()) => sent.push(format!("{}:{}:{}", k.0, k.1, k.2)),
                        Err(e) => refused.push(format!("{}:{}:{}: {e}", k.0, k.1, k.2)),
                    }
                }
                if !refused.is_empty() && sent.is_empty() {
                    return Err(format!("batch unblock refused: {}", refused.join("; ")));
                }
                serde_json::json!({ "sent": sent, "refused": refused }).to_string()
            }
            DirectorOp::Snooze { key, secs } => {
                let dur = secs.unwrap_or(self.config.director.snooze_default_secs);
                let snap = self
                    .director
                    .snapshots
                    .get_mut(&key)
                    .ok_or_else(|| format!("snapshot not found for {}:{}:{}", key.0, key.1, key.2))?;
                snap.snoozed_until_ms = Some(now_ms.saturating_add(dur.saturating_mul(1000)));
                serde_json::json!({ "status": "snoozed", "secs": dur }).to_string()
            }
            DirectorOp::SetAdvice { target, prompt_hash, proposals } => {
                self.director.set_advice(&target, prompt_hash, proposals)?;
                serde_json::json!({ "status": "advice_attached" }).to_string()
            }
        };
        self.set_command_data(out.clone());
        Ok(out)
    }

    fn send_unblock_payload(
        &mut self,
        key: &super::types::PaneTargetKey,
        bytes: &[u8],
        force_echo_lock: bool,
    ) -> Result<(), String> {
        if key.0 != "local" {
            return Err(format!(
                "federated unblock for '{}' requires daemon RPC forwarding",
                key.0
            ));
        }
        let active_session = self.config.history_session.clone();
        let pane: &mut CompositePane = if key.1 == active_session {
            self.panes
                .get_mut(&key.2)
                .ok_or_else(|| format!("pane #{} not found in active session", key.2))?
        } else {
            self.window_manage
                .background_sessions
                .get_mut(&key.1)
                .and_then(|bg| bg.panes.get_mut(&key.2))
                .ok_or_else(|| format!("parked pane {}:{} not found", key.1, key.2))?
        };
        if pane.is_read_only() {
            return Err("refused: pane is read-only (PROT)".to_string());
        }
        if pane.is_injection_password_locked() && !force_echo_lock {
            return Err("refused: pane is password-locked (!ECHO LOCK)".to_string());
        }
        pane.write_to_pty(bytes).map_err(|e| e.to_string())
    }
}
```
Update `src/wm/director/mod.rs` to declare `pub mod op; pub mod federation; mod apply;` and `src/wm/tool_registry/mod.rs` to declare `pub mod op;`.

Minimal edits to existing files:
- `src/config/mod.rs`: add `pub mod director; pub mod tools;` at top; add `#[serde(default, skip_serializing_if = "tools::ToolsSection::is_empty")] pub tools: tools::ToolsSection,` and `#[serde(default)] pub director: director::DirectorConfig,` to `BiltermConfig` and `Default`.
- `src/action.rs`: add `ToolRegistry(crate::wm::tool_registry::op::ToolRegistryOp),` and `Director(crate::wm::director::op::DirectorOp),` to `Action`, plus `Self::ToolRegistry(op) => op.colon_form(),` and `Self::Director(op) => op.colon_form(),` in `colon_form_or_summary`.
- `src/wm/mod.rs` (**exact 5 lines added**):
  1. `pub mod tool_registry; pub mod director;`
  2. `    DirectorConsole,` (inside `enum Modal`)
  3. `    director: director::DirectorState,` (inside `struct WindowManager`)
  4. `            director: director::DirectorState::default(),` (inside `from_initial_pane`)
  5. `        self.director_on_pane_removed(target_id);` (inside `remove_pane`)
- `src/wm/agent_state.rs`: inside `tick_agent_ui`, include `| self.tick_director(now)` in `let traffic = ...`.
- `src/wm/pty_drain.rs`: right before returning `out`, add `if out.changed { self.director.mark_active_dirty(); }`.
- `src/wm/z_stack.rs`: add arm `super::Modal::DirectorConsole => (workspace_area.width.saturating_sub(4).clamp(60, 140).min(workspace_area.width), workspace_area.height.saturating_sub(2).clamp(12, 36).min(workspace_area.height)),`.
- `src/wm/overlays.rs`: add `| Modal::DirectorConsole` alongside `| Modal::TmuxManager { .. }`.

- [ ] **Step 4: Verify tests and line budget**

Run: `cargo test -q --lib tool_registry && cargo test -q --lib director && wc -l src/wm/mod.rs`
Expected: PASS; `src/wm/mod.rs` is `1156` lines (`<= 1200`, `+5` lines).

- [ ] **Step 5: Commit**

```bash
git add src/config/mod.rs src/action.rs src/wm/tool_registry/mod.rs src/wm/tool_registry/op.rs src/wm/director/mod.rs src/wm/director/op.rs src/wm/director/apply.rs src/wm/mod.rs src/wm/agent_state.rs src/wm/pty_drain.rs src/wm/z_stack.rs src/wm/overlays.rs
git commit -m "feat: wire DirectorState, ToolRegistryOp, DirectorOp, and Modal::DirectorConsole"
```

---

### Task 5: Split-Pane Unblock Console UI, Key/Mouse Handling, `Ctrl+X Home` & Menu Entry

**Files:**
- Create: `src/ui/director_console.rs`
- Create: `src/input/director_console.rs`
- Modify: `src/ui/mod.rs` (`+2` lines)
- Modify: `src/input/mod.rs` (`+4` lines)
- Modify: `src/input/modal_palette.rs` (`+1` line)
- Modify: `src/input/mouse_wm.rs` (`+4` lines)
- Modify: `src/input/keymap_tables.rs` (`+1` line: `KeyCode::Home => Action::Director(DirectorOp::Toggle)`)
- Modify: `src/ui/menu_model.rs` (add `"Director Console"` -> `":director"`)

**Interfaces:**
- Consumes: `WindowManager::is_director_console_visible`, `director()`, `director_mut()`, `director_apply()`, `focus_and_raise()`, `switch_session()`
- Produces:
  - `src/ui/director_console.rs`: `pub const MIN_AREA: (u16, u16) = (48, 10);`, `pub fn render_director_console(wm: &WindowManager, workspace_area: Rect, cfg: &BiltermConfig, palette: &ThemePalette, glyphs: &GlyphSet, buf: &mut Buffer)`
  - `src/input/director_console.rs`: `pub fn handle_director_console_key(wm: &mut WindowManager, key: KeyEvent) -> Result<Option<AppAction>>`, `pub fn handle_director_console_paste(wm: &mut WindowManager, text: &str)`, `pub fn handle_director_console_mouse(wm: &mut WindowManager, mouse: MouseEvent, modal_outer: Rect) -> Option<AppAction>`

- [ ] **Step 1: Write the failing snapshot & key-handling tests**

In `src/ui/director_console.rs`:
```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::wm::director::{AdviceAction, AdviceProposal, BlockerSnapshot};
    use crate::wm::tool_registry::{BlockerKind, RiskClass};
    use crate::wm::WindowManager;
    use ratatui::buffer::Buffer;

    #[test]
    fn renders_split_pane_queue_context_locks_and_advice_card() {
        let mut wm = WindowManager::new_headless(30, 120);
        wm.director_mut().snapshots.insert(
            ("local".into(), "main".into(), 1),
            BlockerSnapshot {
                origin: "local".into(),
                session: "main".into(),
                pane_id: 1,
                pane_key: "k1".into(),
                coords: "D0:(W0,main,Y1,P1)".into(),
                tool_id: Some("grok-build".into()),
                binding_kind: "auto".into(),
                state: "blocked".into(),
                blocker_kind: BlockerKind::McpPermission,
                password_locked: true,
                read_only: true,
                prompt_tail: vec!["Allow MCP call?".into(), "1. Allow once".into()],
                prompt_hash: 99,
                parsed_choices: vec![crate::wm::director::PromptChoice {
                    key: "1".into(),
                    label: "Allow once".into(),
                    payload: "1\r".into(),
                    risk_hint: "safe_read".into(),
                }],
                blocked_since_ms: 1000,
                snoozed_until_ms: None,
                advice: vec![AdviceProposal {
                    id: "a1".into(),
                    rank: 1,
                    action: AdviceAction::SendChoice("1".into()),
                    payload: "1".into(),
                    confidence: 0.95,
                    risk_class: RiskClass::SafeRead,
                    rationale: "Read-only query".into(),
                    source: "advisor".into(),
                    created_at_ms: 1000,
                }],
            },
        );
        wm.director_apply(crate::wm::director::op::DirectorOp::Open).unwrap();
        let area = Rect::new(0, 0, 120, 30);
        let mut buf = Buffer::empty(area);
        let cfg = wm.config();
        render_director_console(&wm, area, cfg, &cfg.palette(), &cfg.glyph_set(), &mut buf);
        let snap = crate::ui::buffer_to_snapshot_string(&buf);
        assert!(snap.contains("DIRECTOR CONSOLE"), "{snap}");
        assert!(snap.contains("grok-build"), "{snap}");
        assert!(snap.contains("[MCP]"), "{snap}");
        assert!(snap.contains("!ECHO LOCK"), "{snap}");
        assert!(snap.contains("PROT"), "{snap}");
        assert!(snap.contains("Read-only query"), "{snap}");
    }
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -q --lib ui::director_console`
Expected: FAIL — module `ui::director_console` does not exist.

- [ ] **Step 3: Implement `src/ui/director_console.rs` and `src/input/director_console.rs`**

`src/ui/director_console.rs`:
```rust
//! Split-pane Central Unblock Command Console (`Modal::DirectorConsole`, Spec 1 §4.1).

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};

use crate::config::BiltermConfig;
use crate::ui::glyphs::GlyphSet;
use crate::ui::occlusion::occlude_rect;
use crate::ui::theme::ThemePalette;
use crate::wm::WindowManager;

pub const MIN_AREA: (u16, u16) = (48, 10);

fn format_age(now_ms: u64, since_ms: u64) -> String {
    let secs = now_ms.saturating_sub(since_ms) / 1000;
    if secs >= 3600 {
        format!("{}h{}m", secs / 3600, (secs % 3600) / 60)
    } else if secs >= 60 {
        format!("{}m{:02}s", secs / 60, secs % 60)
    } else {
        format!("{secs}s")
    }
}

fn put_line(buf: &mut Buffer, x: u16, y: u16, max_w: u16, text: &str, style: Style) {
    if max_w == 0 {
        return;
    }
    let truncated: String = text.chars().take(usize::from(max_w)).collect();
    buf.set_stringn(x, y, truncated, usize::from(max_w), style);
}

pub fn render_director_console(
    wm: &WindowManager,
    workspace_area: Rect,
    _cfg: &BiltermConfig,
    palette: &ThemePalette,
    _glyphs: &GlyphSet,
    buf: &mut Buffer,
) {
    if !wm.is_director_console_visible()
        || workspace_area.width < MIN_AREA.0
        || workspace_area.height < MIN_AREA.1
    {
        return;
    }
    let Some(outer) = wm.active_modal_rect(workspace_area) else { return };
    occlude_rect(buf, outer);

    let bg = palette.window_frame_bg;
    let fg = palette.text_fg.unwrap_or(palette.title_fg);
    let border = Style::default().fg(palette.active_border_fg).bg(bg);
    let base = Style::default().fg(fg).bg(bg);
    let sel_style = Style::default().fg(Color::Black).bg(palette.active_border_fg).add_modifier(Modifier::BOLD);
    let warn_style = Style::default().fg(Color::Black).bg(Color::Rgb(255, 190, 60)).add_modifier(Modifier::BOLD);

    // Fill background and draw simple border frame.
    for y in outer.y..outer.bottom() {
        for x in outer.x..outer.right() {
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.set_symbol(" ").set_style(base);
            }
        }
    }
    for x in outer.x..outer.right() {
        buf[(x, outer.y)].set_symbol("═").set_style(border);
        buf[(x, outer.bottom() - 1)].set_symbol("═").set_style(border);
    }
    for y in outer.y..outer.bottom() {
        buf[(outer.x, y)].set_symbol("║").set_style(border);
        buf[(outer.right() - 1, y)].set_symbol("║").set_style(border);
    }
    buf[(outer.x, outer.y)].set_symbol("╔").set_style(border);
    buf[(outer.right() - 1, outer.y)].set_symbol("╗").set_style(border);
    buf[(outer.x, outer.bottom() - 1)].set_symbol("╚").set_style(border);
    buf[(outer.right() - 1, outer.bottom() - 1)].set_symbol("╝").set_style(border);

    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let st = &wm.director().console;
    let items = wm.director().queue_sorted(&st.filter, now_ms, false);
    let daemon_warns = wm
        .director()
        .daemon_health()
        .iter()
        .filter(|(_, h)| matches!(h, crate::wm::director::DaemonHealth::Unreachable { .. }))
        .count();
    let title = if daemon_warns > 0 {
        format!(" DIRECTOR CONSOLE ({}) [{} daemon down] ", items.len(), daemon_warns)
    } else {
        format!(" DIRECTOR CONSOLE ({}) ", items.len())
    };
    put_line(buf, outer.x + 2, outer.y, outer.width.saturating_sub(4), &title, border.add_modifier(Modifier::BOLD));

    let inner = Rect::new(
        outer.x + 1,
        outer.y + 1,
        outer.width.saturating_sub(2),
        outer.height.saturating_sub(2),
    );
    let footer_y = inner.bottom() - 1;
    let left_w = (inner.width * 42 / 100).max(20).min(inner.width.saturating_sub(20));
    let div_x = inner.x + left_w;
    let right_x = div_x + 1;
    let right_w = inner.right().saturating_sub(right_x);

    for y in inner.y..footer_y {
        buf[(div_x, y)].set_symbol("│").set_style(border);
    }

    // Left header / filter bar.
    let filter_line = if st.filter_active {
        format!("Filter: /{}_", st.filter)
    } else if !st.filter.is_empty() {
        format!("Filter: {}", st.filter)
    } else {
        "/ filter  Space multi  1-9/y/n".to_string()
    };
    put_line(buf, inner.x, inner.y, left_w, &filter_line, base.add_modifier(Modifier::DIM));

    let selected = st.selected.min(items.len().saturating_sub(1));
    let queue_rows = usize::from(footer_y.saturating_sub(inner.y + 1));
    for (i, snap) in items.iter().take(queue_rows).enumerate() {
        let mark = if st.multi_select.contains(&snap.target_key()) { "*" } else { " " };
        let tool = snap.tool_id.as_deref().unwrap_or("shell");
        let star = if !snap.advice.is_empty() { " [★]" } else { "" };
        let age = format_age(now_ms, snap.blocked_since_ms);
        let row = format!(
            "{mark}[{}] {} {}/{} {} {}{star}",
            i + 1,
            tool,
            snap.session,
            snap.coords,
            age,
            snap.blocker_kind.badge()
        );
        let sty = if i == selected { sel_style } else { base };
        put_line(buf, inner.x, inner.y + 1 + i as u16, left_w, &row, sty);
    }

    // Right pane: prompt tail, lock banners, parsed choices, advice card, inline reply bar.
    if let Some(snap) = items.get(selected) {
        let mut y = inner.y;
        let hdr = format!("{} | {} | {} | hash:{:016x}", snap.origin, snap.session, snap.coords, snap.prompt_hash);
        put_line(buf, right_x, y, right_w, &hdr, border);
        y += 1;
        if (snap.password_locked || snap.read_only) && y < footer_y {
            let mut flags = Vec::new();
            if snap.password_locked {
                flags.push("!ECHO LOCK");
            }
            if snap.read_only {
                flags.push("PROT");
            }
            put_line(buf, right_x, y, right_w, &format!(" {} ", flags.join(" | ")), warn_style);
            y += 1;
        }
        let reserved = 3u16 + u16::from(!snap.advice.is_empty()) + u16::from(st.reply_open);
        let tail_h = footer_y.saturating_sub(y + reserved);
        let skip = st.detail_scroll.min(snap.prompt_tail.len().saturating_sub(1));
        for line in snap.prompt_tail.iter().skip(skip).take(usize::from(tail_h)) {
            put_line(buf, right_x, y, right_w, line, base);
            y += 1;
        }
        if let Some(adv) = snap.advice.first() && y < footer_y {
            let pct = (adv.confidence.clamp(0.0, 1.0) * 100.0).round() as u8;
            let card = format!("★ {} ({}%) — {}", adv.source, pct, adv.rationale);
            put_line(buf, right_x, y, right_w, &card, sel_style);
            y += 1;
        }
        if y < footer_y {
            let opts: String = snap
                .parsed_choices
                .iter()
                .map(|c| format!("[{}] {} ", c.key, c.label))
                .collect();
            let line = if opts.is_empty() { "[r] reply  [i] Ctrl-C  [s] snooze".to_string() } else { opts };
            put_line(buf, right_x, y, right_w, &line, border);
            y += 1;
        }
        if st.reply_open && y < footer_y {
            put_line(buf, right_x, y, right_w, &format!("Reply> {}_", st.reply_text), sel_style);
        }
    } else {
        put_line(buf, right_x, inner.y + 1, right_w, "No blocked sessions.", base);
    }

    let help = st
        .last_message
        .clone()
        .unwrap_or_else(|| "1-9/y/n send  r reply  Space sel  Ctrl+Enter batch  s snooze  i interrupt  Enter jump  Esc close".to_string());
    put_line(buf, inner.x, footer_y, inner.width, &help, border);
}
```
Append the `#[cfg(test)] mod tests` block from Step 1 to `src/ui/director_console.rs`.

`src/input/director_console.rs`:
```rust
//! Key, paste, and mouse routing for `Modal::DirectorConsole` (Spec 1 §4.1).

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use crate::action::Action;
use crate::error::Result;
use crate::input::AppAction;
use crate::wm::director::op::DirectorOp;
use crate::wm::WindowManager;

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn selected_key(wm: &WindowManager) -> Option<crate::wm::director::PaneTargetKey> {
    let filter = &wm.director().console.filter;
    let items = wm.director().queue_sorted(filter, now_ms(), false);
    if items.is_empty() {
        return None;
    }
    let idx = wm.director().console.selected.min(items.len() - 1);
    Some(items[idx].target_key())
}

pub fn handle_director_console_paste(wm: &mut WindowManager, text: &str) {
    let clean: String = crate::vt::sanitize_paste_bytes(text)
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    let st = &mut wm.director_mut().console;
    if st.reply_open {
        st.reply_text.push_str(&clean);
    } else if st.filter_active {
        st.filter.push_str(&clean);
        st.selected = 0;
    }
}

pub fn handle_director_console_key(
    wm: &mut WindowManager,
    key: KeyEvent,
) -> Result<Option<AppAction>> {
    if wm.director().console.reply_open {
        match key.code {
            KeyCode::Esc => {
                wm.director_mut().console.reply_open = false;
                wm.director_mut().console.reply_text.clear();
            }
            KeyCode::Enter => {
                let text = std::mem::take(&mut wm.director_mut().console.reply_text);
                wm.director_mut().console.reply_open = false;
                if let Some(target) = selected_key(wm) {
                    let res = wm.director_apply(DirectorOp::Unblock {
                        key: target,
                        choice: None,
                        text: Some(text),
                        force_echo_lock: false,
                    });
                    wm.director_mut().console.last_message = Some(match res {
                        Ok(_) => "Reply sent".into(),
                        Err(e) => e,
                    });
                }
            }
            KeyCode::Backspace => {
                wm.director_mut().console.reply_text.pop();
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                wm.director_mut().console.reply_text.push(c);
            }
            _ => {}
        }
        return Ok(Some(AppAction::Handled));
    }

    if wm.director().console.filter_active {
        match key.code {
            KeyCode::Esc | KeyCode::Enter => {
                wm.director_mut().console.filter_active = false;
            }
            KeyCode::Backspace => {
                wm.director_mut().console.filter.pop();
                wm.director_mut().console.selected = 0;
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                wm.director_mut().console.filter.push(c);
                wm.director_mut().console.selected = 0;
            }
            _ => {}
        }
        return Ok(Some(AppAction::Handled));
    }

    match (key.modifiers, key.code) {
        (_, KeyCode::Esc | KeyCode::Char('q')) => {
            wm.apply(Action::Director(DirectorOp::Close))?;
        }
        (_, KeyCode::Char('/')) => {
            wm.director_mut().console.filter_active = true;
        }
        (_, KeyCode::Up | KeyCode::Char('k')) => {
            let st = &mut wm.director_mut().console;
            st.selected = st.selected.saturating_sub(1);
            st.detail_scroll = 0;
        }
        (_, KeyCode::Down | KeyCode::Char('j')) => {
            let count = wm.director().queue_sorted(&wm.director().console.filter, now_ms(), false).len();
            let st = &mut wm.director_mut().console;
            if count > 0 {
                st.selected = (st.selected + 1).min(count - 1);
                st.detail_scroll = 0;
            }
        }
        (_, KeyCode::PageUp) => {
            wm.director_mut().console.detail_scroll =
                wm.director().console.detail_scroll.saturating_sub(5);
        }
        (_, KeyCode::PageDown) => {
            wm.director_mut().console.detail_scroll =
                wm.director().console.detail_scroll.saturating_add(5);
        }
        (_, KeyCode::Char(' ')) => {
            if let Some(target) = selected_key(wm) {
                let sel = &mut wm.director_mut().console.multi_select;
                if !sel.remove(&target) {
                    sel.insert(target);
                }
            }
        }
        (m, KeyCode::Enter) if m.contains(KeyModifiers::CONTROL) => {
            let keys: Vec<_> = wm.director().console.multi_select.iter().cloned().collect();
            let msg = match wm.director_apply(DirectorOp::BatchUnblock { keys, choice: "y".into() }) {
                Ok(s) => s,
                Err(e) => e,
            };
            wm.director_mut().console.multi_select.clear();
            wm.director_mut().console.last_message = Some(msg);
        }
        (_, KeyCode::Enter) => {
            if let Some(target) = selected_key(wm) {
                wm.close_modal();
                if target.0 == "local" {
                    let cur = wm.config().history_session.clone();
                    if target.1 != cur {
                        let _ = wm.switch_to_session_preserving_panes(&target.1);
                    }
                    wm.focus_and_raise(target.2);
                }
            }
        }
        (_, KeyCode::Char('r')) => {
            wm.director_mut().console.reply_open = true;
            wm.director_mut().console.reply_text.clear();
        }
        (_, KeyCode::Char('s')) => {
            if let Some(target) = selected_key(wm) {
                let _ = wm.apply(Action::Director(DirectorOp::Snooze { key: target, secs: None }));
                wm.director_mut().console.last_message = Some("Snoozed 5m".into());
            }
        }
        (_, KeyCode::Char('i')) => {
            if let Some(target) = selected_key(wm)
                && target.0 == "local"
            {
                let _ = wm.apply(Action::AgentInterrupt {
                    pane: Some(target.2),
                    source: Some("director".into()),
                });
            }
        }
        (_, KeyCode::Char(c @ ('1'..='9' | 'y' | 'n'))) => {
            if let Some(target) = selected_key(wm) {
                let msg = match wm.director_apply(DirectorOp::Unblock {
                    key: target,
                    choice: Some(c.to_string()),
                    text: None,
                    force_echo_lock: false,
                }) {
                    Ok(_) => format!("Sent '{c}'"),
                    Err(e) => e,
                };
                wm.director_mut().console.last_message = Some(msg);
            }
        }
        _ => {}
    }
    Ok(Some(AppAction::Handled))
}

pub fn handle_director_console_mouse(
    wm: &mut WindowManager,
    mouse: MouseEvent,
    modal_outer: Rect,
) -> Option<AppAction> {
    match mouse.kind {
        MouseEventKind::ScrollUp => {
            let st = &mut wm.director_mut().console;
            st.selected = st.selected.saturating_sub(1);
            Some(AppAction::Handled)
        }
        MouseEventKind::ScrollDown => {
            let count = wm.director().queue_sorted(&wm.director().console.filter, now_ms(), false).len();
            let st = &mut wm.director_mut().console;
            if count > 0 {
                st.selected = (st.selected + 1).min(count - 1);
            }
            Some(AppAction::Handled)
        }
        MouseEventKind::Down(MouseButton::Left) if mouse.row >= modal_outer.y + 2 && mouse.row + 2 < modal_outer.bottom() => {
            let idx = usize::from(mouse.row - (modal_outer.y + 2));
            let count = wm.director().queue_sorted(&wm.director().console.filter, now_ms(), false).len();
            if idx < count {
                wm.director_mut().console.selected = idx;
                wm.director_mut().console.detail_scroll = 0;
            }
            Some(AppAction::Handled)
        }
        _ => None,
    }
}
```

Minimal edits:
- `src/ui/mod.rs`: `pub mod director_console;` + `director_console::render_director_console(self.wm, workspace_area, cfg, &palette, &glyphs, buf);` right after `tmux_manager_ui::render_tmux_manager`.
- `src/input/mod.rs`: `pub mod director_console;` + `crate::wm::Modal::DirectorConsole => { director_console::handle_director_console_paste(wm, pasted_text); return Ok(AppAction::Handled); }` in `handle_wm_paste_event`.
- `src/input/modal_palette.rs`: `Modal::DirectorConsole => crate::input::director_console::handle_director_console_key(wm, key),`.
- `src/input/mouse_wm.rs`: forward `Modal::DirectorConsole` to `crate::input::director_console::handle_director_console_mouse(wm, mouse, modal_outer)`.
- `src/input/keymap_tables.rs`: add `(KeyCode::Home, Action::Director(crate::wm::director::op::DirectorOp::Toggle)),` inside `DEFAULT_LEADER_BINDINGS` (leaving `Ctrl+X u` untouched as `RemoteLinkOp::Prefill`).
- `src/ui/menu_model.rs`: add `("Director Console", ":director")` to the Window/Tools menu category.

- [ ] **Step 4: Run test to verify pass**

Run: `cargo test -q --lib ui::director_console && cargo test -q --lib input::director_console`
Expected: PASS; `src/ui/mod.rs <= 1052`, `src/input/mod.rs <= 1004`.

- [ ] **Step 5: Commit**

```bash
git add src/ui/director_console.rs src/ui/mod.rs src/input/director_console.rs src/input/mod.rs src/input/modal_palette.rs src/input/mouse_wm.rs src/input/keymap_tables.rs src/ui/menu_model.rs
git commit -m "feat: add split-pane Director Console UI and Ctrl+X Home binding"
```

---

### Task 6: `:tool`, `:director` & `:unblock` Colon Commands + Completion

**Files:**
- Create: `src/colon_command/parse_director.rs`
- Create: `src/colon_command/execute_director.rs`
- Modify: `src/colon_command/mod.rs` (declare modules)
- Modify: `src/colon_command/parse.rs` (1 `if let Some(res) = super::parse_director::parse_director_colon(head, &parts, rest)` call)
- Modify: `src/colon_command/execute_wm.rs` (2 match arms for `ToolRegistry` & `Director`)
- Modify: `src/pane/completion.rs` (add `:tool`, `:director`, `:unblock` to `COLON_COMMANDS`)

**Interfaces:**
- Consumes: `Action::ToolRegistry(ToolRegistryOp)`, `Action::Director(DirectorOp)`
- Produces:
  - `parse_director_colon(head: &str, parts: &[&str], rest: &str) -> Option<Result<Action, String>>`
  - `execute_tool_registry(wm: &mut WindowManager, op: ToolRegistryOp)`
  - `execute_director(wm: &mut WindowManager, op: DirectorOp)`

- [ ] **Step 1: Write the failing unit tests in `src/colon_command/parse_director.rs`**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::colon_command::parse_colon_command;

    #[test]
    fn parses_tool_director_and_unblock_commands() {
        assert!(matches!(parse_colon_command(":tool list"), Some(Ok(Action::ToolRegistry(ToolRegistryOp::List)))));
        assert!(matches!(parse_colon_command(":tool status"), Some(Ok(Action::ToolRegistry(ToolRegistryOp::Status)))));
        assert!(matches!(parse_colon_command(":tool bind 2 grok-build"), Some(Ok(Action::ToolRegistry(ToolRegistryOp::Bind { pane_id: Some(2), .. })))));
        assert!(matches!(parse_colon_command(":tool unbind 2"), Some(Ok(Action::ToolRegistry(ToolRegistryOp::Unbind { pane_id: Some(2) })))));
        assert!(matches!(parse_colon_command(":director"), Some(Ok(Action::Director(DirectorOp::Toggle)))));
        assert!(matches!(parse_colon_command(":unblock"), Some(Ok(Action::Director(DirectorOp::Toggle)))));
        assert!(matches!(parse_colon_command(":director status"), Some(Ok(Action::Director(DirectorOp::Status)))));
        assert!(matches!(parse_colon_command(":director queue"), Some(Ok(Action::Director(DirectorOp::Queue { .. })))));
        assert!(matches!(parse_colon_command(":director snooze local:main:1 120"), Some(Ok(Action::Director(DirectorOp::Snooze { secs: Some(120), .. })))));
        assert!(matches!(parse_colon_command(":director unblock local:main:1 y"), Some(Ok(Action::Director(DirectorOp::Unblock { choice: Some(_), .. })))));
        assert!(parse_colon_command(":tool register").unwrap().is_err());
    }
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -q --lib colon_command::parse_director`
Expected: FAIL — module does not exist.

- [ ] **Step 3: Implement `parse_director.rs`, `execute_director.rs`, and wire `mod.rs`/`parse.rs`/`execute_wm.rs`/`completion.rs`**

`src/colon_command/parse_director.rs`:
```rust
//! Parser for `:tool`, `:director`, and `:unblock` colon commands (Spec 1 §4.2).

use crate::action::Action;
use crate::wm::director::op::DirectorOp;
use crate::wm::director::PaneTargetKey;
use crate::wm::tool_registry::op::ToolRegistryOp;
use crate::wm::tool_registry::ToolDescriptor;

fn parse_target_key(raw: &str) -> Result<PaneTargetKey, String> {
    let mut parts = raw.splitn(3, ':');
    let origin = parts.next().filter(|s| !s.is_empty()).ok_or("target key needs origin:session:pane")?;
    let session = parts.next().filter(|s| !s.is_empty()).ok_or("target key needs origin:session:pane")?;
    let pane_id = parts
        .next()
        .ok_or("target key needs origin:session:pane")?
        .parse::<usize>()
        .map_err(|_| "pane id must be a positive integer")?;
    Ok((origin.to_string(), session.to_string(), pane_id))
}

pub fn parse_director_colon(head: &str, parts: &[&str], rest: &str) -> Option<Result<Action, String>> {
    match head {
        "tool" => Some(parse_tool(parts, rest).map(Action::ToolRegistry)),
        "director" | "unblock" => Some(parse_director(parts).map(Action::Director)),
        _ => None,
    }
}

fn parse_tool(parts: &[&str], rest: &str) -> Result<ToolRegistryOp, String> {
    match parts.get(1).copied().unwrap_or("list") {
        "list" | "ls" => Ok(ToolRegistryOp::List),
        "status" => Ok(ToolRegistryOp::Status),
        "register" => {
            let json = rest
                .trim_start()
                .strip_prefix("tool")
                .and_then(|s| s.trim_start().strip_prefix("register"))
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or("usage: :tool register <json>")?;
            let tool: ToolDescriptor =
                serde_json::from_str(json).map_err(|e| format!("invalid tool JSON: {e}"))?;
            Ok(ToolRegistryOp::Register { tool })
        }
        "unregister" | "rm" => {
            let id = parts.get(2).ok_or("usage: :tool unregister <id>")?;
            Ok(ToolRegistryOp::Unregister { id: (*id).to_string() })
        }
        "bind" => match (parts.get(2).copied(), parts.get(3).copied()) {
            (Some(p), Some(id)) if p.parse::<usize>().is_ok() => Ok(ToolRegistryOp::Bind {
                pane_id: Some(p.parse().unwrap()),
                tool_id: id.to_string(),
                registered_by: "colon".to_string(),
            }),
            (Some(id), None) => Ok(ToolRegistryOp::Bind {
                pane_id: None,
                tool_id: id.to_string(),
                registered_by: "colon".to_string(),
            }),
            _ => Err("usage: :tool bind [pane_id] <tool_id>".to_string()),
        },
        "unbind" => {
            let pane_id = parts.get(2).map(|p| p.parse::<usize>().map_err(|_| "pane_id must be numeric")).transpose()?;
            Ok(ToolRegistryOp::Unbind { pane_id })
        }
        other => Err(format!("unknown :tool subcommand '{other}'")),
    }
}

fn parse_director(parts: &[&str]) -> Result<DirectorOp, String> {
    match parts.get(1).copied() {
        None | Some("toggle") => Ok(DirectorOp::Toggle),
        Some("open" | "show") => Ok(DirectorOp::Open),
        Some("close" | "hide") => Ok(DirectorOp::Close),
        Some("status") => Ok(DirectorOp::Status),
        Some("queue" | "list") => Ok(DirectorOp::Queue {
            filter: parts.get(2).map(|s| (*s).to_string()),
            include_snoozed: parts.contains(&"--all"),
        }),
        Some("inspect") => {
            let key = parse_target_key(parts.get(2).ok_or("usage: :director inspect <origin:session:pane>")?)?;
            Ok(DirectorOp::Inspect { key })
        }
        Some("unblock") => {
            let key = parse_target_key(parts.get(2).ok_or("usage: :director unblock <origin:session:pane> <choice>")?)?;
            let choice = parts.get(3).map(|s| (*s).to_string()).unwrap_or_else(|| "y".to_string());
            Ok(DirectorOp::Unblock { key, choice: Some(choice), text: None, force_echo_lock: false })
        }
        Some("snooze") => {
            let key = parse_target_key(parts.get(2).ok_or("usage: :director snooze <origin:session:pane> [secs]")?)?;
            let secs = parts.get(3).map(|s| s.parse::<u64>().map_err(|_| "secs must be numeric")).transpose()?;
            Ok(DirectorOp::Snooze { key, secs })
        }
        Some(other) => Err(format!("unknown :director subcommand '{other}'")),
    }
}
```

`src/colon_command/execute_director.rs`:
```rust
//! Colon executor bridges for `Action::ToolRegistry` and `Action::Director`.

use crate::wm::director::op::DirectorOp;
use crate::wm::tool_registry::op::ToolRegistryOp;
use crate::wm::WindowManager;

pub fn execute_tool_registry(wm: &mut WindowManager, op: ToolRegistryOp) {
    match wm.tool_registry_apply(op) {
        Ok(data) => wm.active_pane_mut().set_status_message(Some(data)),
        Err(err) => {
            wm.record_automation_error(err.clone());
            wm.active_pane_mut().set_status_message(Some(err));
        }
    }
}

pub fn execute_director(wm: &mut WindowManager, op: DirectorOp) {
    match wm.director_apply(op) {
        Ok(data) => wm.active_pane_mut().set_status_message(Some(data)),
        Err(err) => {
            wm.record_automation_error(err.clone());
            wm.active_pane_mut().set_status_message(Some(err));
        }
    }
}
```

Add `(":tool", &["register ", "unregister ", "list", "bind ", "unbind ", "status"]),`, `(":director", &["open", "close", "toggle", "status", "queue", "inspect ", "unblock ", "snooze "]),`, and `(":unblock", &["open", "close", "toggle", "status", "queue", "unblock ", "snooze "]),` to `COLON_COMMANDS` in `src/pane/completion.rs`.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test -q --lib colon_command::parse_director`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/colon_command/parse_director.rs src/colon_command/execute_director.rs src/colon_command/mod.rs src/colon_command/parse.rs src/colon_command/execute_wm.rs src/pane/completion.rs
git commit -m "feat: add :tool, :director, and :unblock colon commands and completions"
```

---

### Task 7: JSON-RPC, HTTP REST, MCP & CLI Surfaces

**Files:**
- Create: `src/api/rpc_director.rs`
- Create: `src/cli/director_cmd.rs`
- Modify: `src/api/mod.rs` (declare `pub mod rpc_director;`)
- Modify: `src/api/rpc.rs` (append 12 methods to `RPC_METHODS`)
- Modify: `src/api/rpc_dispatch.rs` (add `"director.unblock"`, `"director.batch_unblock"` to `PTY_REQUIRED_METHODS`; route 12 methods to `self.rpc_tool_or_director`)
- Modify: `src/api/http_web.rs` (add `/api/tools*` and `/api/director/*` routes)
- Modify: `src/api/mcp.rs` (add `bilterm_tool_registry` and `bilterm_director` tools + mapping helpers)
- Modify: `src/cli/mod.rs` (declare `mod director_cmd;`, add `"tool"`, `"director"` to `CLI_COMMANDS`, add usage + match arms)

**Interfaces:**
- Consumes: `WindowManager::tool_registry_apply`, `WindowManager::director_apply`
- Produces:
  - JSON-RPC methods (`RPC_METHODS`): `tool.register`, `tool.unregister`, `tool.list`, `tool.bind`, `tool.unbind`, `tool.status`, `director.queue`, `director.inspect`, `director.unblock`, `director.batch_unblock`, `director.snooze`, `director.advice.set`
  - HTTP REST: `GET /api/tools`, `POST /api/tools/register`, `POST /api/tools/unregister`, `POST /api/tools/bind`, `POST /api/tools/unbind`, `GET /api/tools/status`, `GET /api/director/queue`, `POST /api/director/inspect`, `POST /api/director/unblock`, `POST /api/director/batch_unblock`, `POST /api/director/snooze`, `POST /api/director/advice/set`
  - MCP tools: `bilterm_tool_registry`, `bilterm_director`
  - CLI: `bilterm tool register|unregister|list|bind|unbind|status`, `bilterm director queue|inspect|unblock|batch-unblock|snooze|advice`

- [ ] **Step 1: Write the failing unit tests in `src/cli/director_cmd.rs`**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::{CliEnv, parse};

    #[test]
    fn cli_lowers_tool_and_director_subcommands_to_rpc() {
        let env = CliEnv::default();
        let c = parse(&["tool".into(), "list".into()], &env).unwrap();
        assert_eq!(c.method, "tool.list");
        let c = parse(&["tool".into(), "bind".into(), "grok-build".into(), "--pane".into(), "3".into()], &env).unwrap();
        assert_eq!(c.method, "tool.bind");
        let c = parse(&["director".into(), "queue".into()], &env).unwrap();
        assert_eq!(c.method, "director.queue");
        let c = parse(&["director".into(), "unblock".into(), "local:main:2".into(), "1".into()], &env).unwrap();
        assert_eq!(c.method, "director.unblock");
        let c = parse(&["director".into(), "snooze".into(), "local:main:2".into(), "120".into()], &env).unwrap();
        assert_eq!(c.method, "director.snooze");
    }
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -q --lib cli::director_cmd`
Expected: FAIL — `director_cmd` does not exist.

- [ ] **Step 3: Implement `src/api/rpc_director.rs`, `src/cli/director_cmd.rs`, and wire `rpc.rs`, `rpc_dispatch.rs`, `http_web.rs`, `mcp.rs`, `cli/mod.rs`**

`src/api/rpc_director.rs`:
```rust
//! JSON-RPC handlers for `tool.*` and `director.*` (Spec 1 §4.2).

use super::json::JsonValue;
use super::rpc::AutomationControlPlane;
use crate::wm::director::op::DirectorOp;
use crate::wm::director::{AdviceProposal, PaneTargetKey};
use crate::wm::tool_registry::op::ToolRegistryOp;
use crate::wm::tool_registry::ToolDescriptor;

pub const TOOL_DIRECTOR_METHODS: &[&str] = &[
    "tool.register",
    "tool.unregister",
    "tool.list",
    "tool.bind",
    "tool.unbind",
    "tool.status",
    "director.queue",
    "director.inspect",
    "director.unblock",
    "director.batch_unblock",
    "director.snooze",
    "director.advice.set",
];

fn parse_target_str(raw: &str) -> Result<PaneTargetKey, String> {
    let mut it = raw.splitn(3, ':');
    let origin = it.next().filter(|s| !s.is_empty()).ok_or("invalid 'key' (origin:session:pane)")?;
    let session = it.next().filter(|s| !s.is_empty()).ok_or("invalid 'key' (origin:session:pane)")?;
    let pane_id = it
        .next()
        .ok_or("invalid 'key' (origin:session:pane)")?
        .parse::<usize>()
        .map_err(|_| "invalid pane id in 'key'")?;
    Ok((origin.to_string(), session.to_string(), pane_id))
}

fn parse_target(params: &JsonValue) -> Result<PaneTargetKey, String> {
    if let Some(raw) = params.as_str() {
        return parse_target_str(raw);
    }
    if let Some(raw) = params.get("key").and_then(JsonValue::as_str) {
        return parse_target_str(raw);
    }
    let origin = params.get("origin").and_then(JsonValue::as_str).unwrap_or("local").to_string();
    let session = params.get("session").and_then(JsonValue::as_str).ok_or("missing 'session' parameter")?.to_string();
    let pane_id = params.get("pane_id").and_then(JsonValue::as_usize).ok_or("missing 'pane_id' parameter")?;
    Ok((origin, session, pane_id))
}

impl AutomationControlPlane {
    pub(super) fn rpc_tool_or_director(
        &mut self,
        method: &str,
        params: &JsonValue,
    ) -> Result<JsonValue, String> {
        let raw = match method {
            "tool.register" => {
                let tv = params.get("tool").unwrap_or(params);
                let tool: ToolDescriptor = serde_json::from_str(&tv.to_json_string())
                    .map_err(|e| format!("invalid tool descriptor: {e}"))?;
                self.wm.tool_registry_apply(ToolRegistryOp::Register { tool })?
            }
            "tool.unregister" => {
                let id = params.get("id").and_then(JsonValue::as_str).ok_or("missing 'id' parameter")?.to_string();
                self.wm.tool_registry_apply(ToolRegistryOp::Unregister { id })?
            }
            "tool.list" => self.wm.tool_registry_apply(ToolRegistryOp::List)?,
            "tool.bind" => {
                let tool_id = params.get("tool_id").and_then(JsonValue::as_str).ok_or("missing 'tool_id' parameter")?.to_string();
                let pane_id = params.get("pane_id").and_then(JsonValue::as_usize);
                let by = params.get("registered_by").and_then(JsonValue::as_str).unwrap_or("rpc").to_string();
                self.wm.tool_registry_apply(ToolRegistryOp::Bind { pane_id, tool_id, registered_by: by })?
            }
            "tool.unbind" => {
                let pane_id = params.get("pane_id").and_then(JsonValue::as_usize);
                self.wm.tool_registry_apply(ToolRegistryOp::Unbind { pane_id })?
            }
            "tool.status" => self.wm.tool_registry_apply(ToolRegistryOp::Status)?,
            "director.queue" => {
                let filter = params.get("filter").and_then(JsonValue::as_str).map(ToString::to_string);
                let include_snoozed = params.get("include_snoozed").and_then(JsonValue::as_bool).unwrap_or(false);
                self.wm.director_apply(DirectorOp::Queue { filter, include_snoozed })?
            }
            "director.inspect" => self.wm.director_apply(DirectorOp::Inspect { key: parse_target(params)? })?,
            "director.unblock" => {
                let key = parse_target(params)?;
                let choice = params.get("choice").and_then(JsonValue::as_str).map(ToString::to_string);
                let text = params.get("text").and_then(JsonValue::as_str).map(ToString::to_string);
                let force_echo_lock = params.get("force_echo_lock").and_then(JsonValue::as_bool).unwrap_or(false);
                self.wm.director_apply(DirectorOp::Unblock { key, choice, text, force_echo_lock })?
            }
            "director.batch_unblock" => {
                let arr = params.get("keys").and_then(JsonValue::as_array).ok_or("missing 'keys' array")?;
                let mut keys = Vec::with_capacity(arr.len());
                for item in arr {
                    keys.push(parse_target(item)?);
                }
                let choice = params.get("choice").and_then(JsonValue::as_str).unwrap_or("y").to_string();
                self.wm.director_apply(DirectorOp::BatchUnblock { keys, choice })?
            }
            "director.snooze" => {
                let key = parse_target(params)?;
                let secs = params.get("secs").and_then(JsonValue::as_i64).map(|n| n.max(0) as u64);
                self.wm.director_apply(DirectorOp::Snooze { key, secs })?
            }
            "director.advice.set" => {
                let target = parse_target(params)?;
                let prompt_hash = params
                    .get("prompt_hash")
                    .and_then(JsonValue::as_i64)
                    .map(|n| n as u64)
                    .ok_or("missing 'prompt_hash' parameter")?;
                let proposals: Vec<AdviceProposal> = if let Some(arr) = params.get("proposals") {
                    serde_json::from_str(&arr.to_json_string())
                        .map_err(|e| format!("invalid advice proposals: {e}"))?
                } else if let Some(pv) = params.get("proposal") {
                    vec![
                        serde_json::from_str(&pv.to_json_string())
                            .map_err(|e| format!("invalid advice proposal: {e}"))?,
                    ]
                } else {
                    return Err("missing 'proposals' parameter".to_string());
                };
                self.wm.director_apply(DirectorOp::SetAdvice { target, prompt_hash, proposals })?
            }
            _ => return Err(format!("Method not found: {method}")),
        };
        JsonValue::parse(&raw).ok_or_else(|| "internal JSON serialization error".to_string())
    }
}
```

`src/cli/director_cmd.rs`:
```rust
//! CLI parsing for `bilterm tool ...` and `bilterm director ...` (Spec 1 §4.2).

use super::{CliEnv, Parsed, RpcCall, base_params, str_val};
use crate::api::JsonValue;

pub(super) fn parse_tool(p: &Parsed, env: &CliEnv) -> Result<RpcCall, String> {
    let (sub, rest) = p.pos.split_first().map(|(s, r)| (s.as_str(), r)).unwrap_or(("list", &[]));
    match sub {
        "list" | "ls" => Ok(RpcCall { method: "tool.list".into(), params: base_params(env, vec![]), poll: None }),
        "status" => Ok(RpcCall { method: "tool.status".into(), params: base_params(env, vec![]), poll: None }),
        "register" => {
            let raw = rest.first().ok_or("tool register needs JSON descriptor")?;
            let val = JsonValue::parse(raw).ok_or("tool register JSON invalid")?;
            Ok(RpcCall { method: "tool.register".into(), params: base_params(env, vec![("tool", val)]), poll: None })
        }
        "unregister" => {
            let id = rest.first().ok_or("tool unregister needs ID")?;
            Ok(RpcCall { method: "tool.unregister".into(), params: base_params(env, vec![("id", str_val(id))]), poll: None })
        }
        "bind" => {
            let tool_id = rest.first().ok_or("tool bind needs TOOL_ID")?;
            let mut e = vec![("tool_id", str_val(tool_id))];
            if let Some(pid) = p.flag("pane").and_then(|s| s.parse::<i64>().ok()) {
                e.push(("pane_id", JsonValue::Number(pid)));
            }
            Ok(RpcCall { method: "tool.bind".into(), params: base_params(env, e), poll: None })
        }
        "unbind" => {
            let mut e = Vec::new();
            if let Some(pid) = p.flag("pane").and_then(|s| s.parse::<i64>().ok()) {
                e.push(("pane_id", JsonValue::Number(pid)));
            }
            Ok(RpcCall { method: "tool.unbind".into(), params: base_params(env, e), poll: None })
        }
        other => Err(format!("unknown tool subcommand '{other}'")),
    }
}

pub(super) fn parse_director(p: &Parsed, env: &CliEnv) -> Result<RpcCall, String> {
    let (sub, rest) = p.pos.split_first().map(|(s, r)| (s.as_str(), r)).unwrap_or(("queue", &[]));
    match sub {
        "queue" | "list" | "ls" => Ok(RpcCall {
            method: "director.queue".into(),
            params: base_params(env, rest.first().map(|f| ("filter", str_val(f))).into_iter().collect()),
            poll: None,
        }),
        "inspect" => {
            let key = rest.first().ok_or("director inspect needs KEY")?;
            Ok(RpcCall { method: "director.inspect".into(), params: base_params(env, vec![("key", str_val(key))]), poll: None })
        }
        "unblock" => {
            let key = rest.first().ok_or("director unblock needs KEY")?;
            let choice = rest.get(1).map(String::as_str).unwrap_or("y");
            let mut e = vec![("key", str_val(key)), ("choice", str_val(choice))];
            if let Some(t) = p.flag("text") {
                e.push(("text", str_val(t)));
            }
            Ok(RpcCall { method: "director.unblock".into(), params: base_params(env, e), poll: None })
        }
        "snooze" => {
            let key = rest.first().ok_or("director snooze needs KEY")?;
            let mut e = vec![("key", str_val(key))];
            if let Some(secs) = rest.get(1).and_then(|s| s.parse::<i64>().ok()) {
                e.push(("secs", JsonValue::Number(secs)));
            }
            Ok(RpcCall { method: "director.snooze".into(), params: base_params(env, e), poll: None })
        }
        other => Err(format!("unknown director subcommand '{other}'")),
    }
}
```

In `src/api/http_web.rs::api_route`, add before `(_, ["health" | "agents" | "search", ..])`:
```rust
        ("GET", ["tools"]) => rpc(tx, "tool.list", JsonValue::obj([] as [(&str, JsonValue); 0])).await,
        ("GET", ["tools", "status"]) => rpc(tx, "tool.status", JsonValue::obj([] as [(&str, JsonValue); 0])).await,
        ("POST", ["tools", sub @ ("register" | "unregister" | "bind" | "unbind")]) => {
            match std::str::from_utf8(body).ok().and_then(JsonValue::parse) {
                Some(params) => rpc(tx, &format!("tool.{sub}"), params).await,
                None => Err("body must be a JSON object".to_string()),
            }
        }
        ("GET", ["director", "queue"]) => {
            let mut p = Vec::new();
            if let Some(f) = query_param(full_path, "filter") {
                p.push(("filter", JsonValue::String(f.to_string())));
            }
            rpc(tx, "director.queue", JsonValue::obj(p)).await
        }
        ("POST", ["director", sub @ ("inspect" | "unblock" | "batch_unblock" | "snooze")]) => {
            match std::str::from_utf8(body).ok().and_then(JsonValue::parse) {
                Some(params) => rpc(tx, &format!("director.{sub}"), params).await,
                None => Err("body must be a JSON object".to_string()),
            }
        }
        ("POST", ["director", "advice", "set"]) => {
            match std::str::from_utf8(body).ok().and_then(JsonValue::parse) {
                Some(params) => rpc(tx, "director.advice.set", params).await,
                None => Err("body must be a JSON object".to_string()),
            }
        }
```

In `src/api/mcp.rs`:
- Add `"bilterm_tool_registry" => Some(Self::tool_registry_method(&args).unwrap_or("")),` and `"bilterm_director" => Some(Self::director_method(&args).unwrap_or("")),` in `tools/call`.
- Add both tool schemas to `mcp_tools_list()` (`action` parameter enumerating `register|unregister|list|bind|unbind|status` and `queue|inspect|unblock|batch_unblock|snooze|advice`).
- Add helper methods:
```rust
    fn tool_registry_method(args: &JsonValue) -> Option<&'static str> {
        match args.get("action").and_then(JsonValue::as_str).unwrap_or("list") {
            "register" => Some("tool.register"),
            "unregister" => Some("tool.unregister"),
            "list" => Some("tool.list"),
            "bind" => Some("tool.bind"),
            "unbind" => Some("tool.unbind"),
            "status" => Some("tool.status"),
            _ => None,
        }
    }

    fn director_method(args: &JsonValue) -> Option<&'static str> {
        match args.get("action").and_then(JsonValue::as_str).unwrap_or("queue") {
            "queue" => Some("director.queue"),
            "inspect" => Some("director.inspect"),
            "unblock" => Some("director.unblock"),
            "batch_unblock" => Some("director.batch_unblock"),
            "snooze" => Some("director.snooze"),
            "advice" => Some("director.advice.set"),
            _ => None,
        }
    }
```

- [ ] **Step 4: Run test to verify pass**

Run: `cargo test -q --lib cli::director_cmd`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/api/rpc_director.rs src/api/rpc.rs src/api/rpc_dispatch.rs src/api/mod.rs src/api/http_web.rs src/api/mcp.rs src/cli/director_cmd.rs src/cli/mod.rs
git commit -m "feat: expose ToolRegistry and Director over RPC, HTTP, MCP, and CLI"
```

---

### Task 8: `UNI-R01` Parity, Conformance & Integration Verification

**Files:**
- Modify: `src/action_tests.rs` (add `Action::ToolRegistry` and `Action::Director` arms to `assert_action_reachable` + samples list)
- Create: `tests/director_surfaces.rs`

**Interfaces:**
- Consumes: All Tasks 1–7

- [ ] **Step 1: Update `src/action_tests.rs` and write `tests/director_surfaces.rs`**

In `src/action_tests.rs`:
- In `assert_action_reachable`:
  - `Action::ToolRegistry(_) => Some(":tool list"),`
  - `Action::Director(_) => Some(":director"),`
- In `samples`:
  - `Action::ToolRegistry(crate::wm::tool_registry::op::ToolRegistryOp::List),`
  - `Action::Director(crate::wm::director::op::DirectorOp::Toggle),`

`tests/director_surfaces.rs`:
```rust
use bilterm::api::{AutomationControlPlane, JsonValue};
use bilterm::colon_command::parse_colon_command;
use bilterm::wm::director::op::DirectorOp;
use bilterm::wm::tool_registry::op::ToolRegistryOp;

#[test]
fn director_and_tool_registry_uni_r01_parity_and_guards() {
    let mut cp = AutomationControlPlane::new_headless(24, 80);

    // 1. Colon -> Action parity.
    let tool_action = parse_colon_command(":tool list").unwrap().unwrap();
    assert!(matches!(tool_action, bilterm::action::Action::ToolRegistry(ToolRegistryOp::List)));
    cp.wm.apply(tool_action).unwrap();

    // 2. RPC tool CRUD + runtime validation.
    let bad = cp.dispatch_method(
        "tool.register",
        &JsonValue::parse(r#"{"id":"../bad","label":"bad","kind":"custom","match_argv":[],"match_titles":[],"match_env":[],"working_patterns":[],"blocked_patterns":[],"error_patterns":[],"approval_rules":[],"supports_osc133":false,"supports_resume":false}"#).unwrap(),
    );
    assert!(bad.is_err());

    let ok = cp.dispatch_method(
        "tool.register",
        &JsonValue::parse(r#"{"id":"my-agent","label":"My Agent","kind":"custom","match_argv":["my-agent"],"match_titles":[],"match_env":[],"working_patterns":[],"blocked_patterns":["approve deploy"],"error_patterns":[],"approval_rules":[{"id":"r1","blocker_kind":{"kind":"tool_approval"},"line_pattern":"contains:approve deploy","choices":[{"key":"1","label":"Allow","risk":"safe_read"}],"allow_free_text":false}],"supports_osc133":false,"supports_resume":false}"#).unwrap(),
    ).unwrap();
    assert_eq!(ok.get("status").and_then(JsonValue::as_str), Some("registered"));

    // 3. Blocker scan + advice hook + hash mismatch rejection.
    let id = cp.wm.active_pane_id();
    cp.wm.pane_mut(id).unwrap().process_pty_output(b"my-agent: approve deploy now?\r\n");
    cp.wm.director_mut().tools_mut().bind_pinned(id, "my-agent", "test".into(), Default::default()).unwrap();
    let q = cp.dispatch_method("director.queue", &JsonValue::obj([])).unwrap();
    let items = q.get("items").and_then(JsonValue::as_array).unwrap();
    assert_eq!(items.len(), 1);
    let hash = items[0].get("prompt_hash").and_then(JsonValue::as_i64).unwrap() as u64;
    let sess = items[0].get("session").and_then(JsonValue::as_str).unwrap().to_string();

    let stale = cp.dispatch_method(
        "director.advice.set",
        &JsonValue::parse(&format!(
            r#"{{"origin":"local","session":"{sess}","pane_id":{id},"prompt_hash":{},"proposals":[{{"id":"a1","rank":1,"action":{{"send_choice":"1"}},"payload":"1","confidence":0.9,"risk_class":"safe_read","rationale":"ok","source":"advisor","created_at_ms":10}}]}}"#,
            hash.wrapping_add(1)
        )).unwrap(),
    );
    assert!(stale.is_err(), "stale prompt_hash must fail");

    let attached = cp.dispatch_method(
        "director.advice.set",
        &JsonValue::parse(&format!(
            r#"{{"origin":"local","session":"{sess}","pane_id":{id},"prompt_hash":{hash},"proposals":[{{"id":"a1","rank":1,"action":{{"send_choice":"1"}},"payload":"1","confidence":0.9,"risk_class":"safe_read","rationale":"ok","source":"advisor","created_at_ms":10}}]}}"#
        )).unwrap(),
    );
    assert!(attached.is_ok());

    // 4. MCP parity.
    let mcp = cp
        .handle_mcp_line(r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"bilterm_tool_registry","arguments":{"action":"status"}}}"#)
        .unwrap();
    assert!(mcp.contains("\"isError\":false"), "{mcp}");

    let mcp_dir = cp
        .handle_mcp_line(r#"{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"bilterm_director","arguments":{"action":"queue"}}}"#)
        .unwrap();
    assert!(mcp_dir.contains("approve deploy"), "{mcp_dir}");

    // 5. no_host_ptys daemon refuses director.unblock and director.batch_unblock.
    let mut no_pty = AutomationControlPlane::new_headless(24, 80).with_no_pty_daemon("lite");
    let err = no_pty
        .dispatch_method(
            "director.unblock",
            &JsonValue::parse(r#"{"key":"local:main:1","choice":"y"}"#).unwrap(),
        )
        .unwrap_err();
    assert!(err.contains("no_host_ptys"), "{err}");
    let err_batch = no_pty
        .dispatch_method(
            "director.batch_unblock",
            &JsonValue::parse(r#"{"keys":["local:main:1"],"choice":"y"}"#).unwrap(),
        )
        .unwrap_err();
    assert!(err_batch.contains("no_host_ptys"), "{err_batch}");

    // 6. Modal toggle action lowers cleanly.
    assert!(matches!(parse_colon_command(":director").unwrap().unwrap(), bilterm::action::Action::Director(DirectorOp::Toggle)));
}
```

- [ ] **Step 2: Run full targeted verification**

Run: `scripts/verify.sh --only clippy unit t:director_surfaces t:api_conformance`
Expected: `PASS 4/4 ...`

- [ ] **Step 3: Check line-count ceilings**

Run: `wc -l src/wm/mod.rs src/ui/mod.rs src/input/mod.rs`
Expected: `src/wm/mod.rs <= 1156` (`<= 1200`), `src/ui/mod.rs <= 1052`, `src/input/mod.rs <= 1004`.

- [ ] **Step 4: Run full local merge gate**

Run: `scripts/ci-local.sh --quick`
Expected: `PASS` across clippy, unit, integration, goldens, and cargo-deny.

- [ ] **Step 5: Commit**

```bash
git add src/action_tests.rs tests/director_surfaces.rs
git commit -m "test: verify UNI-R01 parity and safety guards for ToolRegistry and Director"
```

---

## Self-Review Checklist

- **Spec coverage:**
  - `ToolRegistry` data model, 15 existing + `grok-build` presets, `[agents.*]`/`[tools.*]` precedence, runtime `0600` CRUD, hybrid `Auto`/`Pinned` binding -> Task 1 & Task 4.
  - Active + parked-session `BlockerSnapshot` scanner, 40-row / 8 KiB ANSI-stripped `redact.rs`-scrubbed `prompt_tail`, FNV-1a `prompt_hash`, `AdviceProposal` slot & `director.advice.set` -> Task 2, Task 4 & Task 7.
  - Multi-daemon socket federation, 500ms timeout, exponential backoff, `DaemonHealth::Unreachable` -> Task 3.
  - Split-pane `Modal::DirectorConsole`, filter bar, multi-select, batch unblock refusing `!ECHO` and `PROT`, snooze, interrupt, jump -> Task 4 & Task 5.
  - `UNI-R01` across keybindings (`Ctrl+X Home`, noting `Ctrl+X u` collision), `:tool`/`:director`/`:unblock`, completion, menu, JSON-RPC, HTTP REST, MCP (`bilterm_tool_registry`, `bilterm_director`), CLI (`bilterm tool`, `bilterm director`), `no_host_ptys` guard -> Tasks 5–8.
- **No placeholders:** Every code block, signature, test, and command is complete and executable.
- **Type consistency:** Shared names (`ToolKind`, `ApprovalRule`, `PromptChoiceTemplate`, `ToolDescriptor`, `PaneToolBinding`, `ToolRegistry`, `BlockerKind`, `PromptChoice`, `PaneTargetKey`, `BlockerSnapshot`, `DaemonHealth`, `AdviceAction`, `RiskClass`, `AdviceProposal`, `DirectorState`, `Action::ToolRegistry(ToolRegistryOp)`, `Action::Director(DirectorOp)`) match identically across all 8 tasks.
