---
status: IN_PROGRESS
next: Mac check #329 + real-terminal check #330; decide the bundle budget; merge #345 then #346 (not yet authorized); host theme/kind fields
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
  - `scripts/ci-local.sh` on the remote Linux host at `6154477`: CI-LOCAL PASS (build, windows type-check, verify 281/281, goldens 11, cargo-deny, N-1 hand-over). Commented on #346.
  - `scripts/ci-local.sh` on the remote Linux host at `972c9e1` (includes title labels `ca10a88`): CI-LOCAL PASS (build 12s, windows 4s, verify 281/281, goldens 11, cargo-deny, N-1 hand-over 6s). Commented on #346.

## 3. Failed / Blocked

- Nothing failing. Chromium may change the SwiftShader flag; the live test is the tripwire.

## 4. Not Done

- S6 done (Kitty PASS; half-block simulated FAIL, documented degraded). Window title label for the CURRENT window is now drawn in 3D (`ca10a88`); other windows are intentionally unlabelled (cards ~2.1 units wide, labels would overlap), the tree lists all. Host still does not send theme or window kind/minimized/remote fields.
- Mac check #329 and real-terminal check #330.
- `scripts/ci-local.sh` on #345 alone (the #346 run includes its commits, so likely covered).

## 5. State That May Have Changed

- `CARGO_TARGET_DIR=/datanapps/cargo-target/bilterm-3x4` (never `/tmp`).
- This file lives on `feat/3x4-live` (replaced the stale 2026-12-12 restore checkpoint). Update it there and push with the branch.

## 6. Authorizations & Scope

- User authorized: push + PR #345 (3X3), commit/push/PR #346 (3X4). Merging was not authorized.

## 7. Next Steps

1. Do Mac check #329 and real-terminal check #330 (manual gates before merge, besides the re-run in step 4).
2. Decide the 600 KB bundle budget (keep three.js vs canvas 2D).
3. Merge #345, retarget #346 to `main`, merge.
4. Add host theme/kind fields (verify and ci-local already pass on the title-label commit).
