# Bilterm Dispatch & iWQ Integration Design Specification

**Date:** 2026-12-19  
**Status:** Draft for review  
**Scope:** Bilterm-side terminal/agent dispatch endpoints, helper scripts/templates, and decoupled watcher for `iWQ` (`/home/bill/src/software_dev/idea_work_queue`).

---

## 1. Purpose & Boundaries

Bilterm needs first-class, race-free endpoints, CLI commands, helper scripts, and an optional queue-watcher adapter so an external dispatcher (`iWQ`, `/home/bill/src/software_dev/idea_work_queue`) can launch batches of build terminals and AI agent panes, monitor progress without blind polling, and receive structured completion notifications.

### Ownership Boundary
- **Bilterm owns:**
  1. **Layer 1 — Core Dispatch Engine & API:** Parameterized `pane.spawn` and `dispatch.{batch,status,list,cancel}` over JSON-RPC (Unix socket & TCP), loopback HTTP (`POST /rpc`, `POST /api/dispatch`, `GET /events` SSE, `GET /ws`), MCP (`bilterm --mcp`), CLI (`bilterm dispatch ...`, `bilterm pane spawn ...`), and `:dispatch` colon commands.
  2. **Layer 2 — Helper Scripts & Templates (`scripts/dispatch/`):** Thin launcher scripts and sample JSON/TOML batch templates built strictly on Layer 1.
  3. **Layer 3 — Optional Decoupled Watcher (`bilterm dispatch watch`):** Opt-in CLI/adapter consuming a versioned `v1` JSON/TOML job-spec emitted by `iWQ` (watched outbox directory or external `--cmd` stdout) and submitting jobs via Layer 1.
- **`iWQ` (`/home/bill/src/software_dev/idea_work_queue`) owns:** Idea queue persistence, prioritization, scheduling policy, retry/escalation rules, and `iWQ` CLI/UI. Bilterm never imports or couples to `iWQ`'s internal storage schema.

---

## 2. Versioned Job Spec Contract (`v1`)

Both Layer 1 (`dispatch.batch` / `pane.spawn`) and Layer 3 (`bilterm dispatch watch`) consume the same versioned `v1` schema (JSON or TOML):

```json
{
  "version": 1,
  "batch_id": "iwq-20261219-01",
  "jobs": [
    {
      "job_id": "build-1",
      "kind": "build",
      "session": "iwq-builds",
      "placement": "minimized",
      "cwd": "/path/to/repo",
      "title": "cargo-verify",
      "command": "cargo test -q",
      "agent": null,
      "prompt": null,
      "env": { "RUST_LOG": "info" },
      "worktree": { "slug": "feat-x", "branch": "feat/x" },
      "remote": null,
      "status_file": "build-1.json",
      "on_done": {
        "webhook": "http://127.0.0.1:9123/iwq/done",
        "hook": null
      }
    }
  ]
}
```

