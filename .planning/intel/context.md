# Context

No DOC-type documents in this ingest set (docs/plans/milestones-index.md was removed from the manifest).

## Shipped state (not open work)
- source: orchestrator, verified 2026-12-22 (origin/main e513cd4, v3.10.0)
- SOS phases 1-2 (PR #356); BW1; AV0; CB0, CB1; TR1; QT1; DW1; OG0; thin GUI --socket/--session/--window/--pane/--ro (PR #351); director plans 1-4.

## Also shipped (found in e513cd4 history; source doc status lines say otherwise)
- source: git commits 5d67287 and 6028551, ancestors of e513cd4
- QT2, TR2, BW2, DW2 (5d67287, "full verify.sh PASS 278/278"); QT3 (6028551).
- source: git history of e513cd4
- Explorer 3X1 and 3X2 are merged (src/api/rpc_explorer.rs, src/api/explorer_http.rs, PRs through #344).

## In progress
- source: orchestrator, verified 2026-12-22
- SOS phase 3 (branches, no PR). Explorer 3X3/3X4: PRs #345/#346, awaiting manual checks.

## Planning baseline
- source: .planning/STATE.md
- Existing planning stops at v3.3.0 (phases 1-71, 2026-11-09). Later work was tracked only in docs/plans and docs/superpowers.
