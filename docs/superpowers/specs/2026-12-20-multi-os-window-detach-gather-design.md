# Multi-OS-Window Detach, Floating Containment & Gather Design Specification

**Date:** 2026-12-20  
**Status:** Approved. Owner decisions of 2026-12-21 (Section 8) supersede the 2026-12-20 "all recommended" entries for Decisions 4 and 6. Ready for M1 implementation planning.  
**Baseline:** `main` @ `74f808d` (includes `#347` Scoped Remote Attach, `#348` `:session list` popup, `#351` thin GUI `--socket`/`--session`/`--window`/`--pane`/`--ro`, `#335` iWQ Dispatch, `#336` Director Core, 3X1/3X2 Explorer)  
**Scope:** Let sessions, single panes and (later) auxiliary panels tear off into native OS windows on demand while keeping their internal floating panes, and provide **Gather** to re-combine everything with zero PTY loss. There is no single/multi UI mode switch.

---

## 1. Goal & User Experience

Operators managing dozens of concurrent sessions need two ways to arrange their workspace without restarting processes or losing shell state:

1. **Contained (default):** Everything — tiled/stacked/tabbed sessions, intra-window floating panes (`FloatLayer`/`ZStack`), Drawer, Agent Manager, Director Console, and Quick Terminal — renders inside one OS window (or one terminal).
2. **Detached on demand:** Individual **sessions**, **single panes/windows**, and (later) **auxiliary panels** tear off into independent native OS windows across monitors and virtual desktops, each by an explicit command (`:session popout`, `:detach-window`, `:panel popout`, keys `S`/`e`, titlebar button). There is no mode switch to turn this on or off (Decision 4); `:gather all` returns to fully contained.

### Two-Tier Containment Model
- **Inside a window (Intra-window floating):** A session OS window keeps Bilterm's existing `SplitTree`, `ZStack`, and `FloatLayer` intact. Floating panes (terminals, browsers, 3D explorer, utility overlays) float *inside* their owning session window, moving and stacking within that window's viewport.
- **Between windows (OS-window tear-off):** Tearing off a **session** moves its entire layout (splits + its internal floating panes) into its own native OS window. Tearing off a **single pane/window** extracts that pane into a dedicated native OS window while keeping its PTY owned by the parent host session.
- **Auxiliary panels (M3+; M3 ships the Drawer only, the rest follow one at a time):** The following panels can pop out into dedicated OS windows independently of the primary workspace:
  - `Drawer` (`WorkspaceDrawer` — Navigator sessions/windows/panes/fleet tree)
  - `AgentsList` (`AgentsListState` — agent status list)
  - `AgentsTraffic` (`AgentsWindowState` — agent traffic graph)
  - `AgentsHud` (`AgentsHudState` — mission control HUD)
  - `DirectorConsole` (`Modal::DirectorConsole` / `DirectorState` — unblock console)
  - `QuickTerminal` (`QuickTerminal` — persistent drop-down/floating shell)
- **Gather (Non-destructive Re-integration):** Triggering **Gather** pulls detached OS windows back into the primary OS window:
  - **Gather All:** Re-integrates all detached sessions, torn-out panes, and auxiliary panels (the workspace is fully contained again).
  - **Gather Panels:** Pulls back only auxiliary panels (`Drawer`, Agent Manager windows, `DirectorConsole`, `QuickTerminal`).
  - **Gather Session `<name>`:** Pulls back a detached session window and any torn-out panes belonging to `<name>`.
  - **Gather Window `<id>`:** Pulls back one specific detached OS window.
  - **Invariant:** Detach and Gather **never** kill, respawn, or SIGHUP any PTY. Pane scrollback, focus history, `z_stack` order, `FloatLayer` positions, and remembered `LeafSlot` positions are preserved.

### Pure TUI Graceful Degradation
When running in a terminal emulator (`--tui` or thin TUI over SSH), Bilterm cannot spawn native OS windows. In pure TUI mode:
- **Detach Window / Panel:** Falls back cleanly to promoting the target into the in-window `FloatLayer` (for panes) or opening/focusing it as a floating overlay / `Tabbed` view, with a clear status notice (optional opt-in `tmux` new-window backend is out of scope for M0–M3).
- **Gather:** Unfloats/re-docks those panels inside the current terminal frame so the command remains valid and idempotent across GUI and TUI (`UNI-R01`).
- **Windows (until M4):** the same in-window float fallback applies in the Windows GUI until the named-pipe attach transport lands (Decision 6b).

---

## 2. Codebase Grounding (`main` @ `6ab1fd3`, gaps updated at `74f808d`)

