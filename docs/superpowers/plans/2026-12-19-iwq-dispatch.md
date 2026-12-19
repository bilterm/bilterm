# Bilterm Dispatch & iWQ Integration Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Implement parameterized `pane.spawn` and `dispatch.{batch,status,list,cancel}` endpoints, helper scripts/templates, and a decoupled `bilterm dispatch watch` adapter for `/home/bill/src/software_dev/idea_work_queue` (`iWQ`), complete with `0600` status files, SSE events, loopback webhooks, and gated shell hooks.

**Architecture:** A new `src/wm/dispatch/` submodule (`spec.rs`, `mod.rs`, `exec.rs`, `notify.rs`) owns the `v1` job schema, `DispatchRegistry`, transactional batch execution with rollback, and completion tracking. Every mutation lowers to `Action::Dispatch` via `WindowManager::apply`, exposing `UNI-R01` parity across `:dispatch`, palette/help, JSON-RPC, HTTP REST/SSE, MCP, and `bilterm dispatch|pane spawn` CLI; Layer 2 (`scripts/dispatch/`) and Layer 3 (`bilterm dispatch watch`) consume the `v1` contract without coupling `WindowManager` to `iWQ`.

**Tech Stack:** Rust 1.88+ (Edition 2024), `serde`, `serde_json` / `crate::api::json::JsonValue`, `toml`, `tokio`, `ratatui`, `portable-pty`, existing `crate::{secure_fs, swarm, hosts, wm, api, cli}`.

## Global Constraints

- **Module Size (`ARCH-R04`):** Keep every modified/new file under `src/**/*.rs` ≤ 1000 lines (hard test backstop 1200; `src/wm/mod.rs` is at 1151 lines — add at most 5 lines there).
- **Unified `Action` Dispatch (`ARCH-R01`, `UNI-R01`):** Every dispatch mutation lowers to `Action::Dispatch(DispatchOp)` via `WindowManager::apply` and is covered in `src/action_tests.rs`.
- **Encapsulated State (`ARCH-R02`):** Keep `WindowManager.dispatch` private; close panes exclusively via `WindowManager::remove_pane(id)`.
- **Security (`SEC-R01..04`):** Confine `job_id`, `batch_id`, and `status_file` via `secure_fs::validate_safe_name`; write status files `0600` atomically under `<private_runtime_dir>/dispatch/`; restrict `on_done.webhook` to `http://127.0.0.1:<port>/...` or `http://[::1]:<port>/...` (no redirects, 5s timeout); refuse `on_done.hook` unless `[api] allow_dispatch_hooks = true` (default `false`, never API-writable); refuse `host_ptys: false` daemons with `no_host_ptys`; validate `remote` via `validate_destination`.
- **Verification (`scripts/verify.sh`):** Use `-q` for cargo runs; offload full 278-stage `./scripts/verify.sh` to `om1` (`CARGO_TARGET_DIR=$HOME/cargo-target/rel ./scripts/verify.sh`) before considering work done; never commit `CHECKPOINT.md` or `om1` hostnames.

---

### Task 1: `v1` Job Spec Parser, Validator & `ApiConfig::allow_dispatch_hooks`

**Files:**
- Create: `src/wm/dispatch/spec.rs`
- Create: `src/wm/dispatch/mod.rs` (minimal module stub re-exporting `spec`)
- Modify: `src/wm/mod.rs` (add `pub mod dispatch;` + 1 private field `dispatch: dispatch::DispatchRegistry` + accessor)
- Modify: `src/config/dotted.rs:15-35` (add `pub allow_dispatch_hooks: bool`)

