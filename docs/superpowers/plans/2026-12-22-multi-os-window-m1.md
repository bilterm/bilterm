# Multi-OS-Window M1: On-Demand Attach Listener + Session Pop-Out & Gather — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Spec:** `docs/superpowers/specs/2026-12-20-multi-os-window-detach-gather-design.md` (owner decisions of 2026-12-21, Section 8).
**Baseline:** `main` @ `74f808d`.

**Goal:** A user in the GUI can pop a whole session out into its own native OS window (`:session popout [name]`, Window-mode `S`, Drawer menu, RPC), keep typing in it, and bring it back with `:gather session <name>` / `:gather all` / Window-mode `E` / the child's close button, with no PTY ever killed, respawned or signalled. It works from the in-process GUI (the default GUI launch, which gets an attach listener on demand) and from a thin GUI attached to a session host (the thin GUI opens the child on its own machine). Unix only (X11 and macOS); Windows and the terminal UIs refuse with a notice.

**Motivation:** Owner request (multi-OS-window spec, Decision 1 and build order "sessions first"). No measured number; the gap is functional: today the only way to see two sessions side by side in separate OS windows is to start a headless host by hand and run `bilterm --thin-gui --session X` yourself (possible since `#351`).

**Architecture:** The host owns a private `DetachedWindowRegistry` on `WindowManager`. `Action::WindowHost(WindowHostOp)` records a `Spawning` entry with a random ticket and queues a `SpawnRequest` in an outbox, the same way `Action::OpenUrl` queues client URL opens (`src/wm/url_open.rs`). Who drains the outbox depends on the UI:

```
in-process GUI (App loop)                         session host (headless) + thin GUI client
-------------------------                         -----------------------------------------
apply(WindowHost::DetachSession)                   client Event -> apply(WindowHost::DetachSession)
  -> registry: Spawning{ticket}                      -> registry: Spawning{ticket}
  -> outbox: SpawnRequest                            -> outbox: SpawnRequest
GuiLive::pump                                      host_compose: send_detach_spawns(client)
  -> ensure on-demand attach listener                -> HostMsg::DetachSpawn{..} to that client
     (scoped clients only)                              (only if it has cap "detach_spawn")
  -> LocalSpawner: bilterm --thin-gui              thin GUI client (gesture-gated, like OpenUrl)
     --detached-child --socket S                     -> LocalSpawner: bilterm --thin-gui
     --session X --ticket-file F                        --detached-child --socket <own socket> ...
child: Hello/Attach(scope Session X) + DetachClaim{ticket}
host tick: claim -> Live{client_id}; client gone -> drop record (= gathered)
gather: Bye{Gathered} -> child exits 0, never reconnects
```

**Tech stack:** Rust 2024, `tokio`, `serde`, existing attach v2 protocol, `scripts/verify.sh`.

---

## Contracts

All new WM state is private (`ARCH-R02`); only the methods listed here are public.

### C1. Wire (`src/attach/msg.rs`, `src/attach/sideband.rs`, `src/attach/limits.rs`)

```rust
// ByeReason: new variant, appended before `Unknown`.
Gathered,

// ClientMsg: new variant. Sent once, right after `Attach`, only by a child started with
// --ticket-file. Correlation, not authentication (the socket is 0600 + peer-uid checked).
DetachClaim { ticket: String },            // ticket: 32 hex chars, else BadRequest

// HostMsg: new variant. Host asks the client that issued the pop-out to open the child locally.
DetachSpawn { window_id: u64, session: String, ticket: String },

// sideband.rs
pub const CAP_DETACH_SPAWN: &str = "detach_spawn";   // advertised by the thin GUI only

// limits.rs
pub const MAX_DETACHED_WINDOWS: usize = 8;           // per host; counted inside MAX_ATTACH_CLIENTS
pub const DETACH_CLAIM_TIMEOUT: Duration = Duration::from_secs(10);
```

`MsgType` gains `DetachClaim` and `DetachSpawn`. Existing golden vectors stay byte-identical (no existing message changes shape).

### C2. Client behaviour (`src/thin/session_core.rs`, `src/thin/gui/mod.rs`)

