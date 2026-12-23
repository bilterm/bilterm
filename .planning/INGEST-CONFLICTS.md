## Conflict Detection Report

### BLOCKERS (0)

### WARNINGS (8)

[WARNING] Detached-window cap differs between two equal-precedence SPECs
  Found: docs/superpowers/specs/2026-12-20-multi-os-window-detach-gather-design.md section 5.7: MAX_DETACHED_WINDOWS 16 separate from remote slots, or raise attach clients to 32 with 16 reserved. docs/superpowers/plans/2026-12-22-multi-os-window-m1.md C1: 8, counted inside MAX_ATTACH_CLIENTS (16)
  Impact: tear-offs can use up slots remote operators need; neither is in locked Section 8 or the plan's confirmed list
  → Choose the cap and update the other document

[WARNING] Competing acceptance variants for the export bundle format
  Found: docs/plans/workspace-export-import.md sections 3-4 list repo panes by id with no uid/links; docs/plans/multi-session-window-links.md section 7 requires uid, links and linked_view from bundle_version 1, uid pane lists, and links L2 before export E2
  Impact: building export first fixes a format that links then breaks
  → Choose one variant; both are kept in intel/requirements.md (REQ-export-bundle-format-v-export, -v-links)

[WARNING] Linked windows versus detached sessions is unspecified
  Found: docs/plans/multi-session-window-links.md section 5 assumes one active session per host and that parked sessions never resize; docs/superpowers/specs/2026-12-20-multi-os-window-detach-gather-design.md section 2.2 renders parked sessions at each detached window's own size, and docs/superpowers/plans/2026-12-22-multi-os-window-m1.md resizes them (fit_session_to)
  Impact: a window linked into the primary and a detached session would have two size owners; the primary-never-shows-a-detached-session guard does not cover links
  → Define size ownership (or refuse the combination) before links or M1-plus-links ships

[WARNING] Above-session layer versus detached OS windows is unspecified
  Found: docs/plans/milestone-browser-window.md section 3.5 keeps above-layer windows visible across session switches on one composed screen; docs/superpowers/specs/2026-12-20-multi-os-window-detach-gather-design.md does not mention that layer
  Impact: BW4 and multi-window could disagree on which OS window draws (and sizes) a pinned-above window
  → Decide (for example primary window only) before BW4

[WARNING] Existing Out of Scope entries contradict ingested scope
  Found: docs/superpowers/specs/2026-12-20-multi-os-window-detach-gather-design.md adds native OS windows; .planning/PROJECT.md Out of Scope says v1 runs inside standard host terminals, and PROJECT.md and REQUIREMENTS.md exclude a built-in browser / rich media (already shipped in Phase 59 and BW1)
  Impact: a merge would leave the project files self-contradictory
  → Approve revising those Out of Scope entries when merging

[WARNING] Shipped phases still marked open in the source plans
  Found: commits 5d67287 (QT2, TR2, BW2, DW2) and 6028551 (QT3) are in e513cd4; docs/plans/milestone-session-quick-terminal.md, milestone-minimize-tray.md, milestone-browser-window.md and research-drag-window-to-session.md do not record them, and they were not in the orchestrator's shipped list
  Impact: a roadmap built from the plan status lines would schedule finished work again
  → Confirm these five as shipped (intel/context.md treats them so) and update the plan status lines

[WARNING] Two SPECs claim the groups tree view, drag-to-group and confirm modal
  Found: docs/plans/agent-groups-and-ontology.md OG6 lists drawer Groups section, AGENTS window tree/hull, confirm modal and drag onto group; docs/plans/milestone-agent-group-visualizer.md DECISION 1 (a recommendation, not marked decided) gives the tree/graph view, drop rule and confirm modal to AV in a separate GROUPS window (AV0 built)
  Impact: the same UI gets planned twice
  → Confirm AV DECISION 1 and trim OG6 accordingly

[WARNING] 3D explorer bundle budget is unresolved
  Found: docs/plans/milestone-3d-explorer.md section 4.4 and spike S5 require at most 450 KB minified / 150 KB brotli (measured FAIL); the 3X3 branch copy of the same doc (commit ca10a88, section 12) enforces 600 / 160 KB and says the owner decision is still pending
  Impact: PRs #345/#346 would merge against a budget the owner has not accepted
  → Owner: accept about 600 KB (keep three.js) or drop three.js

### INFO (9)

[INFO] Auto-resolved: locked decision over M1 plan on unsupported platforms
  Note: docs/superpowers/specs/2026-12-20-multi-os-window-detach-gather-design.md Section 8 decision 6 (locked) says Windows uses the in-window float fallback until M4, and section 1 gives pure TUI the same degradation; docs/superpowers/plans/2026-12-22-multi-os-window-m1.md Goal says Windows and terminal UIs refuse with a notice (not among its five confirmed decisions). Locked wins; amend the plan. A whole session cannot literally be a float pane, so the session form of the fallback (spec section 1: overlay or Tabbed view) needs wording.

[INFO] M1 plan defers part of the spec's close behaviour
  Note: docs/superpowers/plans/2026-12-22-multi-os-window-m1.md decision 4 (owner 2026-12-22): child exits and EOF is the gather; ClosePolicy::Hide deferred. docs/superpowers/specs/2026-12-20-multi-os-window-detach-gather-design.md section 4.4 describes a close intent and both policies. Outcome under the default Gather is the same.

[INFO] M1 plan adds to the spec
  Note: docs/superpowers/plans/2026-12-22-multi-os-window-m1.md adds DetachClaim and DetachSpawn messages (docs/superpowers/specs/2026-12-20-multi-os-window-detach-gather-design.md 4.3 says only that gather needs no new HostMsg), and refines where gathered sessions land (section 4.3). Same precedence, not contradictory.

[INFO] Auto-resolved: explorer focus on a detached session
  Note: docs/plans/milestone-3d-explorer.md section 5.2 switches session before focusing; docs/superpowers/plans/2026-12-22-multi-os-window-m1.md (precedence 0) refuses switching the primary into a detached session. M1 wins: explorer.focus should report the refusal (or focus the OS window) once M1 lands.

[INFO] Recommended, not confirmed, owner decisions
  Note: Decision sections in docs/plans/milestone-browser-window.md, milestone-minimize-tray.md, milestone-session-quick-terminal.md, milestone-agent-group-visualizer.md and agent-groups-and-ontology.md are recommendations; shipped phases relied on them. Only the 3D explorer's 12 are marked DECIDED. They are not recorded as locked.

[INFO] Stale baselines and status lines
  Note: The multi-OS-window spec and M1 plan are based on 74f808d; current main is e513cd4. docs/plans/swarm-of-swarms.md says "phase 1 in progress" though phases 1-2 are shipped (PR #356). docs/plans/milestone-3d-explorer.md says nothing is built though 3X1-3X2 are merged.

[INFO] Shipped work excluded from open scope
  Note: SOS 1-2, BW1, AV0, CB0, CB1, TR1, QT1, DW1, OG0, thin GUI scope flags (PR #351), director plans 1-4 (orchestrator verification, 2026-12-22).

[INFO] Lock status taken from the orchestrator
  Note: multi-OS-window Section 8 decisions are recorded as locked in intel/decisions.md although the classification has locked: false. No ADRs, no locked-vs-locked conflicts, no existing CONTEXT decisions block contradicted. With milestones-index.md removed, the cross-ref graph has no cycles.

[INFO] Existing planning baseline is behind
  Note: .planning/STATE.md and ROADMAP.md stop at v3.3.0 / Phase 71; code is at v3.10.0. New phases would number from 72.