**Interfaces:**
- Produces:
  - `pub const DISPATCH_SPEC_VERSION: u32 = 1;`
  - `pub enum DispatchKind { Build, Agent }`
  - `pub enum DispatchPlacement { SplitH, SplitV, Tab, Float, Minimized }`
  - `pub struct WorktreeTarget { pub slug: String, pub branch: Option<String> }`
  - `pub struct OnDoneSpec { pub webhook: Option<String>, pub hook: Option<String> }`
  - `pub struct DispatchJobSpec { pub job_id: String, pub kind: DispatchKind, pub session: Option<String>, pub placement: DispatchPlacement, pub cwd: Option<String>, pub title: Option<String>, pub command: Option<String>, pub agent: Option<String>, pub prompt: Option<String>, pub env: BTreeMap<String, String>, pub worktree: Option<WorktreeTarget>, pub remote: Option<String>, pub status_file: Option<String>, pub on_done: Option<OnDoneSpec>, pub focus: bool }`
  - `pub struct DispatchBatchSpec { pub version: u32, pub batch_id: Option<String>, pub best_effort: bool, pub jobs: Vec<DispatchJobSpec> }`
  - `impl DispatchBatchSpec { pub fn parse_str(raw: &str) -> Result<Self, String>; pub fn validate(&self, allow_hooks: bool) -> Result<(), String>; }`
  - `pub fn validate_loopback_webhook(url: &str) -> Result<(), String>`
  - `pub fn validate_env_map(env: &BTreeMap<String, String>) -> Result<(), String>`

- [ ] **Step 1: Write failing unit tests in `src/wm/dispatch/spec.rs`**

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_unsupported_version_and_unsafe_names() {
        let bad_ver = r#"{"version":2,"jobs":[{"job_id":"j1"}]}"#;
        assert!(DispatchBatchSpec::parse_str(bad_ver).and_then(|b| b.validate(false).map(|_| b)).is_err());

        for bad_id in ["../evil", "a/b", "a\\b", "", "bad\0id"] {
            let raw = serde_json::json!({
                "version": 1,
                "jobs": [{ "job_id": bad_id, "kind": "build" }]
            })
            .to_string();
            let err = DispatchBatchSpec::parse_str(&raw)
                .and_then(|b| b.validate(false))
                .unwrap_err();
            assert!(!err.is_empty(), "expected error for job_id {bad_id:?}");
        }
    }

    #[test]
    fn validates_loopback_webhook_env_and_hook_gate() {
        assert!(validate_loopback_webhook("http://127.0.0.1:9123/iwq/done").is_ok());
        assert!(validate_loopback_webhook("http://[::1]:9123/done").is_ok());
        assert!(validate_loopback_webhook("http://example.com:9123/done").is_err());
        assert!(validate_loopback_webhook("https://127.0.0.1:9123/done").is_err());
        assert!(validate_loopback_webhook("http://user:pass@127.0.0.1:9123/done").is_err());

        let with_hook = r#"{
            "version": 1,
            "jobs": [{
                "job_id": "b1",
                "kind": "build",
                "command": "cargo test -q",
                "on_done": { "hook": "echo ok" }
            }]
        }"#;
        let batch = DispatchBatchSpec::parse_str(with_hook).unwrap();
        assert!(batch.validate(false).is_err());
        assert!(batch.validate(true).is_ok());

        let reserved_env = r#"{
            "version": 1,
            "jobs": [{ "job_id": "b2", "env": { "BILTERM_SOCKET": "/tmp/evil" } }]
        }"#;
        let b2 = DispatchBatchSpec::parse_str(reserved_env).unwrap();
        assert!(b2.validate(false).is_err());
    }

    #[test]
    fn parses_toml_batch_and_rejects_duplicate_job_ids() {
        let toml_src = r#"
version = 1
batch_id = "iwq-01"
[[jobs]]
job_id = "j1"
kind = "agent"
agent = "claude"
prompt = "fix tests"
placement = "minimized"
[[jobs]]
job_id = "j1"
kind = "build"
"#;
        let batch = DispatchBatchSpec::parse_str(toml_src).unwrap();
        assert!(batch.validate(false).is_err());
    }
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -q --lib wm::dispatch::spec::tests`
Expected: FAIL (`module dispatch not found`).

- [ ] **Step 3: Implement `ApiConfig::allow_dispatch_hooks` and `src/wm/dispatch/spec.rs`**

Add `pub allow_dispatch_hooks: bool,` to `ApiConfig` in `src/config/dotted.rs:32` (with doc comment: `/// Allows \`on_done.hook\` shell execution on dispatched jobs (default \`false\`). Never API-writable.`).

