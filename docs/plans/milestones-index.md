# Session UX milestones: index, dependencies and dispatch order

Status: PLAN. Date: 2026-12-05. Verification host terms: "Linux" = remote Linux build host, "macOS" = a Mac (GUI checks),
"Windows" = a Windows VM.

## 1. Milestones

| Id | Plan | Prefix | Phases |
|---|---|---|---|
| Visualizer | [milestone-agent-group-visualizer.md](milestone-agent-group-visualizer.md) | AV | AV0..AV6 |
| Browser window | [milestone-browser-window.md](milestone-browser-window.md) | BW | BW1..BW5 |
| 3D explorer | [milestone-3d-explorer.md](milestone-3d-explorer.md) | 3X | 3X0..3X5 (PLAN, not scheduled; needs BW1, soft BW2) |
| Quick terminal | [milestone-session-quick-terminal.md](milestone-session-quick-terminal.md) | QT | QT1..QT4 |
| Minimize tray | [milestone-minimize-tray.md](milestone-minimize-tray.md) | TR | TR1..TR4 |
| DnD research | [research-drag-window-to-session.md](research-drag-window-to-session.md) | DW | DW1..DW3 (DW3 deferred) |
| External | `agent-groups-and-ontology.md` (branch `docs/agent-groups-ontology`) | OG | OG0..OG9 |

## 2. Dependency graph

```
OG0 -> OG1 -> OG2 -> OG3 -> OG4 -> OG5 -> OG6 -> OG7
 |      |      |      |      |      |
 |      |      |      |      |      +--> AV4 (fan-out UI)
 |      |      |      |      +---------> AV5 (teams)
 |      |      |      +----------------> AV2 (rollup, graph)
 |      |      +-----------------------> AV3 (organize, drag)
 |      +------------------------------> AV1 (tree from GroupStore)
 +-------------------------------------> AV6 (class view);  OG7 -> AV6 (instance view)
AV0 (no OG dependency) -> AV1 -> AV2 -> AV3 -> AV4 -> AV5 -> AV6

QT1 -> QT2          TR1 -> TR2
QT1 -> QT4          TR1 -> TR3 <- QT1, BW4
QT1 + TR1 -> QT3    TR1 -> TR4 <- DW2
BW1 -> BW2 -> BW3 -> BW4 -> BW5
BW1 -> 3X1 -> 3X2 -> 3X3 -> 3X4 -> 3X5 (3X0 spike first; 3X5 thin-client claim after BW2)
DW1 -> DW2 (-> DW3 deferred)
AV3 after DW1 (shared drop-target code)
```

## 3. Parallel now, with file conflict risk

| Phase | Conflict risk with the other first-wave phases |
|---|---|
| QT1 | Medium: `wm/mod.rs`, `window_manage.rs`, `window_manage_bulk.rs`, `session.rs`, `ui/mod.rs`, `window_mode_tables.rs`. |
| TR1 | Medium: `session.rs`, `window_manage.rs`, `drawer.rs`, `keyboard_focus.rs`, `window_mode_tables.rs` (`_`). |
| BW1 | Low: new files plus `session.rs`, `rpc_media.rs`, `completion.rs`. |
| AV0 | Low: new files plus one-line hooks and `keyboard_focus.rs`. |
| DW1 | Low: `drawer/drag.rs`, docs. |
| Universal | `action.rs`, `action_tests.rs`, `execute_wm.rs` (1151 of 1200), `wm/mod.rs` (1154 of 1200), `rpc.rs`, `mcp.rs`, `completion.rs`: textual rebase conflicts only; keep each PR to one arm/field. |

Shared prep PR (S, optional, merge first): move window-family arms out of `src/colon_command/execute_wm.rs` into
`execute_windows.rs`, and add `park_session_extras`/`unpark_session_extras` helpers in `window_manage_bulk.rs`. This
removes the two near-limit and most likely conflict points. If skipped, QT1 introduces the helper.

## 4. Recommended dispatch order

Confirmed with one adjustment. Wave 1 (parallel): **QT1, TR1, BW1, AV0**, plus **DW1** (tiny). Adjustment: serialize merge, not
work, in the order QT1 -> TR1 -> BW1 -> AV0 for the shared files (`keyboard_focus.rs`, `session.rs`, `window_mode_tables.rs`,
`ui/mod.rs`); the other three rebase. Wave 2: QT2, TR2, BW2, AV1 (needs OG1), DW2. Wave 3: QT3 (QT1+TR1), TR3, BW3, AV2/AV3,
QT4. Wave 4: BW4, BW5, AV4..AV6, TR4.

Chord and key table (one place, avoids collisions): Window mode `_` minimize, `+` restore last, `T` focus tray, `W` new browser
window, `O` float, `P` pin region, `A` pin above, `g` quick terminal cd picker, `F H V Y U B N D` quick sizes (only while the quick
terminal is focused), `G` groups window; global `Ctrl+Alt+Y` is taken by Video, so the groups chord is decided in AV0 (leader key
if no free global chord).

## 5. Verification per phase

| Phase | Linux | macOS | Windows |
|---|---|---|---|
| QT1-QT4 | all (QT4 with host-ptys) | QT1 GUI, QT2 lsof, QT4 live restart | build + quoting, respawn path |
| TR1-TR4 | all | GUI strip, drag | build + headless |
| BW1-BW5 | all (CDP smoke if Chromium) | GUI textures, CDP paths | synthetic backend |
| AV0-AV6 | all | GUI render/drag | headless |
| DW1-DW3 | all | DW1 GUI, DW3 fd passing | DW2 headless, DW3 refusal |

## 6. Owner decisions (all milestones)

Collected in each plan's last section. Headline defaults: quick terminal per session (global available); tray on in modern
profiles, off in Legacy; browser window has no PTY and float mode is per window in modern profiles; AV owns the group tree
view and OG6 reuses it; group chord decided in AV0; DnD: do DW1+DW2, defer cross-host DW3.