### 2.1 Critical Finding: Zero-`winit` Native Window Stack
Bilterm has **no `winit` dependency** (`Cargo.toml`). It implements three zero-dependency native window loops:
- **Linux / X11:** `src/ui/gui_font/linux_x11.rs` (`run_x11_gui_window`) and `src/ui/gui_font/linux_x11/thin_x11.rs` (`run_thin_x11`) — raw `dlopen("libX11")` + Xft/Fontconfig. Wayland works via XWayland today; there is no native Wayland client.
- **macOS / AppKit:** `src/ui/gui_macos.rs` (`run_macos_gui_window`) and `src/ui/gui_macos/thin_cocoa.rs` (`run_thin_cocoa`) — raw `objc_msgSend` + CoreText/QuartzCore.
- **Windows / Win32:** `src/ui/gui_window.rs` (`run_native_gui_window`) + `src/ui/gui_font/win32_gdi.rs` — raw Win32 + GDI/ClearType. `THIN_GUI_SUPPORTED` is currently `cfg!(unix)` (`src/thin/mod.rs:116`) because the attach socket transport is Unix-only today.

### 2.2 Reusable Existing Foundations
| Area | Exact Modules / Types | What We Reuse |
|---|---|---|
| **Scoped Attach (`#347`)** | `src/attach/scope.rs`: `AttachScope`, `ResolvedScope`, `ScopeCatalog`, `SessionCatalog`, `resolve_attach_scope`, `parse_window_coord`, `parse_pane_list` | Server-validated session/pane/window scoping with fail-closed `allows_action` policy and `validate_safe_name` checks. |
| **Attach Hub (`#347`)** | `src/attach/hub.rs`: `AttachHub::join_scoped`, `scoped_clients`, `publish_scoped_screen`, `publish_scoped_frames`, `scope_of`, `send_to` | Independent per-client `watch` channel and viewport `(cols, rows)`; bypasses `SizeOwner` so detached windows never shrink the primary window. |
| **Scoped Host Compositor (`#347`)** | `src/wm/host_view.rs` (`scope_catalog`, `layout_scoped`, `frames_scoped`), `src/wm/host_compose_scoped.rs` (`compose_scoped`, `scoped_default_pane`, `pane_is_bracketed_paste_in_session`), `src/api/host_compose.rs` (`compose_publish_scoped`, `apply_scoped_client_event`), `src/wm/pane_input.rs` (`pane_input_bytes_in_session`) | Renders active *or parked* `background_sessions` at each detached window's own `(cols, rows)` without switching the host's active session; routes input straight to parked panes honoring `is_read_only()` and DECSET 2004. |
| **Thin GUI Client** | `src/thin/gui/mod.rs` (`WindowEnds`, `ToWindow`, `FromWindow`, `ChannelSink`, `gui_client_info`, `gui_caps`), `src/thin/gui/window_core.rs` (`WakeRx`, `wait_readable`, `ClientZoom`, `grid_for`), `src/thin/gui/mac_core.rs` (`MacGeometry`, `ResizeGate`), `src/thin/connect.rs` (`Connector`, `ThinLink`, `BoxStream`) | Complete event-driven X11 and Cocoa thin-window runners with per-monitor DPI (`Xft.dpi` / `backingScaleFactor`), client-local zoom, wake pipes, and live-resize gating. |
| **Intra-Window Float & Topology** | `src/wm/float_layer.rs` (`FloatLayer`, `float_window_quiet`, `unfloat_window_quiet`, `float_layer_full_split_tree`), `src/wm/tray/slot.rs` (`LeafSlot`, `slot_of`, `restore_leaf`), `src/wm/window_manage.rs` (`BackgroundSessionState`, `WindowManageState`, `session_list_cache` from `#348`) | Remembers tiled `LeafSlot` on extract/float and restores it on gather/unfloat; holds live parked PTYs in `background_sessions`. |
| **Auxiliary Panel State** | `src/wm/drawer.rs` (`WorkspaceDrawer`), `src/wm/agents_list.rs` (`AgentsListState`), `src/wm/agents_window.rs` (`AgentsWindowState`), `src/wm/director/` (`DirectorState`, `Modal::DirectorConsole`, `#336`), `src/wm/quick_terminal/mod.rs` (`QuickTerminal`), `src/wm/dispatch/` (`#335`) | Existing state structs remain owned by the single host `WindowManager`; detached OS windows are views/controllers over them. |
| **Quit & Security** | `src/wm/quit_confirm.rs` (`QuitConfirm`, `QuitIntent`, `set_user_gesture`), `src/secure_fs.rs` (`ensure_private_dir`, `write_private_file_atomic`, `validate_safe_name`) | User-gesture gating for quit confirmation and `0700`/`0600` confinement for runtime sockets and attach tickets. |