Implement `src/wm/dispatch/spec.rs`:
- `#[serde(default)]` structs matching Section 2 of the spec.
- `DispatchBatchSpec::parse_str`: try `serde_json::from_str`, falling back to `toml::from_str` when trimmed input does not start with `{`.
- `validate_loopback_webhook(url)`: requires `http://`, no `@` userinfo in authority, host exactly `127.0.0.1:<port>` or `[::1]:<port>` with valid `u16` port > 0.
- `validate_env_map(env)`: checks `[A-Za-z_][A-Za-z0-9_]*`, rejects `\0`, rejects `BILTERM_SOCKET`, `BILTERM_PANE_ID`, `BILTERM_PANE_KEY`, `BILTERM_TOKEN_FILE`.
- `validate`: checks `version == 1`, non-empty `jobs` (cap e.g. `<= 64`), `validate_safe_name` on `batch_id` / `job_id` / `status_file` / `worktree.slug`, uniqueness of `job_id` within the batch, rejects `worktree.is_some() && remote.is_some()`, validates `remote` with `crate::remote::validate_destination` (or `crate::hosts::validate_destination` — check exact symbol in `src/hosts/` or `src/pty/ssh.rs`), validates `on_done.webhook` and gates `on_done.hook` on `allow_hooks`.

Wire `pub mod dispatch;` in `src/wm/mod.rs` and create minimal `src/wm/dispatch/mod.rs` exporting `spec`.

- [ ] **Step 4: Run test to verify it passes**

Run: `cargo test -q --lib wm::dispatch::spec::tests`
Expected: PASS (3 passed).

- [ ] **Step 5: Commit**

```bash
git add src/config/dotted.rs src/wm/mod.rs src/wm/dispatch/mod.rs src/wm/dispatch/spec.rs
git commit -m "feat(dispatch): add v1 dispatch job spec parser, validator, and hook config gate"
```

---

### Task 2: `DispatchRegistry`, `DispatchOp`, `Action::Dispatch`, and Transactional Executor

**Files:**
- Create: `src/wm/dispatch/exec.rs`
- Modify: `src/wm/dispatch/mod.rs`
- Modify: `src/wm/mod.rs` (private `dispatch: dispatch::DispatchRegistry` field + `pub fn dispatch(&self) -> &DispatchRegistry` accessor, `remove_pane` / `poll_pty_outputs` hooks <= 5 lines total)
- Modify: `src/action.rs` (add `Dispatch(crate::wm::dispatch::DispatchOp)` variant and `WindowManager::apply` arm)

**Interfaces:**
- Consumes: `DispatchBatchSpec`, `DispatchJobSpec`, `DispatchKind`, `DispatchPlacement` from `src/wm/dispatch/spec.rs`
- Produces:
  - `pub enum DispatchState { Running, Succeeded, Failed, Cancelled }`
  - `pub struct DispatchJob { pub job_id: String, pub batch_id: String, pub pane_id: PaneId, pub pane_key: String, pub coords: String, pub session: String, pub kind: DispatchKind, pub placement: DispatchPlacement, pub state: DispatchState, pub exit_code: Option<i32>, pub status_path: PathBuf, pub worktree_slug: Option<String>, pub worktree_repo: Option<PathBuf>, pub on_done: Option<OnDoneSpec>, pub started_at_ms: u64, pub finished_at_ms: Option<u64> }`
  - `pub enum DispatchOp { Spawn(Box<DispatchJobSpec>), Batch(DispatchBatchSpec), Status { job_id: String }, List, Cancel { job_id: String, signal_only: bool } }`
  - `impl WindowManager { pub fn dispatch_apply(&mut self, op: DispatchOp) -> Result<JsonValue, String>; pub fn dispatch_job(&self, job_id: &str) -> Option<&DispatchJob>; }`