### Field Semantics & Validation
- **`version`** (`u32`, required): Must equal `1`. Unsupported versions fail validation before any pane is created.
- **`batch_id`** (`Option<String>`): Optional batch correlation ID; validated via `secure_fs::validate_safe_name` when supplied, auto-generated (`batch-<seq>`) when omitted.
- **`job_id`** (`String`, required): Unique identifier within active/retained jobs; validated via `secure_fs::validate_safe_name` (rejects `..`, `/`, `\`, NUL, empty). Duplicate active `job_id` is rejected cleanly (`409` / `-32000` `"duplicate active job_id"`).
- **`kind`** (`"build" | "agent"`, default `"build"`):
  - `"build"`: Spawns a shell/command pane. If `command` is provided, executes it via PTY command submission (`submit_command` / OSC 133 tracked) and completes on `OSC 133;D` (`command_completed`) or PTY child exit.
  - `"agent"`: Spawns an agent pane (`agent` profile name, e.g. `"claude"`, `"agy"`, `"codex"`, default `"claude"`), applies `prompt` once ready (using `CompositePane::inject_prompt` / `agent_queue`), and completes on agent transition (`working -> idle|done|errored`) or child exit.
- **`session`** (`Option<String>`): Target session name. If omitted, uses the active session. If named and absent, creates the session without switching user focus away unless `focus: true` is passed.
- **`placement`** (`"split_h" | "split_v" | "tab" | "float" | "minimized"`, default `"split_v"`):
  - `"split_h"` / `"split_v"`: Splits inside the target session using `SplitTree`.
  - `"tab"`: Places in tabbed layout (`WorkspaceLayoutMode::Tabbed`) or adds a pane in the session.
  - `"float"`: Places in the per-session float layer (`float_layer`).
  - `"minimized"`: Minimizes immediately into the session's minimize tray (`TrayOp::Minimize`) so background builds/agents do not clutter the foreground layout while continuing to run and update tray badges.
- **`cwd`** (`Option<String>`): Working directory for the spawned pane (validated local directory when local; ignored/passed to remote shell when `remote` is set).
- **`title`** (`Option<String>`): Initial window title (sanitized via `sanitize_display`).
- **`env`** (`Option<BTreeMap<String, String>>`): Per-pane environment variables. Keys must be valid ASCII identifiers (`[A-Za-z_][A-Za-z0-9_]*`) and must not override Bilterm-reserved control variables (`BILTERM_SOCKET`, `BILTERM_PANE_ID`, `BILTERM_PANE_KEY`).
- **`worktree`** (`Option<{ slug: String, branch?: String }>`): Reuses existing `src/swarm/` worktree creation (`slug` validated via `validate_safe_name`) to create an isolated git worktree under the repo, setting `cwd` to that worktree path.
- **`remote`** (`Option<String>`): Optional named remote profile or SSH destination (validated via `validate_destination`; reuses `src/hosts/` and `src/remote/`). Remote + local `worktree` in the same job is rejected as invalid input unless `cwd` is remote-relative.
- **`status_file`** (`Option<String>`): Plain file name (validated via `validate_safe_name`, default `<job_id>.json`) written atomically (`0600`) under `<private_runtime_dir>/dispatch/`.
- **`on_done`** (`Option<{ webhook?: String, hook?: String }>`):
  - `webhook`: Must be an `http://127.0.0.1:<port>/...` or `http://[::1]:<port>/...` loopback URL. Non-loopback hosts, non-HTTP schemes, or embedded credentials are rejected at validation time.
  - `hook`: Optional shell command executed on job completion. Refused unless `[api] allow_dispatch_hooks = true` in `config.toml` (default `false`).

### Synchronous Response Payload
`pane.spawn` returns the single job descriptor; `dispatch.batch` returns `{ batch_id, jobs: [...] }`, where each item contains:
- `job_id`, `batch_id`, `pane_id`, `pane_key`, `coords` (canonical `D:(W,S,Y,P)`), `session`, `kind`, `placement`, `state` (`"running"`), `status_path` (when `status_file` enabled).

---

## 3. Architecture & Component Boundaries

### 3.1 `DispatchRegistry` (`src/wm/dispatch.rs`)
Owned privately on `WindowManager` (`ARCH-R02`):
- Stores `BTreeMap<String, DispatchJob>` keyed by `job_id` (bounded retention ring for completed jobs, e.g. 512 entries, evicting oldest finished jobs).
- Tracks `job_id`, `batch_id`, `pane_id`, `pane_key`, `kind`, `session`, `state` (`Running | Succeeded | Failed | Cancelled`), `exit_code: Option<i32>`, `started_at`, `finished_at`, `status_path: PathBuf`, and `on_done`.
- Reuses existing `WindowManager` primitives instead of duplicating layout/PTY/worktree code:
  - Session resolution/creation via `session_manager`.
  - Pane spawning and `cwd`/`env`/`command` startup via `CompositePane::spawn` / `host_ptys` check (`no_host_ptys` error if `host_ptys == false`).
  - Placement via `SplitTree`, `float_layer`, `tabbed`, and `tray` (`TrayOp::Minimize`).
  - Worktree provisioning via `src/swarm/` helpers.
  - Remote transport via `src/hosts/` / `src/remote/`.

### 3.2 Completion Detection & Non-Blocking Callbacks (`src/api/dispatch_notify.rs`)
Hooks cleanly into existing lifecycle ticks:
1. **Build jobs:** Watch `OSC 133;D;<exit>` (`command_completed` event) or child PTY exit on `pane_id`.
2. **Agent jobs:** Watch `update_agent_states` transition (`working -> idle | done | errored`) or child PTY exit on `pane_id`.
3. **Cancellation:** `dispatch.cancel` kills/closes the pane via `WindowManager::remove_pane(pane_id)` (or sends `SIGINT` when `signal_only: true`), marks state `Cancelled`, and runs the same completion emission path.

On completion:
1. Update `DispatchJob` state and `exit_code`.
2. Write `0600` JSON atomically to `<private_runtime_dir>/dispatch/<status_file>` using `secure_fs::write_private_file_atomic`:
   ```json
   {
     "version": 1,
     "job_id": "build-1",
     "batch_id": "iwq-20261219-01",
     "pane_id": 7,
     "pane_key": "pk-...",
     "coords": "d0:(w1,s2,y7,p1)",
     "kind": "build",
     "state": "succeeded",
     "exit_code": 0,
     "finished_at_epoch_ms": 1797644200000
   }
   ```
3. Emit `AutomationEvent::DispatchCompleted` onto `agent_events` / `GET /events` SSE.
4. Dispatch `on_done.webhook` on a bounded background Tokio task (`5s` connect+request timeout, redirects disabled, loopback-only target).
5. If `on_done.hook` is set and `[api] allow_dispatch_hooks = true`, execute via bounded background child process with `BILTERM_JOB_ID`, `BILTERM_BATCH_ID`, `BILTERM_PANE_KEY`, `BILTERM_STATE`, `BILTERM_EXIT_CODE`, and `BILTERM_STATUS_FILE` in its environment (never interpolating untrusted values into shell strings when passing metadata).

### 3.3 Atomicity & Partial Failure in `dispatch.batch`
- Validate **all** jobs in the batch (versions, `job_id` uniqueness, `validate_safe_name`, loopback webhook check, `allow_dispatch_hooks` gate, `host_ptys` check, remote destination check) **before** creating any session, worktree, or pane.
- If spawning job `k` fails mid-batch, roll back jobs `0..k` created in that batch (close their panes via `remove_pane` and clean up newly created ephemeral worktrees) unless `best_effort: true` is explicitly passed, in which case per-job `{ ok, error }` results are returned.

---

## 4. `UNI-R01` Surfaces (Layer 1)

Every capability lowers to `Action::Dispatch(DispatchOp)` (and `Action::PaneSpawn`) through `WindowManager::apply`:

| Capability | Colon | Key / Palette / Menu | CLI | RPC / HTTP | MCP |
|---|---|---|---|---|---|
| Spawn single pane/job | `:dispatch spawn <json\|flags>` | Palette `Dispatch: Spawn` | `bilterm pane spawn ...` / `bilterm dispatch spawn ...` | `pane.spawn` / `POST /api/dispatch/spawn` | `bilterm_dispatch` (`action=spawn`) |
| Batch dispatch | `:dispatch batch <file>` | Palette `Dispatch: Batch` | `bilterm dispatch run <file\|->` | `dispatch.batch` / `POST /api/dispatch/batch` | `bilterm_dispatch` (`action=batch`) |
| Status / list | `:dispatch list` / `:dispatch status <id>` | Palette `Dispatch: List` | `bilterm dispatch list\|status <id>` | `dispatch.list` / `dispatch.status` | `bilterm_dispatch` (`action=list\|status`) |
| Cancel job | `:dispatch cancel <id>` | Palette `Dispatch: Cancel` | `bilterm dispatch cancel <id>` | `dispatch.cancel` | `bilterm_dispatch` (`action=cancel`) |
| Watch `iWQ` queue | *(external loop)* | — *(CLI-only daemon/loop)* | `bilterm dispatch watch [--dir DIR \| --cmd CMD]` | — *(submits via `dispatch.batch`)* | — |

*(Note: `bilterm dispatch watch` is intentionally a client-side CLI loop that calls `dispatch.batch` over RPC/HTTP so `WindowManager` stays strictly decoupled from external queue polling.)*

---

## 5. Layer 2 & Layer 3 Details

### Layer 2: Helper Scripts & Templates (`scripts/dispatch/`)
- `scripts/dispatch/bilterm-dispatch.sh`: Thin POSIX shell wrapper around `bilterm dispatch run` (or `curl` to `POST /rpc` using `$BILTERM_HTTP_TOKEN_FILE`), auto-discovering the active Bilterm socket/HTTP endpoint.
- `scripts/dispatch/templates/build-and-agent.json` and `build-and-agent.toml`: Reference `v1` batch templates demonstrating parallel build verification panes (`placement: "minimized"`) + worktree agent panes (`kind: "agent"`).

### Layer 3: Decoupled `iWQ` Watcher (`bilterm dispatch watch`)
- **Directory mode (`--dir <path>`):** Polls `<path>/inbox/` (default `--poll-ms 500`), claims each `*.json` / `*.toml` job-batch file atomically by renaming to `<path>/processing/<file>`, submits to `dispatch.batch`, and moves to `<path>/done/` or `<path>/failed/` (writing an `.error.txt` sidecar on failure).
- **Command mode (`--cmd "<command>"`):** Periodically runs the user-configured emitter command (e.g. from `iWQ`), reads `v1` JSON on stdout (empty / `jobs: []` = no-op), and submits via `dispatch.batch`.
- **Single-instance / safe exit:** Handles `SIGINT`/`SIGTERM` cleanly without killing already-dispatched Bilterm panes.

---

## 6. Security & Reliability Boundaries (`SEC-R01..04`)

1. **`host_ptys` enforcement:** Reject `pane.spawn` / `dispatch.batch` immediately with `no_host_ptys` when targeting a model-only daemon (`host_ptys: false`), matching `docs/agent-guide.md`.
2. **Path confinement:** `job_id`, `batch_id`, and `status_file` are validated with `secure_fs::validate_safe_name`; status files live solely under `<private_runtime_dir>/dispatch/` (`0700` dir, `0600` atomic writes).
3. **Webhook & hook safety:**
   - `on_done.webhook` must parse as `http://127.0.0.1:<port>/...` or `http://[::1]:<port>/...` (no DNS rebinding, no external egress, no redirects, `5s` timeout, max 64 KiB payload).
   - `on_done.hook` requires `[api] allow_dispatch_hooks = true` (default `false`); `[api]` remains non-writable over RPC/HTTP/MCP.
4. **Remote safety:** `remote` targets pass `validate_destination` (`--` separator before destination, leading `-` rejected).
5. **No secret leakage:** Env overrides in `dispatch.list` / `dispatch.status` / `GET /events` / status files are **never** echoed back (keys only if inspected, values omitted).

---

## 7. Verification Strategy

1. **Unit tests (`src/wm/dispatch.rs`, `src/api/rpc_dispatch.rs`):**
   - `v1` schema validation (rejects bad `version`, path traversal in `job_id`/`status_file`, duplicate active `job_id`, non-loopback `webhook`, reserved `BILTERM_*` env overrides, `on_done.hook` when `allow_dispatch_hooks == false`).
   - Atomic batch rollback on mid-batch validation/spawn failure vs `best_effort: true`.
2. **Integration tests (`tests/dispatch_surfaces.rs`):**
   - `pane.spawn` & `dispatch.batch` across placement modes (`split_h`, `split_v`, `tab`, `float`, `minimized`), `session` creation, and `no_host_ptys` error on model-only daemon.
   - Real completion flow: build job `OSC 133;D` -> `0600` status file written -> `dispatch.completed` SSE/events emitted -> loopback mock HTTP server receives `on_done.webhook` POST.
   - Agent job launch + `working -> idle` completion trigger.
   - `UNI-R01` surface parity (colon, CLI parser, RPC, HTTP, MCP, `action_tests`).
   - Layer 3 watcher test (`bilterm dispatch watch --dir <tmp> --once`): `inbox/` -> `processing/` -> `done/`/`failed/`.
3. **Gate:** `./scripts/verify.sh` (`PASS` across all stages including `clippy`, `unit`, `t:dispatch_surfaces`, `t:api_conformance`, `t:agent_guide`).