```rust
// GuiLaunch (from #351) gains:
pub detached_child: bool,          // --detached-child
pub ticket_file: Option<PathBuf>,  // --ticket-file PATH (requires --detached-child)

// session_core: one pure function the GUI session consults.
pub fn bye_detached(reason: ByeReason) -> Outcome;   // every reason -> Exit (Gathered/ClientQuit/HostShutdown -> EXIT_OK=0, others -> their exit code)
```

With `detached_child`: every `Bye` goes through `bye_detached`, and `Drive::Lost` (EOF, I/O error) exits with `EXIT_HOST_SHUTDOWN` instead of calling `reconnect`. The child reads the ticket file once, deletes it, and sends `DetachClaim` after `Attach`. On macOS it sets `NSApplicationActivationPolicyAccessory` before the window opens.

`gui_caps()` adds `CAP_DETACH_SPAWN` on unix. On `HostMsg::DetachSpawn` the thin GUI calls `HostSink::detach_spawn(&req)`, honoured only within `OPEN_URL_GESTURE_WINDOW` of a local click or key press (same rule as `OpenUrl`).

### C3. WM model (`src/wm/detach/{mod,op,registry,ticket,outbox}.rs`)

```rust
pub type DetachedWindowId = u64;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DetachTarget { Session { name: String } }       // Window/Panel arrive in M2/M3

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DetachedState {
    Spawning { ticket: String, since: Instant },
    Live { client_id: u64 },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "scope", rename_all = "snake_case")]
pub enum GatherScope { All, Session { name: String }, Window { id: DetachedWindowId } }

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum WindowHostOp {
    DetachSession { session: Option<String> },   // None = active session
    Gather { scope: GatherScope },
    ListDetached,
}

pub struct SpawnRequest { pub id: DetachedWindowId, pub session: String, pub ticket: String }

/// Where a pop-out opens. Set per input like `UrlOpenTarget`.
pub enum DetachSpawnTarget {
    Local,                                  // in-process GUI: spawn here
    Client { can_spawn: bool },             // thin client that sent the input
    Unavailable(&'static str),              // TUI, Windows, headless RPC with no GUI client
}

impl WindowManager {
    pub fn set_detach_spawn_target(&mut self, t: DetachSpawnTarget);
    pub fn take_detach_spawns(&mut self) -> Vec<SpawnRequest>;
    pub fn take_detach_byes(&mut self) -> Vec<u64>;                   // client ids to send Bye{Gathered}
    pub fn detach_claim(&mut self, client_id: u64, ticket: &str) -> Result<DetachedWindowId, String>;
    pub fn detach_reconcile(&mut self, live_clients: &BTreeSet<u64>, now: Instant) -> bool;
    pub fn detach_spawn_failed(&mut self, id: DetachedWindowId, why: &str);
    pub fn detached_session_window(&self, session: &str) -> Option<DetachedWindowId>;
    pub fn detached_sessions_json(&self) -> JsonValue;
    pub fn fit_session_to(&mut self, session: &str, cols: u16, rows: u16) -> bool; // resize that session's PTYs
}
```

Ticket: `crate::secure_fs::random_token_hex()` truncated to 32 hex chars (128 bits); single use; dropped on claim, on timeout, or on gather.

### C4. Action and surfaces (`UNI-R01`)

| Capability | Mouse | Keys (Window mode) | Colon | Palette / F1 | RPC / ctl / MCP |
|---|---|---|---|---|---|
| Pop out session | Drawer session-row menu "Pop out to OS window" | `S` | `:session popout [name]` | `Session: Pop Out to OS Window` | `window.detach {kind:"session", session?}`; `bilterm ctl window.detach`; MCP `bilterm_colon_command` |
| Gather all | Drawer header `[Gather]` chip (only while something is detached) | `E` | `:gather` / `:gather all` | `Gather: Pull All OS Windows Back` | `window.gather {scope:"all"}` |
| Gather one session | child window close button | — | `:gather session <name>` | `Gather: Session` | `window.gather {scope:"session", name}` |
| Gather one window | child window close button | — | `:gather win <id>` | `Gather: Window` | `window.gather {scope:"window", id}` |
| List | Drawer session rows show `[OS#n]` | — | `:window os-list` | `Window: List Detached OS Windows` | `window.detached.list` |

`Action::WindowHost(WindowHostOp)` runs through `WindowManager::apply`. Over RPC/MCP the ops are not config writes (no write gate), but `Role::Ro` attach clients may not run them.