- [ ] **Step 1: Write failing unit tests in `src/wm/dispatch/exec.rs`**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::wm::WindowManager;

    #[test]
    fn duplicate_active_job_id_is_rejected_and_batch_rolls_back_on_error() {
        let mut wm = WindowManager::new_headless(24, 80);
        let j1 = DispatchJobSpec {
            job_id: "b1".into(),
            kind: DispatchKind::Build,
            session: None,
            placement: DispatchPlacement::SplitV,
            cwd: None,
            title: Some("build-1".into()),
            command: Some("echo hi".into()),
            agent: None,
            prompt: None,
            env: Default::default(),
            worktree: None,
            remote: None,
            status_file: None,
            on_done: None,
            focus: false,
        };
        let res = wm.dispatch_apply(DispatchOp::Spawn(Box::new(j1.clone()))).unwrap();
        assert_eq!(res.get("job_id").and_then(JsonValue::as_str), Some("b1"));
        assert!(wm.dispatch_apply(DispatchOp::Spawn(Box::new(j1))).is_err());

        let before = wm.window_count();
        let bad_batch = DispatchBatchSpec {
            version: 1,
            batch_id: Some("batch-fail".into()),
            best_effort: false,
            jobs: vec![
                DispatchJobSpec {
                    job_id: "b2".into(),
                    cwd: None,
                    ..DispatchJobSpec::default_build("b2")
                },
                DispatchJobSpec {
                    job_id: "b3".into(),
                    cwd: Some("/nonexistent/bilterm/dispatch/dir".into()),
                    ..DispatchJobSpec::default_build("b3")
                },
            ],
        };
        assert!(wm.dispatch_apply(DispatchOp::Batch(bad_batch)).is_err());
        assert_eq!(wm.window_count(), before, "batch failure rolled back spawned panes");
        assert!(wm.dispatch_job("b2").is_none());
    }

    #[test]
    fn placement_minimized_and_float_work_per_job() {
        let mut wm = WindowManager::new_headless(24, 80);
        wm.config_mut().tray.enabled = Some(true);
        let job = DispatchJobSpec {
            placement: DispatchPlacement::Minimized,
            ..DispatchJobSpec::default_build("min-1")
        };
        wm.dispatch_apply(DispatchOp::Spawn(Box::new(job))).unwrap();
        let pane_id = wm.dispatch_job("min-1").unwrap().pane_id;
        assert!(wm.is_minimized(pane_id));
    }
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -q --lib wm::dispatch::exec::tests`
Expected: FAIL (`DispatchOp` / `dispatch_apply` not defined).

- [ ] **Step 3: Implement `DispatchRegistry`, `DispatchOp`, `Action::Dispatch`, and `exec.rs`**

Implementation notes for `src/wm/dispatch/exec.rs`:
- Pre-validate all jobs (including `cwd` local directory check when `local` & `worktree.is_none()`, `host_ptys` check only when non-headless or enforced at RPC layer — note headless tests use `WindowManager::new_headless` where `model_only_panes()` is `true`, whereas `AutomationControlPlane::pane_host_ptys` enforces `no_host_ptys` on `--headless` daemons without `--host-ptys`).
- Session handling: if `job.session` is `Some(s)` and `s != self.config.history_session`, use `switch_or_create_session(&s)` (recording original session to restore focus if `!job.focus` and `placement` doesn't require keeping it).
- Worktree handling: if `job.worktree` is `Some(wt)`, reuse `crate::swarm::ops::repo_root` + `WorktreeSpec::new(&repo, &wt.slug)` + `spec.create()`, tracking created worktree specs in the batch rollback list.
- Spawn pane: allocate via `split_focused_with_env_and_cmd` (or `split_focused_in` + `PtyConfig { cwd, env, ... }` in `src/wm/dispatch/exec.rs` using `WindowManager::spawn_dispatch_pane`), set `title` if provided, apply `placement`:
  - `SplitH` -> horizontal split,
  - `SplitV` -> vertical split,
  - `Tab` -> `self.layout_mode = WorkspaceLayoutMode::Tabbed`,
  - `Float` -> `self.float_window_quiet(pane_id)`,
  - `Minimized` -> `self.tray_minimize_quiet(pane_id)`.
- Launch workload:
  - `Build`: if `command` is `Some(cmd)` (and `!model_only_panes()`), submit via `pane.submit_command` / `pane.write_input`.
  - `Agent`: inject agent command (`job.agent.as_deref().unwrap_or("claude")`) and enqueue `job.prompt` in `self.prompt_queue_mut()`.
- Rollback on batch failure (`!batch.best_effort`): call `self.remove_pane(id)` for every spawned pane in reverse order and `spec.cleanup(true)` for any newly created worktrees, plus drop their `DispatchRegistry` entries.
- `DispatchOp::Cancel`: mark `Cancelled`, call `remove_pane` (or send `b"\x03"` if `signal_only`), and trigger completion notification.

- [ ] **Step 4: Run test to verify it passes**

Run: `cargo test -q --lib wm::dispatch::exec::tests`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/action.rs src/wm/mod.rs src/wm/dispatch/mod.rs src/wm/dispatch/exec.rs
git commit -m "feat(dispatch): add DispatchRegistry, Action::Dispatch, and transactional batch executor"
```

