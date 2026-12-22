---
status: IN_PROGRESS
next: merge feat/sos-phase2 (after fixing pre-existing clippy cast in tests/focus_dim.rs) or begin SOS Phase 3 (cross-host control).
depends: []
---

# Checkpoint — SOS Phase 2 complete on feat/sos-phase2 — 2026-12-21

**Status:** Phase 2 implementation complete; ready for PR / full local CI on another machine.  
**Branch:** `feat/sos-phase2` (tracking `origin/feat/sos-phase2`)  
**Previous checkpoint:** restore stack #291–#297, N2 #300, N1 #302 merged on `origin/main` @ `347cd56` (2026-12-12).

## 1. Goal & Context

Complete Swarm of Swarms (SOS) Phase 2 ("Persist and show") from `docs/plans/swarm-of-swarms.md` on `feat/sos-phase2`, then hand off cleanly via commit & push to resume in a new session on a different computer.

## 2. Done (With Evidence)

Prior commits on `feat/sos-phase2` (from `origin/main` @ `2409dc04`):
- `2677cfa5` — `[hosts] autoconnect` starts host links with the session host
- `47ea2d34` — OIA status-line `SOS n/m` segment (links up/total)
- `41af5f25` — drawer rows for linked machines and their panes; `host` field on `workspace.status`
- `423fb432` — merged `origin/main` into `feat/sos-phase2`
- `0fffb749` — F9 inspector `HOST LINKS` section; plan status

Completed this session:
- **RPC metadata:** Added `session` and `sessions` (`live_session_names()`) to `workspace.status` in `src/api/rpc.rs`, and `host` to `agents.list` in `src/api/rpc_agents.rs`.
- **Remote sessions level in drawer (`HostLink -> RemoteSession -> RemotePane`):**
  - `src/hosts/mod.rs`: added `RemoteSession`, `MAX_DRAWER_SESSIONS = 16`, `remote_sessions()` (tolerates missing fields and junk JSON; keeps active session when capping).
  - `src/wm/drawer.rs`: added `DrawerRowKind::RemoteSession { host, name }` and `formatted_line()` arms for `RemoteSession` and `RemotePane`.
  - `src/wm/drawer/host_rows.rs`: emits `HostLink -> RemoteSession -> RemotePane`, falling back to flat `HostLink -> RemotePane` for older remotes that omit session metadata.
  - Updated `src/wm/drawer/navigator.rs`, `src/wm/drawer/ops.rs`, `src/wm/drawer/preview.rs`, and `src/ui/drawer.rs`.
- **`[R:host]` badge on link-backed drawer panes:** Added `[R:<host>]` on `RemotePane` rows (`transport_badges`, `formatted_line`, classic two-line rows, navigator ribbon).
- **Real binary `rpc-proxy` e2e test:** Added `tests/rpc_proxy_e2e.rs` mirroring `tests/attach_proxy_e2e.rs` (`rpc_proxy_relays_workspace_status_and_leaves_host_running`, `rpc_proxy_no_start_without_a_host_is_exit_io_and_silent_on_stdout`, `rpc_proxy_bad_host_name_is_a_usage_error`).
- **Plan updated:** `docs/plans/swarm-of-swarms.md` Phase 2 status updated to complete.

Verification run (2026-12-21):
- `cargo test -q --lib hosts::` → **19 passed; 0 failed**
- `cargo test -q --lib host_rows::` → **2 passed; 0 failed**
- `cargo test -q --test v030_features` → **4 passed; 0 failed**
- `cargo test -q --test rpc_proxy_e2e` (with unix socket access outside sandbox) → **3 passed; 0 failed** (1.90s)

## 3. Failed / Blocked / Open Findings (With Root Cause)

