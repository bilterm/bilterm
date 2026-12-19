# Scoped Remote Attach (`--session` / `--window` / `--pane`) Design Specification

**Date:** 2026-12-19  
**Status:** Draft for review  
**Spec:** 5 of 5 (`Director & Haystack Suite`)  
**Scope:** Allow remote `bilterm attach`, `bilterm thin`, and `bilterm remote` connections to scope strictly to a single session or a single window/pane set for ad-hoc, spot, and focused work across 30–80 sessions.

---

## 1. Purpose & Boundaries

When a Bilterm host or daemon runs 30–80 simultaneous sessions, attaching remotely today pulls in the entire active workspace (`HostView::frames` / `WorkspaceWidget`) and ties viewport sizing/switching to the host's single active session. Operators dropping in from a remote terminal (or jumping from Spec 1's Unblock Console / Spec 2's Haystack Search) need to connect **scoped strictly to one session or one window/pane set** without disturbing the rest of the workspace.

### Ownership Boundary
- **Spec 5 owns:**
  1. CLI flags `--session <name>`, `--window <coord>`, `--pane <id[,id2]>` on `bilterm attach` (`src/attach/client/mod.rs`), `bilterm thin` (`src/thin/transport.rs`), and `bilterm remote` helpers.
  2. Wire protocol scope extension in `src/attach/msg.rs` (`AttachScope` carried on `ClientMsg::Attach` / `ClientInfo`, backward-compatible with `pane_filter: Option<Vec<PaneId>>`).
  3. Host-side scoped view rendering & input isolation in `src/wm/host_view.rs`, `src/api/host_tick.rs`, `src/api/host_compose.rs`, `src/wm/host_compose.rs`, and `src/attach/conn.rs` — serving active *or parked* `background_sessions` without mutating the host's active UI session.

---

## 2. Protocol & Scope Model

### 2.1 `AttachScope`
```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttachScope {
    Full,
    Session(String),
    Panes { session: Option<String>, panes: Vec<PaneId> },
}
```
- **Wire Backward Compatibility (`src/attach/msg.rs`):**
  - `ClientMsg::Attach` already has `session: String` and `pane_filter: Option<Vec<PaneId>>` (`ATTACH_PROTO_V1 = 1`, `ATTACH_PROTO_VERSION = 2`).
  - v1 clients populate `session` (default `host_name` for full, or explicit target session name) and `pane_filter: Some(panes)` when `--pane`/`--window` is passed.
  - v2 thin clients encode `scope` in `ClientMsg::Attach` (`session` + `pane_filter`, using a distinct `"@scope:<session>"` or explicit `AttachScope` field so `"@screen"` remains full-workspace default).
- **Resolution at Handshake (`src/attach/conn.rs`):**
  - Resolves target session (active `wm.config.history_session` or parked `window_manage.background_sessions`), resolving `--window <coord>` (canonical `wN:session` or window index) to that window's `Vec<PaneId>` and `--pane <id[,id2]>` to explicit `PaneId`s inside that session.
  - Unknown session name or empty/nonexistent `pane_filter` fails the attach handshake immediately with an explicit error (`ClientMsg` / `HostMsg::Error`) rather than silently falling back to the full workspace!

---

## 3. Host-Side Scoped Rendering & Input Isolation

### 3.1 Serving Active or Parked Sessions Without Switching Host Focus
- **v1 (`HostView::frames_scoped` in `src/wm/host_view.rs` & `attach_publish` in `src/api/rpc_attach.rs`):**
  - When `scope == AttachScope::Full`, behavior is unchanged (`wm.panes`).
  - When `scope` targets session `S` (active or parked in `background_sessions`) and optional `pane_filter`:
    - Reads pane VT buffers/titles/coords from `wm.panes` (if `S` is active) or `window_manage.background_sessions[S].panes` (if parked).
    - Builds a scoped `WireLayout::filtered` (`src/attach/layout.rs`) and emits `Snapshot`/`Delta` frames **only for panes in `AttachScope`**.
- **v2 Thin (`compose_publish_inner` in `src/api/host_compose.rs` & `src/wm/host_compose.rs`):**
  - Composes a dedicated `WorkspaceWidget` / `GuiLayer` render for `(S, pane_filter)` using the scoped client's dimensions without calling `switch_or_create_session` on the host desktop.
  - Keeps `SizeOwner` independent for scoped clients so a spot-check client doesn't shrink the host's main 80-session layout if another full viewer owns size.

### 3.2 Input, Resize & Action Isolation (`src/attach/conn.rs`, `src/api/host_tick.rs`)
- Every `HostRequest::PaneInput { pane, .. }`, `HostRequest::Act`, or `ComposeRequest::Event` from a scoped `ClientSession` is **validated against `client.scope`** before dispatch:
  - `PaneInput` targeting a pane outside `pane_filter` (or outside `session`) is rejected (`ignored` + audit log).
  - Input targeting a **parked** pane in `background_sessions[S]` routes directly to `background_sessions.get_mut(&S).panes.get_mut(&pane)` (honoring `read_only` and `!ECHO` capture guards cleanly).
  - `HostRequest::Act` from a `--pane`-scoped client blocks global destructive WM actions (e.g. quitting daemon, switching away from scope) while permitting pane-local scroll/copy/focus cycling within the scoped set.

---

## 4. Integration with Specs 1 & 2, Security & Testing

- **Spec 1 & Spec 2 Integration:** Selecting "Scoped Attach" on a federated daemon item in the Unblock Console (Spec 1) or Haystack Search (Spec 2) spawns `bilterm attach <daemon> --session <S> --pane <P>` (or `bilterm thin ...`).
- **Security (`SEC-R01..04`):** Session/window/pane scope cannot be escalated by client events after handshake; read-only `--ro` mode still blocks all input; session names validated via `validate_safe_name`.
- **Tests:**
  1. `attach` handshake rejects unknown `--session` / invalid `--pane` cleanly (no fallback to full workspace).
  2. v1 `bilterm attach --session parked-s --pane 2` renders only pane 2 of `parked-s`, routes input to `parked-s` pane 2, rejects input to pane 1 or another session, and leaves host's active session unchanged.
  3. v2 `bilterm thin --session parked-s` renders scoped `Compose` surface independently of host active session.
- **Parallel Subagent Execution Seams:** (1) `AttachScope` + `msg.rs` + CLI flags (`attach/client`, `thin/transport`), (2) `HostView::frames_scoped` + parked input routing (`host_view.rs`, `host_tick.rs`, `conn.rs`), (3) v2 `compose_scoped` (`host_compose.rs`), (4) `tests/scoped_attach.rs`.