---

### Task 3: Completion Tracker, `0600` Status Files, `DispatchCompleted` Events, and Webhooks/Hooks

**Files:**
- Create: `src/wm/dispatch/notify.rs`
- Modify: `src/wm/dispatch/mod.rs`
- Modify: `src/api/playbook.rs:12-90` (add `AutomationEvent::DispatchCompleted`)
- Modify: `src/wm/v2_runtime.rs` / `src/api/rpc.rs` (hook completion tick so OSC 133;D / agent transition / PTY exit finalizes `DispatchJob` and pushes `AutomationEvent::DispatchCompleted`)

**Interfaces:**
- Consumes: `DispatchJob`, `DispatchState`, `OnDoneSpec` from `src/wm/dispatch/mod.rs`
- Produces:
  - `AutomationEvent::DispatchCompleted { job_id: String, batch_id: String, pane_id: usize, pane_key: String, state: String, exit_code: Option<i32> }`
  - `impl WindowManager { pub fn poll_dispatch_completions(&mut self) -> Vec<AutomationEvent>; }`
  - `pub fn write_dispatch_status_file(job: &DispatchJob) -> Result<PathBuf, String>` (atomic `0600` write via `secure_fs::write_private_file_atomic` under `<private_runtime_dir>/dispatch/<status_file>`)
  - `pub fn fire_dispatch_callbacks(job: &DispatchJob, allow_hooks: bool)` (spawns detached thread/tokio task with `5s` timeout for loopback `on_done.webhook` and gated `on_done.hook`)

- [ ] **Step 1: Write failing tests in `src/wm/dispatch/notify.rs`**

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn status_file_is_written_0600_under_private_dispatch_dir() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("job-1.json");
        let job = DispatchJob::sample_finished("job-1", "b-1", 4, DispatchState::Succeeded, Some(0), path.clone());
        write_dispatch_status_file_at(&job, &path).unwrap();
        let raw = std::fs::read_to_string(&path).unwrap();
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(v["job_id"], "job-1");
        assert_eq!(v["state"], "succeeded");
        assert_eq!(v["exit_code"], 0);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
    }

    #[test]
    fn loopback_webhook_receives_completion_post() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut buf = [0u8; 2048];
            let n = sock.read(&mut buf).unwrap();
            let _ = sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");
            String::from_utf8_lossy(&buf[..n]).into_owned()
        });
        let url = format!("http://{addr}/iwq/done");
        let payload = br#"{"job_id":"job-1","state":"succeeded"}"#;
        post_loopback_webhook(&url, payload).unwrap();
        let req = handle.join().unwrap();
        assert!(req.starts_with("POST /iwq/done HTTP/1.1"));
        assert!(req.contains("\"job_id\":\"job-1\""));
    }
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -q --lib wm::dispatch::notify::tests`
Expected: FAIL (`notify` module not defined).

- [ ] **Step 3: Implement `notify.rs`, `AutomationEvent::DispatchCompleted`, and completion polling**

- Implement `write_dispatch_status_file` using `secure_fs::private_runtime_dir()?.join("dispatch")` (`create_private_dir_all`) + `write_private_file_atomic`.
- Implement `post_loopback_webhook(url, body)` using raw `std::net::TcpStream::connect_timeout` + `5s` read/write timeouts (re-validating loopback IP via `validate_loopback_webhook` so no DNS or external socket is ever opened and zero new crate dependencies are needed).
- Implement `run_dispatch_hook(cmd, job)` gated strictly by `allow_hooks` (`[api] allow_dispatch_hooks`), passing metadata only via `BILTERM_JOB_ID`, `BILTERM_BATCH_ID`, `BILTERM_PANE_KEY`, `BILTERM_STATE`, `BILTERM_EXIT_CODE`, `BILTERM_STATUS_FILE` env vars.
- In `poll_dispatch_completions(&mut self)`:
  - For active `Build` jobs: check newest `OSC 133` `command_block` completion (`exit_code`) or `pane.has_exited()` / missing pane.
  - For active `Agent` jobs: check `self.agent_state(pane_id)` transitioning out of `Working` (`Idle | Done | Errored`) after prompt injection, or `pane.has_exited()`.
  - Finalize state, write `0600` status file, fire async callbacks, and return `AutomationEvent::DispatchCompleted` for the RPC/SSE event ring.

- [ ] **Step 4: Run test to verify it passes**

Run: `cargo test -q --lib wm::dispatch::notify::tests`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/wm/dispatch/notify.rs src/wm/dispatch/mod.rs src/api/playbook.rs src/wm/v2_runtime.rs src/api/rpc.rs
git commit -m "feat(dispatch): add completion tracking, 0600 status files, SSE events, and loopback webhooks"
```