### 2.3 Existing Gaps & Limits to Account For
1. **No `AttachScope::Panel`:** `AttachScope` (`src/attach/scope.rs:23`) only models `Full`, `Session(String)`, and `Panes { session, panes }`.
2. **Thin GUI scope flags (fixed by `#351`):** `bilterm --thin-gui` now takes `--socket`, `--session`, `--window`, `--pane` and `--ro` (`src/thin/gui/mod.rs::parse_launch`) and refuses `--remote` with a usage error. Routing is unchanged: these flags reach the thin GUI only with an explicit `--thin-gui`, which is exactly how the host spawns children.
2a. **In-process GUI has no attach listener:** the attach socket is started only for `--headless --attach` (`src/main.rs:680`, `attach::host::start_attach`). `DEFAULT_GUI_UI` is in-process (`src/thin/mod.rs:119`), so the usual GUI launch has nothing for a child to connect to. Decision 1: the in-process GUI starts the attach listener on demand at the first tear-off (Section 3).
2b. **Thin clients reconnect on host shutdown:** `session_core::bye` maps `ByeReason::HostShutdown` to a reconnect and treats an unknown reason as "no reconnect". A detached child must instead exit when the host goes away or gathers it (Sections 4.3 and 5).
2c. **Live restart drops detach state:** `daemon restart --live` / `session_transfer` does not carry a detached-window registry. Until it does, a live restart gathers everything first (Section 4.3).
3. **Scoped input/action gaps:** `apply_scoped_client_event` (`src/api/host_compose.rs:256`) drops `ClientEvent::Mouse`, `Focus`, and `KeyKind::Release` and forwards keys raw to `scoped_default_pane` rather than dispatching to floating widgets, modals, or Drawer rows. `ResolvedScope::allows_action` (`src/attach/scope.rs:64`) returns `false` for all pane-scoped clients.
4. **Scoped pixel layers disabled:** `src/attach/conn.rs:590` enables `gui_pixels` only when `resolved.is_none()` (full workspace); scoped views currently render cells only (no RGBA surfaces/canvas scenes yet).
5. **Process-global single-window assumptions in native runners:**
   - `src/ui/gui_macos/quit_hooks.rs:10` uses a process-global `static CLOSE_REQUESTED: AtomicBool` and installs a single `NSApp` delegate.
   - `src/ui/gui_window.rs` uses thread-local `EVENT_QUEUE` and `CELL_GEOM` for one Win32 `HWND`.
6. **Connection & pixel-variant caps (`src/attach/limits.rs`):**
   - `MAX_ATTACH_CLIENTS = 16` (line 160) is shared across full *and* scoped clients.
   - `MAX_GUI_PX_VARIANTS = 4` (line 137) bounds distinct per-client cell sizes composed with pixel scenes per tick.
7. **`ARCH-R04` module size ceilings:** `src/wm/mod.rs` (1178 lines), `src/colon_command/execute_wm.rs` (1190 lines), `src/input/mod.rs` (1002 lines), and `src/wm/window_manage.rs` (980 lines) are near/at the 1200-line backstop. New logic **must** live in dedicated submodules (`src/wm/detach/`, `src/colon_command/execute_detach.rs`) with minimal one-line hooks in existing files.

---

## 3. Architecture Options & Recommendation

| Criterion | Option A: In-Process Multi-Window | Option B: Child Thin-GUI Processes over `#347` Scoped Attach | Option C: Hybrid (Option B primary + `WindowHostBackend` seam) |
|---|---|---|---|
| **Blast radius on this repo** | **High:** no `winit` exists; requires rewriting X11, AppKit, and Win32 loops, `quit_hooks.rs`, `gui_window.rs` thread-locals, and `app.rs` single-viewport logic. | **Low:** reuses `#347` `AttachHub::join_scoped`, `compose_scoped`, `thin_x11.rs`, and `thin_cocoa.rs` directly. | **Low:** ships Option B on Unix; keeps backend trait clean for later Windows transport or optional in-process multi-HWND. |
| **Linux (X11 / Wayland)** | Single X11 `Display` polling multiple `Window`s; still XWayland-only (no native Wayland). | One X11 connection per child window (XWayland compatible); clean per-monitor `Xft.dpi` and independent font zoom. | Same as B on Linux; zero X11 multi-window lock/reentrancy complexity. |
| **macOS (Spaces / `Cmd+Q` / Dock)** | One Dock icon & native `NSApp` window menu; must refactor `CLOSE_REQUESTED` & `thin_live` delegate per window. | Native Spaces/Mission Control; default `Regular` policy gives extra Dock icons unless spawned with `Accessory` activation policy (Decision 3 chose `Accessory`). | Same as B with `Accessory` policy + IPC focus routing through primary window. |
| **Windows (Win32)** | Multiple `HWND`s on one message pump works naturally (easiest for Win32 alone). | Blocked on Windows named-pipe attach transport (`THIN_GUI_SUPPORTED` is Unix-only today). | Option B on Unix now; Windows implements named-pipe thin transport in M4 (or temporary single-process multi-HWND adapter behind same trait). |
| **Crash isolation** | **Poor:** one bad font/X11/AppKit/GPU call kills every window and in-process UI. | **Strong:** child GUI crash only closes that OS window; host reconciles it back to `Contained` with all PTYs alive. | Same as B on Unix. |
| **Memory & GPU cost** | **Lowest:** shared glyph/font atlas and single RGBA decode cache (~0 extra base RSS per window). | **Moderate:** ~15–35 MB RSS + duplicated font atlas per popped-out OS window; cell diffs over local Unix socket are <1 ms. | Same as B; capped by `MAX_DETACHED_WINDOWS`. |
| **Remote attach parity** | **None:** in-process windows cannot mirror to remote clients. | **Built-in:** exact same `--session` / `--window` / `--pane` / `--panel` wire protocol works locally and over SSH. | Same as B. |
| **Drag-out across windows** | Easy (shared process coordinates). | Needs host coordinate handoff + cursor grab release on edge exit (M4). | Same as B (M4). |
| **TUI degradation** | Requires separate codepath. | Identical `Action::WindowHost` lowers to `FloatLayer` / overlay in pure TUI. | Identical. |

