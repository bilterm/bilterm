---
status: COMPLETE
next: nothing pending here; cvm run needs task + budget + network in `~/src/swe-skills-2`
depends: [swe-skills-2]
---

# Handoff — bilterm restore-r7 — 2026-12-11

**Status:** COMPLETE
**For:** only if the user re-opens restore or names a cvm task
**Harness:** Grok Build. Shrink is **New Chat**. There is no `/compact`.

## What is done

- Restore review trials on `fix/restore-review` (`6b383fb` + docs `f5d0f0a`), pushed. Verify evidence in `/datanapps/restore-trial/review/fix-report.md`.
- cvm skill/registry locators committed in `~/src/swe-skills-2` as `5719e18` on `feat/wire-wip-skills`, pushed.

## What is not done

- No cvm agent run (needs task, budget, network from the user).
- Untracked unwired skills under swe-skills-2: `live-ui-feedback`, `machine-readable-architecture`.

## Do not

- Re-open trial 2. Do not edit the dirty cvm tree. Do not open a bilterm PR unless asked.

## Resume

Nothing pending in this worktree. For a cvm run, read `~/src/swe-skills-2/skills/running-agents-in-cvm/SKILL.md` after the user supplies task + budget + network.
