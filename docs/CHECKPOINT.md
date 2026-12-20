---
status: IN_PROGRESS
next: merge #345 then #346; then S6 legibility check and host theme/kind fields
depends: [PR #345, PR #346]
---

# Checkpoint — 3D explorer 3X3 + 3X4 PRs open — 2026-12-19

**Status:** IN_PROGRESS (both PRs open, unmerged)
**Worktrees:** `/datanapps/worktrees/bilterm-3x3` (`feat/3x3-viewer`), `/datanapps/worktrees/bilterm-3x4` (`feat/3x4-live`, stacked on 3X3).

## 1. Goal & Context

Milestone 3D explorer (`docs/plans/milestone-3d-explorer.md`): 3X3 viewer (accessible tree + three.js map), 3X4 software WebGL for the explorer window and a live test.

## 2. Done (With Evidence)

- **3X3:** PR #345 https://github.com/bilterm/bilterm/pull/345, commit `cfa9963`, base `main`. Checks run: explorer-bundle, clippy, unit, `t:explorer_http` (all pass). Full verify NOT run. Bundle 572 KB minified / 120 KB brotli; PR assumes the 600 KB S5 budget (still the owner's call; canvas-2D rewrite was the alternative).
- **3X4:** PR #346 https://github.com/bilterm/bilterm/pull/346, base `feat/3x3-viewer`.
  - `chrome_args`/`launch` take `software_webgl`; `--enable-unsafe-swiftshader` only when `origin_lock::explorer_lock_for(url)` matches. Unit test `software_webgl_is_opt_in_and_keeps_the_url_last`.
  - `tests/explorer_live.rs` (opt-in, `BILTERM_BROWSER_CDP=1`): handshake, graph request, WebGL card drawn, click sends `explorer.focus`, focus moves to terminal. Passes locally in ~4 s.
  - Full verify on a remote Linux host at `b621ce7`: `scripts/verify.sh` PASS 281/281 (213s), run WITHOUT `BILTERM_BROWSER_CDP` (setting it globally breaks 6 `tui_media_gfx` unit tests that expect the mock browser backend; not a branch bug). `t_explorer_live` skipped in that run.
  - `t_explorer_live` with `BILTERM_BROWSER_CDP=1` passes locally (~4 s) and on the remote Linux host (1.73 s). Results commented on #346.
  - Not run: `scripts/ci-local.sh` (cargo-deny, goldens, N-1 hand-over).

## 3. Failed / Blocked

- Nothing failing. Chromium may change the SwiftShader flag; the live test is the tripwire.

## 4. Not Done

- S6 legibility check; host still doesn't send theme or window kind/minimized/remote fields.
- Mac check #329 and real-terminal check #330.
- `scripts/ci-local.sh` merge gate on both PRs.

## 5. State That May Have Changed

- `CARGO_TARGET_DIR=/datanapps/cargo-target/bilterm-3x4` (never `/tmp`).
- This file is edited in the 3x4 worktree and NOT committed. The tracked version was the stale 2026-12-12 restore checkpoint.

## 6. Authorizations & Scope

- User authorized: push + PR #345 (3X3), commit/push/PR #346 (3X4). Merging was not authorized.

## 7. Next Steps

1. Run `scripts/ci-local.sh` (merge gate) on a Linux host for `feat/3x4-live`; fix anything it finds.
2. Decide the 600 KB bundle budget (keep three.js vs canvas 2D).
3. Merge #345, retarget #346 to `main`, merge.
4. S6 legibility check inside a live bilterm pane; add host theme/kind fields.