### Recommendation: **Option C (Option B as primary architecture on Unix, behind a thin `WindowHostBackend` trait)**
Because Bilterm owns raw X11, AppKit, and Win32 runners (no `winit`) and *already* ships `#347` Scoped Attach plus `thin_x11.rs` and `thin_cocoa.rs`, spawning scoped **`bilterm --thin-gui`** child processes against the local host socket delivers crash isolation, independent DPI/zoom, remote-attach parity, and minimal blast radius in far fewer lines than rewriting three native event loops. Putting process spawning behind a narrow `WindowHostBackend` trait keeps M0–M3 testable with a headless fake backend and keeps M4 Windows parity (named-pipe thin transport, preferred over a divergent in-process Win32 multi-HWND loop) clean.

> **In-process GUI host (Decision 1):** The in-process GUI (the default GUI launch) starts the attach listener on demand at the first tear-off, on the same `host-<name>.attach.sock` path with the same `0600` mode and peer-uid check that `--headless --attach` uses. Children connect to it with `--socket`. If the listener cannot start (socket path in use, unsupported platform), the target falls back to the intra-window `FloatLayer` with a status notice. A thin GUI or TUI already talks to a host that has a listener, so no extra step is needed there.

---

## 4. State Model & Gather Mechanics

### 4.1 Encapsulated State (`src/wm/detach/mod.rs`, private on `WindowManager` per `ARCH-R02`)

```rust
pub type DetachedWindowId = u64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelKind {
    Drawer,
    AgentsList,
    AgentsTraffic,
    AgentsHud,
    DirectorConsole,
    QuickTerminal,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DetachTarget {
    Session { name: String },
    Window { session: String, pane: PaneId },
    Panel { panel: PanelKind },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClosePolicy {
    #[default]
    Gather, // Re-dock into primary window on OS close button
    Hide,   // Keep detached/parked until re-opened or gathered
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DetachedState {
    Spawning { ticket_id: String, started_at_ms: u64 },
    Live { client_id: u64, child_pid: Option<u32> },
    Reattaching { client_id: u64 },
    Closing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetachedWindowRecord {
    pub id: DetachedWindowId,
    pub target: DetachTarget,
    pub state: DetachedState,
    pub saved_slot: Option<LeafSlot>,       // For DetachTarget::Window
    pub saved_float_rect: Option<Rect>,     // For intra-window float restore
    pub os_bounds: Option<(i32, i32, u32, u32)>, // (x, y, w, h) px for reopen/restore
    pub close_policy: ClosePolicy,
    pub owner_epoch: u64,                   // Guards stale child reports
}

#[derive(Clone, Debug, Default)]
pub struct DetachedWindowRegistry {
    pub next_id: DetachedWindowId,
    pub windows: BTreeMap<DetachedWindowId, DetachedWindowRecord>,
    /// Per-pane PTY resize authority when a pane is detached into its own OS window.
    pub pane_display_owner: BTreeMap<(String, PaneId), DetachedWindowId>,
}
```

"Detached" is a per-target fact recorded in `windows`; there is no workspace-wide mode (Decision 4). A torn-out pane reuses the tray's slot machinery (`src/wm/tray/slot.rs`: `LeafSlot`, `slot_of`, `restore_leaf`) rather than a second copy of it.

### 4.2 Lifecycle Transitions

```mermaid
flowchart LR
    C["Contained (primary window / parked)"] -->|"Detach"| S["Spawning (ticket issued)"]
    S -->|"Scoped Hello+Attach carrying the ticket"| L["Live (child OS window)"]
    S -->|"Spawn error / handshake timeout"| C
    L -->|"Gather / OS close (ClosePolicy::Gather)"| R["Reattaching (Bye: Gathered)"]
    R -->|"Child acks / EOF"| C
    L -->|"Child crash / unexpected EOF"| C
    L -->|"HostShutdown / Bye"| X["Child exits cleanly"]
```

