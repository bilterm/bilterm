# Decisions

No ADRs were ingested. The entries below are the owner decisions of 2026-12-21 (multi-OS-window), locked per the orchestrator (the classification itself says locked: false).

## MOSW-D1: Primary architecture
- source: docs/superpowers/specs/2026-12-20-multi-os-window-detach-gather-design.md (Section 8)
- status: locked
- decision: Option C: child `bilterm --thin-gui --detached-child` processes over #347 scoped attach behind `WindowHostBackend`. The in-process GUI starts the attach listener on demand at the first tear-off.
- scope: multi-OS-window architecture

## MOSW-D2: Detached window close button
- source: docs/superpowers/specs/2026-12-20-multi-os-window-detach-gather-design.md (Section 8)
- status: locked
- decision: `ClosePolicy::Gather`: re-dock into the primary window, PTYs stay alive; `:window close` / `:session end` remain the explicit destructive actions.
- scope: detached window close

## MOSW-D3: macOS Dock / Cmd+Q
- source: docs/superpowers/specs/2026-12-20-multi-os-window-detach-gather-design.md (Section 8)
- status: locked
- decision: `NSApplicationActivationPolicyAccessory` on detached children (one Dock icon owned by the primary window; Cmd+Q handles all).
- scope: macOS detached children

## MOSW-D4: No UI mode
- source: docs/superpowers/specs/2026-12-20-multi-os-window-detach-gather-design.md (Section 8)
- status: locked
- decision: There is no `:ui mode`, `UiWindowMode`, mode badge or `ui.mode` RPC. Each tear-off is an explicit command; `:gather all` returns to fully contained.
- scope: UI mode

## MOSW-D5: Torn-out single pane
- source: docs/superpowers/specs/2026-12-20-multi-os-window-detach-gather-design.md (Section 8)
- status: locked
- decision: Collapse the parent split, remembering the `LeafSlot` for exact restore; a sole pane shows a `[DETACHED]` placeholder.
- scope: pane tear-off

## MOSW-D6: Keys and Windows timing
- source: docs/superpowers/specs/2026-12-20-multi-os-window-detach-gather-design.md (Section 8)
- status: locked
- decision: Window-mode keys `e` (detach pane), `E` (gather all), `S` (pop out session). Native Windows multi-window waits for the M4 named-pipe thin transport; until then Windows uses the in-window float fallback.
- scope: key bindings, Windows

## MOSW-D7: Build order
- source: docs/superpowers/specs/2026-12-20-multi-os-window-detach-gather-design.md (Section 8)
- status: locked
- decision: Sessions first (M1), then single panes (M2), then panels starting with the Drawer only (M3).
- scope: milestone order
