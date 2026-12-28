---
gsd_state_version: "1.0"
milestone: v4.0
current_phase: 72.1
current_phase_name: safe-link-and-path-opening
status: executing
stopped_at: "Phase 72.1 PR 1 of 4 merged (PR #366); next: PR 2 keyboard hints (LINK-03)"
last_updated: "2026-12-26T17:01:00Z"
last_activity: 2026-12-26
last_activity_desc: "Phase 72.1 PR 1 of 4 merged (PR #366): LINK-01, LINK-02 complete; LINK-03..05 open"
state_head: 53d7edb
progress:
  total_phases: 81
  completed_phases: 72
  total_plans: 161
  completed_plans: 155
  percent: 89
milestone_name: "Multi-window & cross-host"
---

# Project State

## Project Reference

See: .planning/PROJECT.md (updated 2026-12-22)

**Core value:** A responsive composite terminal pane (movable/resizable floating command prompt over a full-PTY output canvas that scrolls underneath) that can be split horizontally/vertically, stacked/shuffled in z-order via keyboard or mouse, styled with classic IBM 3270 mainframe & DOS Borland Turbo Vision or Non-Retro Modern Minimal / Liquid Glass aesthetics, and integrated seamlessly with `tmux` and the persistent `Bilterm` (`Herdr` + TRON `MCP`) multiplexer daemon.
**Current focus (2026-12-26):** Milestone v4.0 Multi-window & cross-host. Phase 72 (SOS phase 3) is complete (PR #362); its check between two real machines is a deferred item. Phase 72.1 (safe link and path opening) is in progress: PR 1 of 4 is merged (PR #366). Next: PR 2, keyboard hints (LINK-03).

## Current Position

Phase: 72.1 (safe-link-and-path-opening) — IN PROGRESS (PR 1 of 4 merged in PR #366; LINK-03..05 open)
Plan: —
Status: Milestone v4.0 registered; Phase 72 complete; Phases 72.1, 72.2, 73–79 open (72.1 and 72.2 inserted 2026-12-23 ahead of 73; 72.2 in progress on `review/arch-ui-uniformity`). Backlog 999.1–999.11 unsequenced.
Last activity: 2026-12-26 — Recorded Phase 72.1 PR 1 as merged (PR #366).

Progress: [█████████░] 89% (72/81 Phases; Backlog excluded)

## Performance Metrics

**Velocity:**

- Total plans completed: 143
- Average duration: 0 min
- Total execution time: 0.0 hours

**Recent Trend:**

- Last 5 plans: 60-01, 60-02, 60-03, 59-01, 59-02
- Trend: Stable

## Accumulated Context

### Decisions

Decisions are logged in PROJECT.md Key Decisions table.
Recent decisions affecting current work:

- [Init]: Composite Window Pane (`OutputCanvas` + `FloatingPrompt` + `OiaStatusBar`) is the atomic layout unit across all H/V splits and z-order stacks.
- [Init]: Child PTY dimensions stay fixed to full `OutputCanvas` rect so moving/resizing/hiding `FloatingPrompt` never triggers `SIGWINCH` reflow storms.
- [Init]: Three-signal input routing (`OSC 133` + `tcgetpgrp` + `termios !ECHO` + `DECSET 1049`) prevents `sudo` password echo leaks and interactive REPL lockouts.
- [Init]: Custom `occlude_rect` buffer pass sanitizes split 2-column wide graphemes at floating prompt, stacked pane, Guake drop-down overlay, and Turbo Vision drop-shadow boundaries.
- [Phase 50]: Classic drawer goldens generated on untouched tree; never regenerate in Phase 50
- [Phase 51]: 51-13: final gate green (verify.sh, 11 Legacy goldens, doc gates); UIT-01..04 and FND-R01..04 ticked.
- [Phase 51 Followups]: Resolved all 11 items; split `src/wm/drawer.rs` and `src/wm/agents_window.rs` into focused submodules to adhere to 800-1000 line ceilings (`ARCH-R04`).
- [Phase 53]: Added in-place `RenameDialog` modal for keyboard/mouse renaming of windows, sessions, and drawer entries with Esc cancel and Enter confirm.
- [Phase 53]: Added universal right-click context menu across Classic, Modern Minimal, and Liquid Glass modes for instant window management.
- [Phase 45]: Design system profile engine verified across 8 profiles with persistent `:appearance` lifecycle.
- [Verification]: Composable runner `scripts/verify.sh` supports 8 tiers (smoke, unit, integration, system, perf, stress, torture, security), `--match`, `--coverage` (`cargo-llvm-cov`), `--xvfb`, `report.md`, and `junit.xml`.
- [Phase 56]: Live and snapshot drawer peek preview pane designed with zero-copy, zero-`SIGWINCH` compositing and transient Esc/click-to-focus semantics (`56-RESEARCH.md`, `56-CONTRACT.md`).
- [Phase 57]: Smart MIME-aware clipboard paste fix for Herdr/Claude Code in `RawPtyPassthrough` wrapping text in `DECSET 2004` bracketed paste; multi-session tagged `ClipboardRegistry` and first-class `CLIPBOARD` viewer window designed (`57-RESEARCH.md`, `57-CONTRACT.md`).
- [Phase 56 & 57]: Marked COMPLETE (`80994fb` / `2f069bf`, `PASS 129/129`, `GOLDENS OK 11`, PR #31).
- [Phase 58]: Local AI STT optional module (`src/stt/`) spike complete: zero-bloat two-tier audio capture, OpenAI-compatible Whisper + Ollama + CLI protocols, prompt buffer staging, and OIA status bar telemetry (`58-RESEARCH-SPIKE.md`, `58-ARCHITECTURE-ADR.md`).
- [Phase 59]: Embedded Chrome engine browser canvas (CDP Screencast frame-sink) and 60fps RGBA video player canvas (`ffmpeg` pipe + audio sync) spike complete across GUI (`GuiTextureQuad`) and TUI (`Kitty`/`Sixel`/`HalfBlock`) (`59-RESEARCH-SPIKE.md`, `59-ARCHITECTURE-ADR.md`).
- [Phase 60]: Completed Phase 60: Multi-Surface Web Frontend Backend & `@agent-manager/protocol` Bridge (`WEB-FE-01..04`).
- [Phase 65]: Registered Phase 65: Architectural Guardrails & Type-Safe Domain Hardening (`GUARD-01..03`): type-safe `SignalablePid` newtype preventing broadcast/init signaling, `PaneTransport` sum type separating local PTY from remote bridge, and mouse focus isolation in `src/input/mouse.rs`.

- [Phases 61–65]: Marked COMPLETE (FIX-01..03, COPY-01..02, KEY-01..03, TRAF-01..04, GUARD-01..03).
- [Milestone v3.3.0]: Registered Phases 66–71 (LIVE-01..04, HERDR-01..04, BEYOND-01..04, SWARM-01..04, HUD-01..04, COORD-01..04): always-on foreground RPC, agent/pane/workspace CLI with zero-polling wait, semantic introspection & context bus, worktree swarm DAG runner, Mission Control HUD, hierarchical coordinate addressing & title-bar badge.

- [v4.0]: Multi-OS-window spec section 8 decisions are locked; locked decision 6 (float fallback) overrides the M1 plan's "refuse with a notice".
- [v4.0]: Work between v3.4.0 and v3.10.0 was done outside GSD (ROADMAP.md "Shipped outside GSD").

### Pending Todos

None.

### Blockers/Concerns

- Phase 73: detached-window cap (8 vs 16) is undecided.
- Backlog open decisions: export bundle format (999.11), linked-window sizing (999.10), BW4 drawing owner (999.2), OG6/AV split (999.4), 3D explorer bundle budget (999.1; blocks PRs #345/#346).
- ROADMAP.md progress table still shows Phases 66–71 as Planned 0/1 while STATE/REQUIREMENTS mark them Complete (pre-existing).

## Deferred Items

Items acknowledged and carried forward:

| Category | Item | Status | Deferred At |
|----------|------|--------|-------------|
| Verification | Phase 72: between two real machines linked over ssh, run `--on NAME`, `--on @tag` and a host-prefixed selector, then stop one host and confirm a per-host failure in the tag result | Open; the owner chose to move past Phase 72 without it | 2026-12-24 |
| Verification | Phase 72.1 PR 1: run the Windows-only code on Windows (it type-checks but has never run) | Open; merged in PR #366 without it | 2026-12-25 |
| Verification | Phase 72.1 PR 1: build the macOS working-directory lookup (`proc_pidinfo`) on a Mac | Open; merged in PR #366 without it | 2026-12-25 |
| Verification | Phase 72.1 PR 1: start a real editor pane and a real pager pane (no test does; the `:web external` refusal is checked by message only) | Open; merged in PR #366 without it | 2026-12-25 |
| Review | Phase 72.1 PR 1: independent review of the last two commits (`2e1c8bd`, the fixes from the third review, and `a0d8f02`, the link menu refusal for API callers) | Open; merged in PR #366 without it | 2026-12-25 |

## Session Continuity

Last session: 2026-12-26T17:01:00Z
Stopped at: Phase 72.1 PR 1 of 4 merged (PR #366); next: PR 2 keyboard hints (LINK-03).
Resume file: None