- **Crash reconciliation:** If a child dies unexpectedly (socket EOF without `Gather`), the registry drops the record, clears `pane_display_owner`, and returns the target to `Contained` (if it was a torn-out pane, restores its `LeafSlot`). Zero PTYs are touched.
- **Duplicate-detach idempotency:** Detaching a target that already has a `Live` OS window focuses that OS window instead of spawning a second duplicate window.
- **Single-pane tear-off & parent layout:** When pane `P` in session `S` is torn out:
  - Its `LeafSlot` is captured via `wm/tray/slot.rs::slot_of` (reusing `FloatLayer` semantics) and its live `CompositePane` **stays inside `S.panes`** (never moved or killed).
  - The primary/parent session collapses the split while `P` is detached (Decision 5) and tracks `(S, P) -> DetachedWindowId` in `pane_display_owner`.
  - If `P` was the sole pane in `S`, the parent displays a clean `[DETACHED -> os-win#N — Click or :gather win N]` placeholder without spawning a fake shell or closing `S`.
  - On `Gather`, `restore_leaf` puts `P` back at its remembered `LeafSlot`, restores focus/z-order, and clears `pane_display_owner`.

### 4.3 Gather Semantics
```rust
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "scope", rename_all = "snake_case")]
pub enum GatherScope {
    All,
    Panels,
    Session { name: String },
    Window { id: DetachedWindowId },
}
```
1. Host filters `DetachedWindowRegistry::windows` matching `scope`.
2. For each matching record in `Live`: marks `Reattaching` and sends `HostMsg::Bye { reason: ByeReason::Gathered }`. No new `HostMsg` variant is needed. An older child build sees an unknown reason, which `session_core::bye` already treats as "do not reconnect", so it exits too.
3. Host restores state immediately inside `WindowManager`:
   - `DetachTarget::Session { name }`: switches/focuses or highlights `<name>` in the primary window (keeping its `SplitTree`, `ZStack`, and `FloatLayer` intact).
   - `DetachTarget::Window { session, pane }`: calls `restore_leaf` into `<session>`'s `SplitTree` (or re-adds to `FloatLayer` if it was previously floated), clears `pane_display_owner`.
   - `DetachTarget::Panel { panel }`: re-opens/docks the panel inside the primary window (`drawer.open = true`, `agents_list.active = true`, `agents_window.active = true`, `modal = Modal::DirectorConsole`, or `quick_show()`).
4. **Reconnection prevention:** Children are spawned with `--detached-child`. In that mode the thin GUI exits `0` on `Bye { Gathered }`, on `Bye { HostShutdown }` and on socket EOF, and **never** enters the reconnect loop that an ordinary thin client runs on `HostShutdown` (Section 2.3, gap 2b).
5. **Live restart:** until `session_transfer` carries the registry, `daemon restart --live` runs `Gather { scope: All }` before staging the transfer, so no child is left pointing at a host that no longer knows it.

### 4.4 Window Close vs Quit vs `confirm_quit`
- **Closing a secondary detached OS window (`WM_DELETE_WINDOW` / `windowShouldClose:` / `WM_CLOSE`):**
  - Sends a detached-close intent to the host (not `Action::Quit`!).
  - Under `ClosePolicy::Gather` (default), host runs `Gather { scope: Window { id } }`. It **never** closes PTYs and **never** triggers `QuitConfirm`.
  - Under `ClosePolicy::Hide`, child closes while the target remains parked/detached-hidden until focused or gathered.
- **Closing the primary OS window while detached windows exist:**
  - `confirm_quit` (`src/wm/quit_confirm.rs`) continues to gate user gestures (`set_user_gesture(true)`).
  - `:quit` / `Cmd+Q` / primary close button in thin mode detaches only (leaves host + PTYs running) and sends `Bye { reason: ClientQuit }` to child windows unless `:quit --end` is explicitly confirmed, which terminates host + all child windows + PTYs.
- **Gather/RPC teardown:** Never gated by `confirm_quit` (follows `src/wm/quit_confirm.rs` rule that only user gestures trigger the modal).

---

## 5. Security & Isolation (`SEC-R01..04`)