### C5. In-process listener (`src/attach/host.rs`, `src/api/live.rs`)

```rust
/// Like `start_attach`, for a non-host workspace (the in-process GUI): scoped clients only.
#[cfg(unix)]
pub fn start_attach_scoped_only(runtime_dir: &Path, name: &str, plane: &mut AutomationControlPlane) -> Result<AttachRuntime>;

impl GuiLive {
    pub fn ensure_attach(&mut self) -> Result<&Path, String>;   // idempotent; name "gui-<pid>"
}
```

A `Full`-scope `Attach` on this listener is refused with `ErrorCode::BadRequest` ("this host serves detached windows only"). `GuiLive::start` captures `tokio::runtime::Handle::current()` so `ensure_attach` can spawn the accept loop later from the synchronous GUI loop.

---

## Global constraints

- **Zero PTY loss:** pop-out, gather, child crash, child close and host shutdown never kill, respawn or signal a pane's child. Every e2e test asserts the session's shell PID is unchanged.
- **Primary UI isolation:** a detached session is never the primary window's active session. Popping out the active session first switches the primary to the most recently used other session (`parked_seq`). Switching the primary into a detached session is refused with a notice.
- **No reconnect loops:** a `--detached-child` thin GUI never calls `reconnect`.
- **Wire compatibility:** `src/attach/golden_tests.rs` and `src/attach/v2_golden_tests.rs` pass unchanged; new messages get new golden rows.
- **Routing unchanged:** a bare `bilterm`, `bilterm --gui` and `bilterm --thin-gui` behave as today until a pop-out is requested. No listener is bound before the first pop-out.
- **Security:** sockets `0600` with a peer-uid check (reused). Session names go through `validate_safe_name` and the existing `resolve_attach_scope`. Ticket files are written with `write_private_file_atomic` in `ensure_private_dir(runtime/detach)`, deleted by the child on read, and never logged. Child argv carries no secret.
- **Size (`ARCH-R04`):** all new logic is in new files; existing files get one-line hooks. `src/wm/mod.rs` (1178) and `src/colon_command/execute_wm.rs` (1190) get at most 3 lines each; route the executor through `src/colon_command/execute_detach.rs`.
- **Never run `cargo fmt` on the crate or `git add -A`** (legacy fmt drift). Stage files explicitly.
- **Verification:** `scripts/verify.sh` (one line); the merge gate is `scripts/ci-local.sh`. Run heavy builds on the remote build host.

---

## Plan decisions (confirmed by the owner 2026-12-22, all as listed)

1. **Popping out the only session:** refused with "create another session first". The spec's sole-pane placeholder card is an M2 concern.
2. **Switching the primary into a detached session:** refused with "session X is in OS window #n; `:gather session X` brings it back". Raising the child window is deferred to M2.
3. **Where gathered sessions land:** `:gather session X` switches the primary to X. `:gather all` and the child's close button leave the primary's current session alone; gathered sessions go back to the parked list.
4. **Close button:** the child exits and the host treats the EOF as a gather. `ClosePolicy::Hide` is deferred.
5. **Thin `--remote` clients:** they do not advertise `detach_spawn` in M1 (the thin GUI refuses `--remote` today), so a pop-out from them is refused with a notice.

---

## Pre-build test matrix