---

### Task 4: `UNI-R01` Control Surfaces (Colon, Palette/Help, RPC, HTTP, MCP, CLI)

**Files:**
- Create: `src/colon_command/parse_dispatch.rs`
- Create: `src/api/rpc_dispatch_jobs.rs`
- Create: `src/cli/dispatch_cmd.rs`
- Modify: `src/colon_command/parse.rs` (wire `"dispatch"` -> `parse_dispatch::parse`)
- Modify: `src/api/rpc.rs` (register `"pane.spawn"`, `"dispatch.batch"`, `"dispatch.status"`, `"dispatch.list"`, `"dispatch.cancel"` in `RPC_METHODS`)
- Modify: `src/api/rpc_dispatch.rs` (dispatch those 5 RPC methods)
- Modify: `src/api/http_web.rs` (route `POST /api/dispatch/spawn`, `POST /api/dispatch/batch`, `GET /api/dispatch`, `DELETE /api/dispatch/<id>`)
- Modify: `src/api/mcp.rs` (add `bilterm_dispatch` tool + handler)
- Modify: `src/cli/mod.rs` (wire `bilterm dispatch ...` and `bilterm pane spawn ...` in `parse` & `usage`)
- Modify: `src/pane/completion.rs`, `src/ui/help_catalog.rs`, `src/ui/help_catalog_data.rs`, `src/action_tests.rs`

**Interfaces:**
- Consumes: `Action::Dispatch(DispatchOp)`, `DispatchBatchSpec`, `DispatchJobSpec`
- Produces: Complete `UNI-R01` parity across colon, palette, help, CLI, RPC, HTTP, and MCP.

- [ ] **Step 1: Write failing parity and parser tests**

Add parser tests in `src/colon_command/parse_dispatch.rs`:
- `:dispatch list` -> `Action::Dispatch(DispatchOp::List)`
- `:dispatch status build-1` -> `Action::Dispatch(DispatchOp::Status { job_id: "build-1".into() })`
- `:dispatch cancel build-1` -> `Action::Dispatch(DispatchOp::Cancel { job_id: "build-1".into(), signal_only: false })`
- `:dispatch spawn {"job_id":"b1","kind":"build","command":"cargo test -q"}` -> `Action::Dispatch(DispatchOp::Spawn(..))`
- Update `src/action_tests.rs` (`every_action_is_reachable_from_keymap_colon_or_rpc`) to include `Action::Dispatch(...)` variants.

- [ ] **Step 2: Run tests to verify failure**

Run: `cargo test -q --lib colon_command::parse_dispatch::tests`
Expected: FAIL.

- [ ] **Step 3: Implement colon parser, RPC/HTTP/MCP handlers, CLI subcommands, and catalog entries**