1. **Least-privilege scoped attach:** Every detached child connects with an explicit `AttachScope`:
   - `AttachScope::Session(name)`
   - `AttachScope::Panes { session: Some(name), panes: vec![pane] }`
   - `AttachScope::Panel(PanelKind)` (new; allowlists only that panel's ops, never arbitrary shell input or unrelated sessions)
   - Scope cannot be escalated after handshake.
2. **No secrets on CLI argv (`SEC-R04`):** Spawned child argv carries **only** `--thin-gui`, `--detached-child`, `--socket <path>`, a selector flag (`--session`/`--window`/`--pane`/`--panel`), and `--ticket-file <path>`. The ticket is **correlation, not authentication**: the attach socket is already `0600` and peer-uid checked (`check_peer_uid`), so any same-user process can attach anyway. The ticket only binds a connecting child to its `DetachedWindowId` and `DetachTarget` so the host can move the record from `Spawning` to `Live`. It is still a random 128-bit nonce with a short TTL (about 10 s), written atomically at `0600` inside `ensure_private_dir`, deleted on first use or expiry, and never logged.
3. **Name validation (`SEC-R01`):** Every session name, panel id, ticket filename, and socket path component passes `validate_safe_name` (rejecting `..`, `/`, `\`, NUL).
4. **Role & permission enforcement:** `Role::Ro` detached windows cannot write to PTYs, execute `Act`, or invoke `Gather`. `confirm_quit` cannot be bypassed by closing a secondary OS window.
5. **Orphaned child prevention:**
   - `--detached-child` makes the child exit on attach socket EOF or `Bye { HostShutdown }` within one `poll` cycle, instead of reconnecting or hanging as a zombie window.
   - Linux child launch sets `PR_SET_PDEATHSIG(SIGTERM)` **only** when spawned from a long-lived reaper thread (or relies strictly on socket EOF + `Drop` guard on host `Child` handles, avoiding premature thread-exit signals).
   - Host never reads a stale PID file and blindly calls `kill(pid)`: cleanup uses the owned `std::process::Child` handle first, then `HostMsg::Bye` over the live attach socket.
6. **No `SizeOwner` fighting & PTY resize ownership:**
   - Detached OS windows **always** join via `AttachHub::join_scoped` (never `AttachHub::join`). They never enter `SizeOwner` election and never shrink the primary OS window.
   - For a torn-out single pane `(session, pane)`, only the window recorded in `pane_display_owner` sends PTY resize dimensions for that pane; the host ignores conflicting resizes from the parent layout while detached.
7. **Resource bounds (`src/attach/limits.rs`):**
   - Separate `MAX_DETACHED_WINDOWS: usize = 16` from remote attach slots (or raise total `MAX_ATTACH_CLIENTS` to `32` with `16` reserved for detached local OS windows) so tearing out windows cannot lock out remote SSH operators.
   - Cap `MAX_PANEL_COMPOSE_FPS` / unchanged-frame dedup (`ScopedShown` in `src/api/host_compose.rs:64`) so idle detached windows consume zero CPU.

---

## 6. `ARCH-R01` `Action` Vocabulary & `UNI-R01` Surface Parity

### 6.1 Proposed `Action` Extension
Add a single umbrella variant to `crate::action::Action` (matching `SessionListOp`, `Director`, `Tray`, `GroupView`):

```rust
// src/action.rs
WindowHost(crate::wm::detach::WindowHostOp),
```

```rust
// src/wm/detach/op.rs
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum WindowHostOp {
    DetachSession { session: Option<String> },
    DetachWindow { session: Option<String>, pane: Option<PaneId> },
    DetachPanel { panel: PanelKind },
    Gather { scope: GatherScope },
    ListDetached,
    FocusDetached { id: DetachedWindowId },
    SetClosePolicy { id: DetachedWindowId, policy: ClosePolicy },
}
```
All variants execute through `WindowManager::apply(&mut self, action: Action) -> ActionResult` and are asserted by `src/action.rs::tests::every_action_is_reachable_from_keymap_colon_or_rpc`.

### 6.2 `UNI-R01` Surface Parity Matrix
| Capability | Mouse (GUI / TUI) | Keys (Window Mode, GUI + TUI parity) | `:colon` Command | Palette & `<F1>` Help | RPC / HTTP / MCP / `bilterm ctl` |
|---|---|---|---|---|---|
| Detach active/named session | Drawer session row right-click `Pop out to OS window` | `S` *(check collision: `s` is Stacked; `S` is free)* | `:session popout [name]` | `Session: Pop Out to OS Window` | `window.detach` (`kind: "session"`) |
| Detach single pane/window | Titlebar `[↗]` pop-out button; drag past OS edge *(GUI only)* | `e` *(eject — free; avoids `g`/`P`/`A`/`W`/`O`/`_`/`+`/`T`/`G` reserved in `milestones-index.md`)* | `:detach-window [wN:session \| pane]` | `Window: Detach to OS Window` | `window.detach` (`kind: "window"`) |
| Pop out auxiliary panel | Panel header `[↗]` button (Drawer, Agents, Director, Quick Term) | Via panel-local pop-out key or `:panel popout` | `:panel popout <drawer\|agents\|traffic\|hud\|director\|quick>` | `Panel: Pop Out <Name>` | `panel.popout` |
| Gather all back | Primary top-bar `[Gather]` chip; Drawer header `[Gather]`; Agent Manager `[Gather]` | `E` *(free)* | `:gather [all]` | `Gather: Pull All OS Windows Back` | `window.gather` (`scope: "all"`) |
| Gather panels / session / one window | Secondary window OS close button (`ClosePolicy::Gather`); Drawer row `[Pull Back]` | `E` (all); close button (single) | `:gather panels \| session <name> \| win <id>` | `Gather: Panels / Session / Window` | `window.gather` (`scope: ...`) |
| List / focus detached windows | Detached indicator badges in Session List (`#348`) & Drawer | Via `:window os-list` / Session List | `:window os-list`, `:window os-focus <id>` | `Window: List Detached OS Windows` | `window.detached.list`, `window.detached.focus` |

### 6.3 Key Collision Audit (`src/input/window_mode_tables.rs` + `docs/plans/milestones-index.md`)
- **Taken in `WINDOW_MODE_BINDINGS` (`Focus`):** `Esc`, `Enter`, `q`, `r`, `m`, `f`, `h/j/k/l`, arrows, `1-9`, `Tab`, `n`, `BackTab`, `p`, `z`, `s`, `t`, `b`, `Space`, `-`, `"`, `|`, `%`, `x`, `d`, `D`, `c`, `[`, `a`, `_`, `+`, `T`, `G`, `/`, `:`, `W`, `O`, `<`, `>`, `J`, `K`, `?`.
- **Reserved in `milestones-index.md`:** `g` (quick terminal cd picker), `P` (pin region), `A` (pin above), `F H V Y U B N D` (quick terminal sizes while quick terminal focused).
- **Chosen keys (Decision 6, all free in `WINDOW_MODE_BINDINGS`):** `e` (eject/detach pane), `E` (gather all), `S` (pop out session; `S` is bound only in the leader table, not in Window mode). `M` is not used because there is no mode to toggle.

### 6.4 Explicit `uniformity_exceptions`
1. **Drag-out tear-off past OS window edge:** GUI-only; pure terminal emulators do not expose cross-window pointer coordinates outside the TTY grid. Keyboard (`e`), titlebar click, Drawer menu, `:detach-window`, and RPC remain available in TUI.
2. **Native OS window creation in pure TUI:** Falls back gracefully to intra-window `FloatLayer` / overlay (Section 1).

---

## 7. Phased Milestone Plan (M0..M4)

All new workspace logic lives in new submodules to respect `ARCH-R04` ceilings (`src/wm/mod.rs` 1178, `src/colon_command/execute_wm.rs` 1190, `src/input/mod.rs` 1002, `src/wm/window_manage.rs` 980).

Build order (Decision 7): sessions first (M1), then single panes (M2), then panels with the Drawer only (M3).

### M0 — Prep, Contracts & Headless State Model
- **Done in `#351`:** the thin GUI takes `--socket`, `--session`, `--window`, `--pane` and `--ro` (`parse_launch`), with an X11 end-to-end test of a session-scoped window on an explicit socket.
- **Remaining files:** new `src/wm/detach/{mod.rs,op.rs,backend.rs,ticket.rs}`, new `src/colon_command/execute_detach.rs`, 1-line hooks in `src/action.rs`, `src/wm/mod.rs`, `src/colon_command/execute_wm.rs`, `src/input/window_mode_tables.rs`, `src/api/rpc_dispatch.rs`; `--ticket-file` and `--detached-child` in `src/thin/gui/mod.rs`; `MAX_DETACHED_WINDOWS` + `ByeReason::Gathered` in `src/attach/{limits.rs,msg.rs}`.
- **Deliverable:** `DetachedWindowRegistry`, `WindowHostOp`, `WindowHostBackend` trait + fake headless backend, ticket `0600` issue/consume/expire, TUI fallback to `FloatLayer`, parity tests. No `:ui mode`.
- **Verification:** `scripts/verify.sh --quick` + `action.rs` reachability test + fake-backend unit tests (no display required; Linux/macOS/Windows compile check).

### M1 — On-Demand Listener + Session OS Window Detach & Gather (Unix)
- **Files:** `src/wm/detach/listener.rs` (start `attach::host::start_attach` inside the in-process GUI on the first tear-off; no-op when a listener already runs), `src/wm/detach/spawn.rs` (real Unix `bilterm --thin-gui --detached-child` launcher with `--socket`, `--session`, `--ticket-file`; macOS `Accessory` activation policy for the child), `src/thin/gui/session.rs` + `src/thin/session_core.rs` (`--detached-child`: exit on `Gathered`, `HostShutdown` and EOF, never reconnect), `src/ui/gui_font/linux_x11/thin_x11.rs` & `src/ui/gui_macos/thin_cocoa.rs` (secondary-window close sends gather intent), `src/api/host_compose.rs` & `src/attach/conn.rs` (ticket correlation, close-to-gather signal), the `restart --live` gather-first hook.
- **Deliverable:** `:session popout <name>`, `S` in Window mode, `:gather session <name>`, `:gather all`, `E`, Drawer session-row menu entry, orphan EOF cleanup, zero PTY loss, from both the in-process GUI and a thin host.
- **Verification:** new `tests/multi_os_window.rs` (real host + headless/Xvfb thin-GUI child or protocol peer; asserts live PID unchanged across popout -> input -> resize -> gather -> crash-reconcile). Manual macOS Cocoa check.

### M2 — Single Pane/Window Tear-Off, `pane_display_owner` & Titlebar `[↗]`
- **Files:** `src/wm/detach/window_tearoff.rs` (`LeafSlot` capture/restore + sole-pane placeholder), `src/wm/pane_input.rs` / `src/api/host_compose.rs` (scoped `ClientEvent::Mouse` inside detached window + `pane_display_owner` resize rule), `src/attach/scope.rs` (narrow safe allowlist for torn-out single pane: scroll/copy/search/resize), `src/ui/chrome_gui.rs` / titlebar renderer (clickable `[↗]` button), `src/wm/drawer/menu.rs` (`PopOutWindow` entry).
- **Deliverable:** `:detach-window`, `e` chord, titlebar `[↗]`, independent pane resize without parent tug-of-war, intact `FloatLayer` inside parent session, exact `LeafSlot` restore on Gather.
- **Verification:** `tests/multi_os_window.rs` pane tear-off + resize-owner + gather-slot assertions + `insta` snapshot of parent placeholder card.

### M3 — Drawer Pop-Out & Gather Controls
- **Scope:** the Drawer only. Each other `PanelKind` follows as its own later step, because every panel needs its own key/mouse dispatch and its own `KeyboardOwner` handling (`src/wm/keyboard_focus.rs`) once it lives in another OS window.
- **Files:** `src/attach/scope.rs` (`AttachScope::Panel(PanelKind)`, only `Drawer` accepted at first), `src/wm/host_compose_panel.rs` (Drawer composer), `src/api/host_compose.rs` (Drawer key/mouse dispatch into host `WindowManager`), Drawer header `[↗]` / `[Gather]` chips.
- **Deliverable:** `:panel popout drawer`, `:gather panels`, one-click `[Gather]` inside the Drawer, full interactive clicks/keys inside the popped-out Drawer.
- **Verification:** unit + integration tests for the Drawer scope (cross-panel/cross-session isolation + fail-closed action policy), Linux X11 + macOS GUI smoke.

### M4 — Drag-Out Tear-Off, Saved Bounds, Scoped Pixels & Windows Parity
- **Files:** `src/wm/window_drag.rs` + `thin_x11.rs` / `thin_cocoa.rs` (edge-exit hysteresis + ghost outline -> spawn detached window at cursor coords), `src/wm/detach/persist.rs` (optional saved `os_bounds` in session TOML via `secure_fs`), `src/attach/conn.rs` (enable `gui_pixels` for scoped clients with bounded `MAX_GUI_PX_VARIANTS`), Windows named-pipe attach transport + multi-window thin-GUI runner (`src/thin/gui/win32.rs` or named-pipe `Connector`), flipping `THIN_GUI_SUPPORTED` when ready.
- **Deliverable:** drag pane past OS window edge to tear off, remembered multi-monitor positions, crisp canvas/browser/3D pixel scenes in detached OS windows, Windows parity.
- **Verification:** `scripts/ci-local.sh`, X11 drag smoke, macOS multi-monitor Spaces test, Windows build + named-pipe attach tests.

---

## 8. Approved Decisions (owner, 2026-12-21)

These supersede the 2026-12-20 "all recommended" entries. Decisions 1, 2, 3 and 5 are unchanged in substance; Decision 1 adds the on-demand listener. Decision 4 changed from "policy-only `:ui mode multi`" to dropping the mode. Decision 6 dropped `M`.

1. **Primary architecture:** Option C, child `bilterm --thin-gui --detached-child` processes over `#347` scoped attach behind `WindowHostBackend`. The in-process GUI starts the attach listener on demand at the first tear-off.
2. **Detached window close (`X`) button:** `ClosePolicy::Gather` (re-dock into the primary window, PTYs stay alive; `:window close` / `:session end` remain the explicit destructive actions).
3. **macOS Dock / `Cmd+Q`:** `NSApplicationActivationPolicyAccessory` on detached children (one Dock icon owned by the primary window; `Cmd+Q` handles all).
4. **UI mode:** dropped. There is no `:ui mode`, no `UiWindowMode`, no top-bar mode badge and no `ui.mode` RPC. Each tear-off is an explicit command; `:gather all` returns to fully contained.
5. **Torn-out single pane in its parent session:** collapse the parent split, remembering the `LeafSlot` for exact restore; a sole pane shows a `[DETACHED]` placeholder.
6. **Keys and Windows timing:** Window-mode keys `e` (detach pane), `E` (gather all), `S` (pop out session). Native Windows multi-window waits for the M4 named-pipe thin transport; until then Windows uses the in-window float fallback.
7. **Build order:** sessions first (M1), then single panes (M2), then panels starting with the Drawer only (M3).
