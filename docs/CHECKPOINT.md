---
status: COMPLETE
next: nothing pending for restore; New Chat after this checkpoint (or `/compact`). Fresh work needs a user-named task.
depends: []
---

# Checkpoint — restore stack + trial3 N1/N2 on main — 2026-12-12

**Status:** COMPLETE  
**Branch tip:** `origin/main` @ `347cd56` (merge of #302).  
**This worktree:** `/datanapps/worktrees/bilterm-restore-r7` still on `fix/restore-review` (merged); source of truth is `main`.

## 1. Goal & Context

Finish the restore review stack, land trial3 leftovers (N2 host-journal agent relaunch, N1 safe-mode status), merge to `main`, then compact/hand off.

## 2. Done (With Evidence)

- **Merged to `main` (bottom-up):** #291 → #297 (restore R1–R6 + review fixes), then #300 (N2), then #302 (N1).
  - Tip: `347cd56` Merge #302; N1 commit `a49150d`; N2 commit `03f60a4`; review tip before merges was `e896cdb` / `6b383fb`.
- **PR #297 body** updated for trial2 + trial3 before merge.
- **N2:** host journal synthesizes `running_command` from `SavedAgent` when attach/raw never set the prompt; recover relaunches agents. Worktree `/datanapps/worktrees/bilterm-restore-n2`, branch `fix/restore-host-journal-rc`. Verify quick PASS local + om1.
- **N1:** `:restore status` shows `safe mode: N unclean start(s)` + JSON `safe_mode` / `unclean_starts`. Worktree `/datanapps/worktrees/bilterm-restore-n1`, branch `fix/restore-safe-mode-status`. Verify `PASS 2/2` local + om1.
- **Trial reports:** `/datanapps/restore-trial/review/fix-report.md` has `DONE` / `DONE2` / `DONE_N2` / `DONE_N1`. Trial3: `trial3-claude.md`, `trial3-crash.md`.

## 3. Failed / Blocked (With Root Cause)

- **cvm N2 run:** first attempt died after workspace copy; retry killed after host fix landed (`CVM_EXIT=1`). Leave dirty `~/src/ai/projects/cvm` alone.
- No open restore findings from trial3.

## 4. Bugs Fixed This Session (Do Not Reintroduce)

- Host journal recover must queue agents when only `agent` (no typed `running_command`) is present — `SavedPaneState::effective_command`.
- Safe-mode park must be visible in `:restore status`; keep `safe_wave_unclean` while parked jobs remain (do not clear on a later non-safe `restore_begin` that leaves jobs).

## 5. State That May Have Changed

- `CARGO_TARGET_DIR`: r7 → `/datanapps/cargo-target/bilterm-r7`; n1/n2 under `/datanapps/cargo-target/bilterm-restore-n{1,2}`. Never `/tmp`.
- Worktrees still on disk: `bilterm-restore-r7`, `-n1`, `-n2`, plus older restore-r1…r6 / design.
- Stacked restore feature branches were merged; local branch delete for #291 failed earlier because worktrees still hold those refs — harmless.
- `#290` (`docs/restore-design`) was left open (not part of the merge request).

## 6. Explicit Authorizations & Scope

- User asked: update #297, fix N2 (worktrees/PRs/cvm), merge stack then #300, then fix N1, then merge #302, then checkpoint for compact.
- No further restore push/PR unless asked.
- No paid cvm run without named task + budget + network.

## 7. Next Steps (Exact Commands In Order)

1. Shrink this chat: Grok Build **`/compact`** or **New Chat** (checkpoint is this file).
2. Optional cleanup later: `git -C /home/bill/src/ai/bilterm fetch origin && git checkout main && git pull --ff-only` (main checkout).
3. Optional: close or merge #290 docs PR if still wanted; remove stale restore worktrees when convenient.
4. Stop. Next feature work needs a new user task.