| # | Case | Tier | Where |
|---|---|---|---|
| W1 | `Gathered`, `DetachClaim`, `DetachSpawn` round-trip; existing golden vectors unchanged | unit | `src/attach/msg_tests.rs`, `v2_golden_tests.rs` |
| W2 | Old-client decode of an unknown `ByeReason` still maps to `Unknown` | unit | `msg_tests.rs` |
| K1 | `bye_detached`: every reason exits; `Gathered`/`ClientQuit`/`HostShutdown` exit 0 | unit | `session_core_tests.rs` |
| K2 | Detached child: `Lost` exits, never calls reconnect (fake connector counts zero dials) | unit | `src/thin/gui/session_tests.rs` |
| K3 | `parse_launch`: `--ticket-file` without `--detached-child` is a usage error; both flags parse | unit | `src/thin/gui/mod.rs` `launch_tests` |
| K4 | Ticket file read once and deleted; missing or unreadable file is a usage error (exit 2); a ticket that is not 32 hex chars is refused before connecting | unit | `launch_tests` |
| K5 | `DetachSpawn` without a recent gesture is ignored with a notice; with a gesture the sink is called once | unit | `session_core_tests.rs` |
| R1 | Pop out a parked session: `Spawning` record + one `SpawnRequest`; primary unchanged | unit | `src/wm/detach/registry_tests.rs` |
| R2 | Pop out the active session: primary switches to the MRU other session first | unit | same |
| R3 | Pop out the only session: refused, no record, no request | unit | same |
| R4 | Pop out an already detached session: no second record or request; status says it is already in OS window #n | unit | same |
| R5 | Unknown or unsafe session name: refused | unit | same |
| R6 | Claim with the right ticket moves to `Live`; a wrong, reused or expired ticket is refused | unit | same |
| R7 | Reconcile: `Live` client gone means the record is dropped (gather) and the session is parked; `Spawning` past `DETACH_CLAIM_TIMEOUT` means dropped plus a notice | unit | same |
| R8 | Gather session/all/window: queues `Bye{Gathered}` for each matching `Live` client; `Spawning` records are dropped; gather of nothing is a no-op with a notice | unit | same |
| R9 | `MAX_DETACHED_WINDOWS` reached: refused | unit | same |
| R10 | Switching the primary into a detached session is refused (`switch_or_create_session`, Session List activate, Drawer jump) | unit | same |
| R11 | `DetachSpawnTarget::Unavailable` / `Client{can_spawn:false}`: refused with a reason, no record | unit | same |
| R12 | `fit_session_to` resizes every pane of a parked session to its laid-out rect; the active session is untouched | unit | `src/wm/detach/fit_tests.rs` |
| A1 | Every `WindowHostOp` reachable from keymap/colon/RPC; colon round-trip | unit | `src/action_tests.rs` |
| A2 | Parser: `:session popout`, `:session popout x`, `:gather`, `:gather all`, `:gather session x`, `:gather win 3`, `:window os-list`; bad forms give an error | unit | `src/colon_command/parse_detach.rs` tests |
| A3 | Window mode `S` and `E` lower to the right actions; no table collision | unit | `window_mode_tables` tests |
| A4 | Catalog drift: completion, palette, help, `RPC_METHODS`, conformance sweep | unit + integration | existing drift tests, `tests/api_conformance.rs` |
| P1 | Plane: `DetachClaim` from a scoped client reaches `detach_claim`; from a full-scope client it is refused | unit | `src/api/rpc_detach_tests.rs` |
| P2 | Plane: a scoped client's viewport change calls `fit_session_to` only for its `Live` detached session | unit | same |
| P3 | Plane: `take_detach_byes` are sent as `Bye{Gathered}` to exactly those clients | unit | same |
| P4 | Thin host: a pop-out from a client with `detach_spawn` sends `DetachSpawn` to that client only; without the cap it is refused | unit | `src/attach/detach_route_tests.rs` |
| L1 | `start_attach_scoped_only` on a non-host plane binds `0600`; a `Full` attach is refused; a session-scoped attach is composed | integration | `src/attach/detach_route_tests.rs` |
| L2 | `GuiLive::ensure_attach` is idempotent and binds nothing before the first call | unit | `src/api/live.rs` tests |
| E1 | In-process GUI (Xvfb): `ctl window.detach` opens a child; marker typed in the child reaches the shell; shell PID unchanged; `ctl window.gather` makes the child exit 0; record gone | system | `tests/multi_os_window.rs` |
| E2 | In-process GUI: kill -9 the child; the record is reconciled within 2 s; session parked; shell alive | system | same |
| E3 | Session host + thin GUI with `--thin-gui`: pop-out via Window mode `S` opens the child from the thin GUI process; gather works | system | same |
| E4 | Host `:quit --end`: children exit (no reconnect), no zombie windows | system | same |
| E5 | `restart --live` with a detached child: child exits first, restart succeeds, session intact | system | `tests/daemon_restart_live.rs` (new case) |
| S1 | Child argv contains no ticket; the ticket file is `0600` and gone after the claim | security | `tests/multi_os_window.rs` |

---

## Parallel execution map