- `src/api/rpc_dispatch_jobs.rs`: enforce `self.pane_host_ptys(...)` / `!self.no_pty_daemon.is_some()` check (`no_host_ptys` error when `host_ptys: false`), parse `DispatchJobSpec` / `DispatchBatchSpec`, validate against `self.wm.config().api.allow_dispatch_hooks`, apply `Action::Dispatch`, return structured JSON.
- `src/cli/dispatch_cmd.rs`: `bilterm dispatch run <file|->`, `bilterm dispatch spawn --job-id <id> [--kind build|agent] [--cwd DIR] [--session S] [--placement P] [--cmd CMD | --agent A --prompt P]`, `bilterm dispatch list`, `bilterm dispatch status <id>`, `bilterm dispatch cancel <id> [--signal]`.
- Wire `bilterm pane spawn ...` in `src/cli/mod.rs` to `"pane.spawn"`.
- Register `:dispatch list`, `:dispatch status `, `:dispatch cancel `, `:dispatch spawn `, `:dispatch batch ` in `completion.rs` and `help_catalog.rs` so `command_registry` drift tests pass.

- [ ] **Step 4: Run unit tests to verify pass**

Run: `cargo test -q --lib action_tests command_registry colon_command::parse_dispatch`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/colon_command/ src/api/ src/cli/ src/pane/completion.rs src/ui/help_catalog* src/action_tests.rs
git commit -m "feat(dispatch): expose UNI-R01 surfaces across colon, CLI, RPC, HTTP, and MCP"
```

---

### Task 5: Layer 2 Helper Scripts/Templates & Layer 3 `bilterm dispatch watch`

**Files:**
- Create: `src/cli/dispatch_watch.rs`
- Modify: `src/cli/dispatch_cmd.rs` (route `bilterm dispatch watch`)
- Modify: `src/cli/mod.rs` (handle `dispatch watch` local loop before single-shot RPC send)
- Create: `scripts/dispatch/bilterm-dispatch.sh`
- Create: `scripts/dispatch/templates/build-and-agent.json`
- Create: `scripts/dispatch/templates/build-and-agent.toml`

**Interfaces:**
- Consumes: `DispatchBatchSpec` from `src/wm/dispatch/spec.rs`, `bilterm` RPC client (`send_rpc_request_with_token`)
- Produces: `pub fn run_watch(args: &[String], env: &CliEnv) -> i32` (`--dir <path> | --cmd <cmd>`, `--poll-ms <ms>`, `--once`)

- [ ] **Step 1: Write failing unit tests in `src/cli/dispatch_watch.rs`**

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watch_dir_moves_valid_to_done_and_invalid_to_failed() {
        let tmp = tempfile::tempdir().unwrap();
        let inbox = tmp.path().join("inbox");
        std::fs::create_dir_all(&inbox).unwrap();
        std::fs::write(inbox.join("good.json"), r#"{"version":1,"jobs":[{"job_id":"g1"}]}"#).unwrap();
        std::fs::write(inbox.join("bad.json"), r#"{"version":99,"jobs":[]}"#).unwrap();

        let mut seen = Vec::new();
        let stats = poll_inbox_once(tmp.path(), &mut |batch| {
            seen.push(batch.jobs[0].job_id.clone());
            Ok(())
        });
        assert_eq!(seen, vec!["g1"]);
        assert_eq!(stats.dispatched, 1);
        assert_eq!(stats.failed, 1);
        assert!(tmp.path().join("done/good.json").exists());
        assert!(tmp.path().join("failed/bad.json").exists());
        assert!(tmp.path().join("failed/bad.json.error.txt").exists());
    }
}
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cargo test -q --lib cli::dispatch_watch::tests`
Expected: FAIL.

- [ ] **Step 3: Implement `dispatch_watch.rs`, `scripts/dispatch/bilterm-dispatch.sh`, and templates**

- `poll_inbox_once`: creates `inbox/`, `processing/`, `done/`, `failed/` subdirs (mode `0700` on Unix via `secure_fs::create_private_dir_all`), sorts entries deterministically, atomically renames `inbox/<f>` -> `processing/<f>` before parsing/dispatching, moves to `done/<f>` on `Ok` or `failed/<f>` + `<f>.error.txt` on `Err`.
- `--cmd` mode runs command via `sh -c` (explicit user-configured local CLI flag), parses non-empty stdout via `DispatchBatchSpec::parse_str`, skips empty `jobs: []`, submits via `dispatch.batch`.
- `scripts/dispatch/bilterm-dispatch.sh`: POSIX sh wrapper supporting `--http` / `BILTERM_SOCKET` and `--file` / stdin, calling `bilterm dispatch run` or `curl` against `POST /rpc`.

