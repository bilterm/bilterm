# Requirements (from PRDs)

Both PRDs are PROPOSED; nothing implemented per their own status lines.

## REQ-window-process-wide-ids
- source: docs/plans/multi-session-window-links.md
- description: Process-wide monotonic pane ids plus a permanent saved uid (phase L0).
- acceptance: Two restored v2 files using id 1 get distinct ids and BILTERM_PANE_IDs; move keeps the id; agent mail does not cross sessions; drawer close hits the selected window.
- scope: pane identity

## REQ-window-links-core
- source: docs/plans/multi-session-window-links.md
- description: A window has one home session and can be linked into others (L1).
- acceptance: Switch/park keeps one program (same spawn_generation); unlink leaves it running; close in a linked session only unlinks; program exit destroys everywhere; close in home with links confirms then destroys (offers move instead).
- scope: window linking

## REQ-window-links-persistence
- source: docs/plans/multi-session-window-links.md
- description: Format v3, restore set, journal, transfer v2, rename, undo (L2); delete/kill re-homing (L3).
- acceptance: Round trip spawns once; link cycles harmless; v2 files load; old reader sees a consistent layout; deleting a home re-homes linked windows so no program dies.
- scope: sessions, restore

## REQ-window-links-surfaces
- source: docs/plans/multi-session-window-links.md
- description: Move/Link picker, `:window link|unlink`, RPC `window.link|unlink`, `uid/home/links` in listings, MCP, drawer, session map (L4).
- acceptance: Surface parity; MCP/RPC golden output; dialog snapshot; ro clients cannot link.
- scope: window linking UI

## REQ-repo-records
- source: docs/plans/workspace-export-import.md
- description: Detect and record git remotes per session by reading files, never running git (E1).
- acceptance: Worktree, submodule, credential-URL and hostile .git fixtures pass; `:session repo list|add|remove`, `bilterm repos --json`.
- scope: git repository records

## REQ-workspace-export
- source: docs/plans/workspace-export-import.md
- description: Bundle export with `share` (default) and `backup` profiles and a sha256 manifest (E2); share requires --session or --all.
- acceptance: Planted secrets and home paths are absent from a share bundle.
- scope: workspace export

## REQ-workspace-import
- source: docs/plans/workspace-export-import.md
- description: Untrusted-input import with dry run, parked commands, per-key config merge, --trust, --map (E3).
- acceptance: Export then import into empty XDG dirs gives the same layouts; hostile archives refused.
- scope: workspace import

## REQ-workstation-setup
- source: docs/plans/workspace-export-import.md
- description: New-workstation flow: --clone, missing-program report, user guide (E4). E5 (scheduled/encrypted backup) is a separate decision.
- acceptance: Fresh machine to working layout from one bundle.
- scope: workstation setup

## REQ-export-bundle-format-v-export
- source: docs/plans/workspace-export-import.md
- description: Competing variant A of the bundle format.
- acceptance: Session files carry layout/session data; `repos.toml` lists `panes = [1, 4]` by pane id; no uid or links fields.
- scope: export bundle format

## REQ-export-bundle-format-v-links
- source: docs/plans/multi-session-window-links.md (section 7)
- description: Competing variant B of the bundle format.
- acceptance: bundle_version 1 carries window uid, links and linked_view; repos.toml panes list uids; import remaps uids and never links into a session outside the bundle; phase L2 precedes export E2.
- scope: export bundle format