| Wave | Tasks | Files owned | Depends on |
|---|---|---|---|
| 1 | T1 wire | `src/attach/{msg,sideband,limits}.rs`, `msg_tests.rs`, `v2_golden_tests.rs` | — |
| 2 | T2 child flags · T3 WM model | T2: `src/thin/{session_core,session_core_tests}.rs`, `src/thin/gui/{mod,session,session_tests}.rs`, `src/ui/gui_macos/thin_cocoa.rs` · T3: `src/wm/detach/**`, 1-line hooks in `src/wm/mod.rs`, `src/wm/session_manager.rs` | T1 |
| 3 | T4 action and surfaces · T5 plane | T4: `src/action.rs`, `src/colon_command/{parse_detach,execute_detach}.rs`, `parse.rs`/`execute_wm.rs` hooks, `src/input/window_mode_tables.rs`, `src/pane/completion.rs`, `src/command_registry.rs`, `src/api/rpc_detach.rs` (RPC methods), `src/api/rpc.rs` (`RPC_METHODS`) · T5: `src/api/rpc_detach_attach.rs`, `src/api/host_tick.rs`, `src/api/host_compose.rs` hooks | T3 (T5 also T1) |
| 4 | T6 in-process listener and spawner · T7 thin-host route | T6: `src/attach/host.rs`, `src/api/live.rs`, `src/app.rs`, `src/wm/detach/spawn.rs` · T7: `src/api/host_compose.rs`, `src/thin/gui/session.rs`, `src/attach/detach_route_tests.rs` | T2, T4, T5 |
| 5 | T8 restart gather-first · T9 Drawer entry | T8: `src/daemon/restart_live.rs` · T9: `src/wm/drawer/menu.rs`, Drawer header chip | T4 |
| 6 | T10 e2e · T11 docs | `tests/multi_os_window.rs` · user guide, `AGENTS.md`, `docs/agent-guide.md`, spec status | all |

---

## Tasks

### Task 1: Wire additions
**Files:** `src/attach/msg.rs`, `src/attach/sideband.rs`, `src/attach/limits.rs`, `src/attach/msg_tests.rs`, `src/attach/v2_golden_tests.rs`
**Produces:** C1.
- [ ] Write failing tests W1, W2 (new golden rows for `DetachClaim`, `DetachSpawn`, `Bye{gathered}`).
- [ ] Add the variants, `MsgType` arms, the capability constant and the limits. Make `conn.rs` treat an unexpected `DetachClaim` on a v1 link as `BadRequest` (no panic).
- [ ] `scripts/verify.sh --quick` → PASS; existing golden rows untouched (`git diff` shows only added rows).

### Task 2: `--detached-child` thin GUI child
**Files:** `src/thin/gui/mod.rs`, `src/thin/gui/session.rs`, `src/thin/gui/session_tests.rs`, `src/thin/session_core.rs`, `src/thin/session_core_tests.rs`, `src/thin/screen.rs`, `src/ui/gui_macos/thin_cocoa.rs`
**Consumes:** C1. **Produces:** C2.
- [ ] Write failing tests K1–K5.
- [ ] Extend `GuiLaunch`/`parse_launch`; read and delete the ticket file before connecting; send `DetachClaim` after `Attach`.
- [ ] Add a `detached: bool` to the GUI session driver; route `Bye` through `bye_detached` and make `Drive::Lost` exit instead of calling `reconnect` (`src/thin/gui/session.rs:152`).
- [ ] Add `CAP_DETACH_SPAWN` to `gui_caps()` (unix), `Applied::DetachSpawn` in `src/thin/screen.rs`, and a gesture-gated `HostSink::detach_spawn` (the real spawning lands in T7; here a stub that returns "not supported" plus the gate).
- [ ] macOS: set the `Accessory` activation policy when `detached_child` is set (manual check noted in T10).
- [ ] `scripts/verify.sh --quick` → PASS.

### Task 3: WM detach model
**Files:** new `src/wm/detach/{mod,op,registry,ticket,outbox}.rs`, `src/wm/detach/registry_tests.rs`, `src/wm/detach/fit.rs`, `fit_tests.rs`; hooks: a field in `WindowManager` (`src/wm/mod.rs`), a guard in `switch_or_create_session` (`src/wm/session_manager.rs:378`) and in Session List / Drawer jump if they bypass it.
**Produces:** C3.
- [ ] Write failing tests R1–R12.
- [ ] Implement the registry, tickets, outbox, `DetachSpawnTarget` (default `Unavailable("needs the GUI")`), the switch guard and the MRU switch for an active-session pop-out.
- [ ] `fit_session_to`: share the geometry `compose_scoped` uses (`src/wm/host_compose_scoped.rs:169`) through one helper and call `resize_viewport` on each pane of the parked session in `background_sessions`; never touch the active session.
- [ ] `scripts/verify.sh --quick` → PASS.