1. **Pre-existing `clippy` failure in `tests/focus_dim.rs`** (not touched by this branch's Phase 2 edits):
   - `tests/focus_dim.rs:70:19`: `error: casting to the same type is unnecessary (usize -> usize)`
   - `tests/focus_dim.rs:119:15`: `error: casting to the same type is unnecessary (usize -> usize)`
   - Fix before merging: remove those redundant `as usize` casts (in a separate commit or on the PR if appropriate).
2. **Full `scripts/verify.sh` was NOT completed green in this sandboxed environment:**
   - The `unit` stage failed 5 socket/loopback tests due to sandbox restrictions (`wm::director::federation::tests::{forward_peer_rpc_performs_auth_login_handshake_when_token_configured, poll_peer_queue_rejects_unsafe_remote_tool_id, polls_mock_unix_socket_and_reports_unreachable_without_panicking}` and `wm::dispatch::notify::tests::{loopback_webhook_reassembles_fragmented_status_line, loopback_webhook_receives_completion_post}`), and hung >60s in `wm::dispatch::notify::tests::cancel_finalizes_status_file_and_emits_dispatch_completed_event`.
   - Re-run `scripts/verify.sh` / `scripts/ci-local.sh` on an unrestricted host before merging to `main`.
3. **Phase 2 `[R:host]` scope note:**
   - Attach-through (hosting a remote pane inside a local `CompositePane`) is SOS Phase 5. In Phase 2, link-backed panes exist as `DrawerRowKind::RemotePane` rows (now showing `[R:<host>]`). `OriginKind::RemoteDaemon` already exists in `src/wm/pane_origin.rs` for future local link-backed panes.
4. **`tests/rpc_proxy_e2e.rs` diagnostics note:**
   - On `n == 0` when reading the JSON-RPC reply line, the assertion could also dump `child.stderr` to speed up debugging if the daemon fails to start.
   - Like `tests/attach_proxy_e2e.rs`, `Sandbox::tagged_pids()` reads `/proc` (Linux); on macOS it gracefully no-ops and cleanup relies on `daemon stop main --force`.

## 4. Bugs / Gotchas (Do Not Reintroduce)

- **Backward compatibility for `remote_sessions()`:** Older remote bilterms omit `session`/`sessions` from `workspace.status`. Keep the flat `HostLink -> RemotePane` fallback in `src/wm/drawer/host_rows.rs` when `remote_sessions()` is empty.
- **Untrusted remote text:** All remote host names, session names, pane titles, labels, and ssh stderr strings MUST pass through `crate::vt::sanitize_display(..., cap)`.
- **Security boundary:** `rpc-proxy` and `HostLinks` must never bypass `validate_safe_name` / peer UID checks or expose listeners beyond SSH.
- **Tests needing Unix sockets:** `tests/rpc_proxy_e2e.rs` binds/connects to a real Unix domain socket; run outside restrictive network/socket sandboxes.

## 5. State That May Have Changed

- Working branch: `feat/sos-phase2` pushed to `origin/feat/sos-phase2`.
- All changes are uncommitted-free after this checkpoint commit (verify with `git status`).
- `scripts/verify.sh` artifacts in `target/verify/` are local and ignored by git.

## 6. Explicit Authorizations & Scope

- User asked to update `CHECKPOINT`, commit, and push `feat/sos-phase2` to resume on another computer.
- Do not push to `main` or merge automatically; run local CI gate (`scripts/ci-local.sh`) before merging.

## 7. Next Steps (Exact Commands In Order)

On the new computer:
```bash
git fetch origin
git checkout feat/sos-phase2
git pull --ff-only
```
1. Fix the pre-existing clippy errors in `tests/focus_dim.rs:70` and `tests/focus_dim.rs:119`.
2. Run the full local verification gate:
   ```bash
   scripts/ci-local.sh --quick   # or full scripts/ci-local.sh before merge
   ```
3. (Optional) In `tests/rpc_proxy_e2e.rs`, print captured `stderr` when `read_line` returns `0` bytes.
4. Open/update PR for `feat/sos-phase2` → `main` and merge once green.
5. Begin **SOS Phase 3 — Cross-host control** (`--on NAME|@tag`, async `hosts.call` tickets + `hosts.result` polling, tag fan-out, `host:w1:p2` selectors; see `docs/plans/swarm-of-swarms.md`).