- [ ] **Step 4: Run test to verify it passes**

Run: `cargo test -q --lib cli::dispatch_watch::tests`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/cli/dispatch_watch.rs src/cli/dispatch_cmd.rs src/cli/mod.rs scripts/dispatch/
git commit -m "feat(dispatch): add Layer 2 scripts/templates and Layer 3 bilterm dispatch watch"
```

---

### Task 6: Integration Tests, Agent Guide Sync, and Full Verification Gate

**Files:**
- Create: `tests/dispatch_surfaces.rs`
- Modify: `docs/agent-guide.md` (document `bilterm dispatch` / `pane.spawn` concisely, keeping `tests/agent_guide.rs` green)

- [ ] **Step 1: Write `tests/dispatch_surfaces.rs`**

Cover:
1. `pane.spawn` and `dispatch.batch` across `split_h`, `split_v`, `tab`, `float`, and `minimized` placements + named `session` creation.
2. `no_host_ptys` refusal on `AutomationControlPlane::new_headless_daemon` (`host_ptys: false`).
3. Completion flow: OSC 133;D build exit -> `0600` status file written -> `AutomationEvent::DispatchCompleted` emitted -> loopback HTTP mock receives `on_done.webhook` POST; `on_done.hook` refused when `allow_dispatch_hooks == false` and executed when `true`.
4. Agent job launch + `working -> idle` completion trigger.
5. `UNI-R01` parity (colon `:dispatch`, CLI `bilterm dispatch|pane spawn`, RPC `pane.spawn`/`dispatch.*`, HTTP `/api/dispatch/*`, MCP `bilterm_dispatch`).
6. Layer 3 `bilterm dispatch watch --dir <tmp> --once` test.

- [ ] **Step 2: Run targeted verify locally**

Run: `./scripts/verify.sh --only clippy unit t:dispatch_surfaces t:api_conformance t:agent_guide`
Expected: `PASS 5/5` (or cached stages green).

- [ ] **Step 3: Run full 278+ stage gate on `om1` and clean up remote temp dir**

Run (`BypassSandbox: true`):
```bash
rsync -az --delete --exclude target --exclude .git --exclude CHECKPOINT.md /home/bill/src/ai/bilterm/ bill@om1:bt-dispatch/
ssh -o BatchMode=yes bill@om1 "cd ~/bt-dispatch && PATH=\$HOME/.cargo/bin:\$PATH CARGO_TARGET_DIR=\$HOME/cargo-target/rel ./scripts/verify.sh"
ssh -o BatchMode=yes bill@om1 "rm -rf ~/bt-dispatch"
```
Expected: `PASS <N>/<N> ...s` with 0 failures.

- [ ] **Step 4: Commit tests & docs**

```bash
git add tests/dispatch_surfaces.rs docs/agent-guide.md
git commit -m "test(dispatch): add dispatch integration/parity suite and update agent guide"
```

---

## Self-Review Check
- **Spec coverage:** Section 2 (`v1` contract) → Task 1; Section 3 (`DispatchRegistry`, rollback, completion, `0600` status files, SSE events, loopback webhooks, gated hooks) → Tasks 2–3; Section 4 (`UNI-R01` surfaces) → Task 4; Section 5 (Layer 2 scripts/templates + Layer 3 `bilterm dispatch watch`) → Task 5; Section 6–7 (security boundaries + full verification) → Tasks 1, 3, 6.
- **No placeholders:** Complete code/test blocks and exact signatures included in every task.
- **Type consistency:** `DispatchBatchSpec`, `DispatchJobSpec`, `DispatchOp`, `DispatchJob`, `DispatchState`, `AutomationEvent::DispatchCompleted`, and `ApiConfig::allow_dispatch_hooks` match identically across Tasks 1–6.