### Task 4: Action, colon, keys, palette, RPC
**Files:** `src/action.rs`, `src/action_tests.rs`, new `src/colon_command/{parse_detach,execute_detach}.rs`, one-line hooks in `src/colon_command/{parse,execute_wm}.rs`, `src/input/window_mode_tables.rs`, `src/pane/completion.rs`, `src/command_registry.rs`, new `src/api/rpc_detach.rs`, `src/api/rpc.rs` (`dispatch_method` + `RPC_METHODS`), `src/api/rpc_dispatch.rs` if that is where methods route
**Consumes:** C3. **Produces:** C4.
- [ ] Write failing tests A1–A4.
- [ ] `Action::WindowHost(WindowHostOp)` with `colon_form`; parser and executor; `:window os-list` returns structured data via `take_command_data`.
- [ ] Window mode `S` → `DetachSession{session:None}`, `E` → `Gather{All}`; palette, completion and help lines.
- [ ] RPC `window.detach`, `window.gather`, `window.detached.list` lower to the same actions; MCP is reached through `bilterm_colon_command` (no new tool).
- [ ] `scripts/verify.sh --only clippy unit t:api_conformance` → PASS.

### Task 5: Control-plane detach tick
**Files:** new `src/api/rpc_detach_attach.rs`, `src/api/rpc_detach_tests.rs`; hooks in `src/api/host_tick.rs` (`host_tick`) and the conn path that turns `DetachClaim` into a `HostRequest`
**Consumes:** C1, C3.
- [ ] Write failing tests P1–P3.
- [ ] `AutomationControlPlane::detach_tick(&mut self, now)`: route claims to `detach_claim` (scoped clients only); `detach_reconcile` against the registry's live client ids; for each `Live` record whose client viewport (`AttachHub::scoped_clients`) changed, call `fit_session_to`; send `take_detach_byes()` as `Bye{Gathered}`.
- [ ] Call it from `host_tick` after the drains.
- [ ] `scripts/verify.sh --quick` → PASS.

### Task 6: On-demand listener and local spawner (in-process GUI)
**Files:** `src/attach/host.rs`, `src/api/live.rs`, `src/app.rs` (`pump_gui_live`), new `src/wm/detach/spawn.rs`
**Consumes:** C2–C5.
- [ ] Write failing tests L1, L2, plus spawner unit tests with a fake `WindowHostBackend` (argv shape, no ticket in argv, ticket file `0600`, child reaped on exit).
- [ ] `start_attach_scoped_only` (shares the body of `start_attach` minus the `is_host` check; refuses `Full` scopes in the handshake via a `HostInfo` flag).
- [ ] `GuiLive`: capture the runtime handle; `ensure_attach`; in `pump`, lend `wm` to the plane and run `drain_attach_requests`, `drain_compose_requests`, `detach_tick`, `compose_publish`, `attach_publish` only once the listener exists.
- [ ] `App::pump_gui_live`: set `DetachSpawnTarget::Local` for local input (on unix with `GuiLive` present); after the pump, drain `take_detach_spawns()`, `ensure_attach()`, then spawn `current_exe() --thin-gui --detached-child --socket <path> --session <name> --ticket-file <file>`; on error call `detach_spawn_failed`.
- [ ] `scripts/verify.sh --quick` → PASS.

### Task 7: Thin-host route
**Files:** `src/api/host_compose.rs` (`apply_client_event`, next to `send_url_opens`), `src/thin/gui/session.rs`, new `src/attach/detach_route_tests.rs`
- [ ] Write failing test P4.
- [ ] In `apply_client_event`, set `DetachSpawnTarget::Client{can_spawn: client_has_cap(CAP_DETACH_SPAWN)}` around dispatch (reset to `Unavailable` after, like the URL target); then `send_detach_spawns(client)` sends `HostMsg::DetachSpawn` for each queued request.
- [ ] RPC calls on a headless host run with `Unavailable("no GUI client; pop out from a thin GUI window")`.
- [ ] Thin GUI `HostSink::detach_spawn`: reuse `spawn.rs` with its own transport's socket path (`Transport::Local` → `attach_socket_path_in(runtime, name)`, `Transport::Socket(p)` → `p`); write the ticket file locally.
- [ ] `scripts/verify.sh --quick` → PASS.

### Task 8: `restart --live` gathers first
**Files:** `src/daemon/restart_live.rs` (`restart_live`, line 187)
- [ ] Write failing case E5 (or a unit test with a fake registry if the e2e is too slow).
- [ ] Before staging, apply `WindowHost(Gather{All})` and run one `detach_tick` so `Bye{Gathered}` is flushed.
- [ ] `scripts/verify.sh --only t:daemon_restart_live` → PASS.

### Task 9: Drawer entry and chip
**Files:** `src/wm/drawer/menu.rs` (`NavigatorMenuEntry::PopOut`, appended last so `:drawer menu pick <n>` numbers stay stable), Drawer header `[Gather]` chip and `[OS#n]` row badge (renderer + hit table)
- [ ] Failing tests: the menu entry applies `DetachSession{Some(row session)}`; a chip click applies `Gather{All}`; the badge only shows for detached sessions.
- [ ] Implement; update the Drawer goldens only where the chip or badge shows.
- [ ] `scripts/verify.sh --quick` → PASS.

### Task 10: End-to-end
**Files:** new `tests/multi_os_window.rs` (reuse the harnesses in `tests/gui_live_socket.rs` and `tests/thin_gui_x11_e2e.rs`; `tests/common/mod.rs` deadlines; visible SKIP without Xvfb)
- [ ] E1–E4 and S1. Child windows are found by their PID (the `--detached-child` argv) and the thin GUI dump file.
- [ ] Manual macOS check: child has no extra Dock icon; close button gathers; listed in `docs/CHECKPOINT.md` until done.
- [ ] `scripts/verify.sh` → PASS; then `scripts/ci-local.sh` before any PR.

### Task 11: Docs
**Files:** `docs/user-guide/19-thin-gui.md` (or a new chapter 20 "Detached OS windows"), `AGENTS.md` architecture bullet, `docs/agent-guide.md` (`tests/agent_guide.rs` checks names), spec status line "M1 implemented"
- [ ] `scripts/verify.sh --only t:agent_guide` → PASS.

---

## Threats and failure modes

| Risk | Mitigation |
|---|---|
| Another same-user process claims a ticket | Accepted: same uid can already attach. The ticket is single-use, 128-bit, 10 s TTL and never in argv or logs. |
| Child never connects (missing DISPLAY, crash at start) | `DETACH_CLAIM_TIMEOUT` drops the record with a notice; the session stays parked; the spawner reaps the child. |
| Child hangs instead of exiting on Bye | Host closes the connection after sending Bye (existing behaviour); the record is dropped on client loss regardless. |
| Primary and child fight over PTY size | A detached session can never be the primary's active session (switch guard); only the claimed client's viewport resizes it. |
| In-process listener exposes the whole GUI workspace | `Full` scope refused on that listener; scoped attaches only. |
| Composing in a non-host workspace differs from a host (GUI pane geometry) | L1 composes a scoped session from a non-host WM; fix in T6 if `compose_scoped` assumes `tui_cell_grid_mode`. |
| GUI quit while children are live | In-process quit drops `GuiLive`, which drops `AttachRuntime` and sends `Bye{HostShutdown}`; children exit (K1, E4). |
| `restart --live` leaves orphans | T8 gathers first. |
| Old thin client on a new host | It doesn't advertise `detach_spawn`, so a pop-out is refused with a notice. An old host never sends `DetachSpawn`. |

## Verification plan

1. Per task: the `scripts/verify.sh` stage named in the task → `PASS`.
2. After T10: `scripts/verify.sh` → `PASS n/n` with no new SKIPs in `target/verify/skips.txt` on a host with Xvfb.
3. Before the PR: `scripts/ci-local.sh` → PASS (on the remote build host, `xvfb-run -a`).
4. Manual: macOS `Accessory` Dock check and close-to-gather.
