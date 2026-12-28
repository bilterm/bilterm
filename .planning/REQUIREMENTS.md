# Requirements: Bilterm

**Defined:** 2026-10-19
**Core Value:** A responsive composite terminal pane (movable/resizable floating command prompt over a full-PTY output canvas that scrolls underneath) that can be split horizontally/vertically, stacked/shuffled in z-order via keyboard or mouse, styled with classic IBM 3270 mainframe & DOS Borland Turbo Vision aesthetics, and integrated seamlessly with `tmux`.

## v1 Requirements

Requirements for initial release. Each maps to roadmap phases.

### PTY & Virtual Terminal Engine (`PTY`)

- [x] **PTY-01**: User can spawn and interact with standard shells (`bash`, `zsh`, `fish`, PowerShell/cmd) inside a full PTY with VT100/ANSI/TrueColor rendering and scrollback buffer.
- [x] **PTY-02**: User can run full-screen Alternate Screen TUI programs (`vim`, `nvim`, `htop`, `less`, `fzf`) via `DECSET 47/1047/1049` detection, automatically hiding the pane's floating prompt and routing raw keystrokes directly to the PTY until exit (plus a manual toggle hotkey).
- [x] **PTY-03**: User can safely answer interactive password prompts (`sudo`, `ssh`) and sub-REPLs (`python`, `node`, `git add -p`) via three-signal line-discipline/foreground-process detection (`OSC 133` + `tcgetpgrp` + `termios !ECHO`) without cleartext echo leaks or input deadlocks.
- [x] **PTY-04**: User can copy and paste text seamlessly with bracketed paste (`DECSET 2004`) and `OSC 52` clipboard integration.

### Composite Window Pane & Floating Command Prompt (`PANE`)

- [x] **PANE-01**: Each terminal pane operates as a self-contained **Composite Window Pane** (`OutputCanvas` + `FloatingCommandPrompt` + `StatusBar`), where live PTY output and scrollback span 100% of the pane's canvas height and scroll directly underneath the floating command prompt without triggering `SIGWINCH` reflow storms when moving/hiding the prompt.
- [x] **PANE-02**: User can pin a composite pane's floating command prompt to the top of the pane (IBM 3270 mainframe default), pin it to the bottom, or float it freely at any vertical offset within the pane.
- [x] **PANE-03**: User can resize the floating command prompt's height and edit multi-line commands with live shell syntax highlighting (`tree-sitter-bash`) and fuzzy command history search (`nucleo-matcher`).
- [x] **PANE-04**: User can move, pin (top/bottom), and resize the floating command prompt using all three modalities: keyboard shortcuts, mouse drag-and-drop on the prompt border/titlebar, and `:command` / configuration settings.
- [x] **PANE-05**: User can jump between previous command invocations and their corresponding output blocks in scrollback using `OSC 133` semantic prompt markers and submission indexing.

### Window Management: H/V Splits, Z-Order Stacking & Guake Drop-Down (`WM`)

- [x] **WM-01**: User can split any composite pane horizontally or vertically, spawning a new independent `CompositePane` (each with its own PTY `OutputCanvas` and its own `FloatingCommandPrompt`) in a Binary Split Tree layout.
- [x] **WM-02**: User can stack composite panes in z-order (`Vec<PaneId>`), shuffle/rotate the pane stack top-to-bottom or bottom-to-top, and selectively raise any pane to the front via keyboard shortcuts (including window number hotkeys `Alt+1`..`Alt+9` / picker) or mouse clicks.
- [x] **WM-03**: User can move, resize, focus/raise, zoom/maximize, and close composite panes via keyboard chords, mouse dragging/clicking on window borders, or in-prompt `:command` execution, with accurate reverse-z-order mouse hit-testing and pane-local SGR (1006) mouse coordinate translation.
- [x] **WM-04**: Overlapping floating prompts, stacked composite panes, and drop shadows sanitize 2-column wide Unicode/CJK/Emoji graphemes at occlusion boundaries (`occlude_rect`) so underlying multi-column characters never corrupt border alignment.
- [x] **WM-05**: Persistent Guake/Quake-Style Drop-Down Quick Terminal: User can press a dedicated hotkey to toggle a persistent pop-over standard terminal overlay (Guake style) for quick/btw commands that preserves its live PTY session when hidden.

### Retro Aesthetics, Unicode/Glyphs, Status Bars & Cursors (`UI`)

- [x] **UI-01**: Composite panes and floating prompts render classic **DOS Borland Turbo Vision (Turbo C / Turbo Pascal) windowing chrome**, including double-line active borders (`╔═╗`) vs single-line inactive borders (`┌─┐`), 2-col right / 1-row bottom translucent/shaded character-cell drop shadows, window number badges (`[1]`, `[2]`), and clickable border widgets (`[▪]` close, `[↕]` zoom/maximize, `◢` resize corner).
- [x] **UI-02**: User can switch between classic **Borland Turbo C / Turbo Pascal** color schemes (Royal Blue, Cyan, Yellow, White CGA/EGA/VGA palettes), **IBM 3270 Mainframe** themes (3278 Phosphor Green, 3279 Amber, Monochrome), and custom user-defined TrueColor/256-color palettes.
- [x] **UI-03**: User can configure rich **Unicode glyphs, dingbats, CP437 retro symbols, Braille/block elements, Powerline dividers, and Nerd Font icons** across window borders, titles, and status bars with strict `unicode-width` alignment.
- [x] **UI-04**: User can customize the **Status Bars** (combining the **IBM 3270 Operator Information Area [OIA]** state indicators [`READY`, `X SYSTEM`, `INPUT: CMD BOX` vs `RAW PTY`, row/col coordinates, `[Stack: 1/N]`] and the **Borland DOS Function-Key Bar** [`F1 Help  F5 Zoom  F6 Next...`]) with modular segments, custom icons, and dynamic shell/git/tmux telemetry.
- [x] **UI-05**: User can select and customize cursor/caret styles, including the **IBM 3270 full-pane cross-hair cursor** (horizontal row + vertical column ruler assist via non-destructive cell tinting), **solid block**, **blinking hollow block**, **underscore**, and **vertical bar** carets.

### Configuration & Theme Engine (`CFG`)

- [x] **CFG-01**: User can configure Bilterm via a human-friendly configuration file (`~/.config/bilterm/config.toml` primary via `serde`/`toml`, plus support for `.ini`-style theme/config files) covering default prompt position/height, keybindings, status bar segments, Unicode/Nerd Font glyph sets, cursor/cross-hair styles, and custom color themes.

### Tmux Integration & Cross-Platform Support (`TMUX` & `PLAT`)

- [x] **TMUX-01**: Bilterm detects when running inside an outer `tmux` session (`$TMUX`), automatically avoids prefix key collisions, wraps `OSC 52` clipboard sequences in `DCS tmux;` passthrough, and displays outer `tmux` context in the status bar.
- [x] **TMUX-02**: User can attach Bilterm to `tmux` sessions/panes via `tmux` CLI / Control Mode (`tmux -CC`) integration so composite panes can be backed by persistent `tmux` sessions.
- [x] **PLAT-01**: Full support on **Linux** (primary target, Phase 1+ baseline) and **macOS** (POSIX PTY + slave FD/sysctl termios parity), followed by **Windows** (`ConPTY` pseudo-console support).

### Quality, Architecture Documentation & Extensive User Manual (`QUAL`)

- [x] **QUAL-01**: Comprehensive automated test suite (unit tests, Ratatui `TestBackend` + `insta` visual snapshot tests for overlays/borders/wide-chars, and headless PTY integration tests) audited with `test-coverage` and `test-driven-development` skills.
- [x] **QUAL-02**: Complete technical architecture documentation, ADRs, and Mermaid/ASCII component & data-flow diagrams in `docs/architecture/` built using the `docs` and `documentation-and-adrs` skills.
- [x] **QUAL-03**: Extensive multi-chapter User Manual in `docs/user-guide/` (covering quickstart, composite panes, floating prompt controls, H/V splits, z-order stacking/shuffling, Guake drop-down terminal, IBM 3270 & Borland Turbo Vision themes/cursors/status bars, `config.toml` reference, and `tmux` workflows) built using the `writing-user-guides` skill.

### Security Hardening (`SEC`)

- [x] **SEC-R01**: Headless listener defaults to a 0600 Unix domain socket under `$XDG_RUNTIME_DIR`; non-loopback TCP requires `--allow-remote` plus a bearer token read from a 0600 file via `auth.login` handshake.
- [x] **SEC-R02**: `workspace.snapshot` `ppm_path` parameter for RPC and MCP clients is confined to a designated snapshot directory (`$XDG_STATE_HOME/bilterm/snapshots` or `--snapshot-dir`), rejecting directory traversal, absolute paths, and subdirectories.
- [x] **SEC-R03**: All Bilterm-chosen temporary files (shell integration rc files, history exports, session fallback, `.cast` recordings, OpenSSH `ControlPath`) reside within a verified per-user 0700 private directory with race-free 0600 `O_EXCL` writes.
- [x] **SEC-R04**: SSH argv builders reject option injection (disallowing leading `-`, control characters, or whitespace) and emit `--` before destination arguments.

### Architecture & Modularity Refactoring (`ARCH`)

- [x] **ARCH-R01**: Unified `Action` command vocabulary and data-driven keymap replacing duplicate dispatch paths across key handlers, `:colon` commands, playbooks, and JSON-RPC/MCP, including context-aware `Ctrl+B` / `Ctrl+X` leader prefix handling (`Ctrl+B` standalone with `$TMUX` auto-fallback to `Ctrl+X`), `tmux`/`herdr` post-leader chord parity (`"`, `%`, `n`, `p`), held-`Ctrl` leader chord normalization (`Ctrl+X Ctrl+<key>` / `Ctrl+B Ctrl+<key>`), and `asciinema` PTY-wrapper control harmonization (`Phase 22`, review P1.1).
- [x] **ARCH-R02**: Encapsulated `WindowManager` and `CompositePane` invariants behind private fields, single `remove_pane` / `submit_command` methods, `enum Modal`, and `enum Focus` (`Phase 21`, review P1.2).
- [x] **ARCH-R03**: `TerminalBackend` trait decoupling `vt100_ctt` from `ui/` and `pane/` via `GridSnapshot` / cell views (`Phase 23`, review P1.3).
- [x] **ARCH-R04**: Mega-module decomposition splitting `vt/`, `pane/`, `input/`, `api/`, `ui/`, and `wm/` along functional seams so source files trend toward a soft ~800–1000 line target (relaxed in Phase 43; 1200-line backstop), `cell_to_ratatui_style` moves to `ui/`, `colon_command` moves out of `pane/`, and the `pane ↔ wm` cycle is eliminated (`Phase 20`, review P1.4).
- [x] **ARCH-R05**: Unwired-subsystem resolution and CI feature matrix (`cargo hack check --each-feature`) for `VtWorkerHandle`, `TmuxControlSubprocess`, and `ghostty-vt` (`Phase 23`, review P1.5).
- [x] **REC-02**: Built-in Whole-Workspace Asciicast v2 (`.cast`) compositor frame recorder (`:record start [path]` / `:record workspace [path]` / `:record pane [path]` / `:record stop` + `Action::RecordStart` / `Action::RecordStop`) that diffs rendered `ratatui::buffer::Buffer` frames into ANSI escape sequences so multi-pane splits, z-order stacks, floating command prompts, Borland menus, 3270 cross-hairs, and modals are captured into a single playable `.cast` stream (`Phase 22`).

### Slide-Out Sessions/Windows/Panes Drawer, Dynamic Typography & Graphical Canvas (`DRW`, `FONT`, `TEK`, `CANV`)

- [x] **DRW-01**: `herdr`-style slide-out Sessions / Windows / Panes & Fleet drawer supporting 4-edge docking (`Left`, `Right`, `Top`, `Bottom`), 3 visibility policies (`OnDemand` via hotkey/leader chord/`:drawer`, `Fixed` pinned, and `AutoHide` triggered on leader activation, mouse edge hover, or background pane alert), and 2 layout modes (`Overlay` floating over workspace with Borland drop shadow and zero `SIGWINCH`, or `Push` carving out `drawer_rect` from `workspace_area` and auto-resizing panes) (`Phase 24`).
- [x] **DRW-02**: High-density telemetry status glyphs inside the slide-out drawer displaying hierarchical tree topology (`├─`, `╰─` for Sessions → Windows/Layouts → Panes & Fleet Nodes) alongside live per-pane badges: focus/z-order rank (`► [1] Z:1/4`), activity braille spinner (`⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏`) + throughput sparkline (`▁▂▃▅▆▇`), last command exit status (`⚙ RUN`, `✓ 0`, `✗ 1`), mode/security badges (`🖥 ALT`, `🔑 !ECHO`, `🔒 PROT`, `⏺ REC`, `📡 BCAST`, `🔔 N` unread alerts), and transport badges (`🌐 SSH`, `🔗 TMUX`) (`Phase 24`).
- [x] **FONT-01**: Dynamic terminal text and font size scaling (`Ctrl++`/`Ctrl+=`, `Ctrl+-`, `Ctrl+0`, `:fontsize <pt|pct|+|-|reset>`, `config.toml` `font_size_pt` / `font_scale_pct`) driving vector SVG / PPM pixel cell scaling and viewport `(rows, cols)` recalculation in `GuiWorkspaceRenderer`, DEC double-width/double-height line attributes (`DECDWL` `\x1b#6`, `DECDHL` `\x1b#3`/`\x1b#4`) and multi-cell banner glyphs on the TUI canvas, plus optional host-terminal `OSC 50` / Kitty remote font-size passthrough (`Phase 25`).
- [x] **TEK-01**: Classic Tektronix 4010/4014 vector graphics emulation (`\x1b[?38h` enter Tek mode, `\x1b[?38l` return to VT100, `:canvas tek`) decoding 10-bit/12-bit 4096×3120 vector coordinates (`GS` `0x1D` move/draw, `FS` point plot, `RS` incremental plot, `ESC` solid/dotted/dot-dash/short-dash/long-dash line styles, and `\x1b\x0c` screen erase with green 3278 / amber 3279 phosphor persistence decay) (`Phase 26`).
- [x] **CANV-01**: Modern 2026/2027 retained scene-graph, 2D sprite engine, declarative live plotting (`line`, `scatter`, `bar`, `candlestick`, `heatmap`), and interactive image viewer (`pan`/`zoom`/`inspect` for PNG/RGBA/PPM/SVG) controllable via OSC/APC escape sequences, `:canvas ...` commands, and JSON-RPC/MCP `canvas.*` methods, backed by a dual rasterizer (Unicode 2×4 Braille `U+2800..U+28FF` + 2×3 Sextant `U+1FB00..U+1FB3B` + Quadrant sub-cell TrueColor in TUI mode; full-resolution vector/pixel rendering in `GuiWorkspaceRenderer`) (`Phase 26`).
- [x] **CANV-02**: High-resolution anti-aliased RGBA pixel canvas rasterizer (`PixelCanvasBuffer` in `src/ui/pixel_canvas.rs`) rendering `PaneCanvasScene` and `TektronixState` with Xiaolin Wu anti-aliased lines/curves, smooth radial/filled shapes, bilinear image scaling, high-DPI plot axes/gridlines, `.ppm`/`.svg` export (`:canvas export <file>`), and direct pixel blitting into `GuiWorkspaceRenderer` (`Phase 27`).
- [x] **SSH-GFX-01**: Adaptive multi-transport graphics engine (`CanvasRenderBackend`: `Auto`, `Kitty`, `Sixel`, `ITerm2`, `HalfBlock`, `Braille`, `Sextant`, `Quadrant`) that auto-detects host terminal capabilities over pure SSH and local sessions (`$TERM`, `$TERM_PROGRAM`, `$KITTY_WINDOW_ID`, `$GHOSTTY_RESOURCES_DIR`, `$WEZTERM_EXECUTABLE`, `$TMUX`), encodes RGBA pixel frames into Kitty (`APC G`), DEC Sixel (`DCS q`), iTerm2 (`OSC 1337`), or `tmux` passthrough (`\x1bPtmux;...\x1b\\`), and provides a 24-bit TrueColor `1×2` Half-Block (`▀`) bitmap mode alongside `2×4` Braille and `2×3` Sextant sub-cells with floating-prompt occlusion (`Phase 27`).
- [x] **CLI-GFX-01**: Built-in CLI and colon-command helpers (`bilterm plot`, `bilterm img`, `:canvas backend <mode>`, `:canvas export <path>`, `:canvas hires`) for plotting data series and rendering high-resolution graphics across SSH and local GUI/TUI sessions (`Phase 27`).

### Smooth Scrolling, Mainframe Block/Page-Mode Paging & Exit Protection (`Phases 29–30`)

- [x] **SCRL-01**: Default smooth scrolling across all terminal panes (sub-cell/interpolated kinetic scrolling in Native GUI mode and inertial velocity-damped scrolling in TUI mode, configurable via `scroll_mode = "smooth" | "instant" | "page"` in `config.toml` and `:scroll smooth`) (`Phase 29`).
- [x] **SCRL-02**: Per-pane Mainframe / Timeshare Block & Page-Mode Scroller (`:scroll page` / `:scroll block`, `Ctrl+X PageDown`, OIA status toggle) inspired by IBM 3270 / VM/CMS `MORE...` / `HOLDING` and TOPS-20 page-mode terminals: fills one viewport page of output and pauses display with an OIA `MORE...` / `HOLDING` indicator (while buffering incoming PTY bytes in the background worker without loss) until the user advances a page (`Enter`, `Space`, `PageDown`, `PF8`/`PA2`) or steps back a block (`b`, `PageUp`, `PF7`) (`Phase 29`).
- [ ] **SAFE-01**: Accidental `exit` / `logout` / `Ctrl+D` protection on the final pane of a session or on a Root Session: intercepts `exit`/`logout`/`Ctrl+D` in `FloatingCommandPrompt` and holds/guards exited child shells in `RawPtyPassthrough` on the last/root pane with an interactive Borland/3270 guard (`[EXIT GUARD: (r)espawn shell, (d)etach client, (q)uit client, (K)ill session, (Esc) cancel]`) so "one-too-many `exit`s" never accidentally terminates the final or root session (`Phase 30`).
- [ ] **SAFE-02**: Explicit Bilterm exit semantics (`:quit!`, `:detach`, `:mcp shutdown --confirm`, and confirmed `Ctrl+Q` modal when active sessions/subtrees exist), separating client window closure/detachment from session or daemon termination (`Phase 30`).

### Universal Color Schemes (`iterm2-color-schemes`) & Typography Profiles (`Phase 31`)

- [ ] **THM-01**: Native zero-lock-in compatibility with [`mbadolato/iterm2-color-schemes`](https://github.com/mbadolato/iterm2-color-schemes) (`.itermcolors` Apple XML plist parser extracting ANSI 0–15, Foreground, Background, Bold, Cursor, Cursor Text, Selection, Selected Text, Badge, and Link colors) alongside open TOML/YAML/JSON theme importers (Alacritty, WezTerm, Ghostty, Base16/Base24, and Bilterm native `[theme.custom]`), automatically synthesizing cohesive Borland Turbo Vision borders, drop shadows, floating prompt, and 3270 OIA status bar palettes (`Phase 31`).
- [ ] **THM-02**: Live theme & font profile management (`:theme import <file_or_dir>`, `:theme <name>`, `Ctrl+P` Fuzzy Palette preview, auto-discovery from `~/.config/bilterm/themes/` and `~/.config/iterm2/colors/`) allowing themes to pair 24-bit color schemes with per-session or per-pane font family, size, and CRT shader preferences (`Phase 31`).

### Persistent `herdr`-Style Background Daemon, Session Trees, Crash Recovery & TRON `MCP` Root Console (`Phases 32–34`)

- [ ] **DAEM-01**: Persistent `herdr`-style background multiplexer daemon (`bilterm daemon` / auto-spawned background server over `0700`/`0600` Unix domain socket) hosting all PTYs, `VtWorkerHandle` state machines, scrollback buffers, and session trees independently of any UI client process (`Phase 32`).
- [ ] **DAEM-02**: Multi-client attach, detach, disconnect, and reconnect at will (`bilterm attach [session]`, `bilterm detach`, `bilterm ls`, and seamless `Bilterm.app` / `bilterm --gui` + TUI simultaneous multi-seat or independent-session connections) (`Phase 32`).
- [ ] **TREE-01**: Independent, Rooted, and Hierarchical Tree/Subtree session model allowing sessions to exist as independent workspaces, rooted daemon sessions, or nested parent/child session trees & subtrees (`:session tree`, `:session branch <parent>/<child>`, `:session graft <src> <dst>`, collapsible tree nodes in the `Herdr` Drawer) (`Phase 33`).
- [ ] **TREE-02**: Subtree-scoped operations (subtree broadcast input, subtree search, subtree `.cast` recording, and subtree status rollup badges in the `Herdr` Drawer and `MCP` root console) (`Phase 33`).
- [ ] **PERS-01**: Continuous crash-safe atomic session layout & state journaling (`~/.local/state/bilterm/journal/`) persisting session trees, H/V BSP split ratios, Z-order stack coordinates, floating prompt geometry/mode, per-pane working directories (`OSC 7` / OS CWD probe), command history, and scrollback tail (`Phase 33`).
- [ ] **PERS-02**: Automatic layout and session tree restoration after crash, system reboot, intentional exit/restart, or new client attachment (`herdr`-style session resurrection) (`Phase 33`).
- [ ] **MCP-01**: Dedicated Root Terminal interfacing to the overall background daemon — the **Master Control Program (`MCP`)** (classic TRON homage; accessible via `bilterm --mcp-console`, `:mcp`, or `◈ ROOT [MCP]` in the `Herdr` Drawer) that never kills the daemon when closed (`Phase 34`).
- [ ] **MCP-02**: TRON-inspired `MCP` control-plane commands and live system grid monitor (`mcp status`, `mcp tree`, `mcp attach`, `mcp spawn`, `mcp graft`, `mcp broadcast`, `mcp freeze`/`thaw`, `mcp derez <session|pane>`, `mcp checkpoint`, `mcp shutdown --confirm`) with optional TRON Red/Cyan/Gold grid theme (`Phase 34`).

## UI Modernization (Phases 43-48, per `spec/`)

- [x] **UIM-00**: Read-only architecture audit; `ARCH-R04` relaxed to soft ~800–1000 lines (Phase 43).
- [x] **UIM-01**: Visual design proposal with working previews, user-approved (Phase 44).
- [ ] **UIM-02**: Design tokens, materials, 8 theme profiles, `[appearance]` config, backward compatible (Phase 45).
- [ ] **UIM-03**: Display modes (Standard/Minimal/Zen), workspace navigator, pane chrome (Phase 46).
- [ ] **UIM-04**: Drawers, panels, palette, context menus, live-preview Appearance Settings (Phase 47).
- [ ] **UIM-05**: Regression, performance, accessibility, polish, release (Phase 48).

## Milestone v4.0 — Multi-window & cross-host (Phases 72–79)

### Cross-Host Control & Orchestration (`SOS`)

- [x] **SOS-01**: `--on NAME|@tag` on `ctl`, `agent`, `pane` and `say` runs the command on the chosen host(s), with clear errors for unknown hosts and empty tags.
- [x] **SOS-02**: RPC and MCP accept an `on` param under the existing write gate.
- [x] **SOS-03**: Cross-host calls can be asynchronous: `hosts.call` returns a bounded ticket that `hosts.result` polls.
- [x] **SOS-04**: A tag fan-out collects one result per host; partial failure is a first-class result.
- [x] **SOS-05**: Selectors accept a host part (`monster:w1:p2`, `@gpu`).
- [ ] **SOS-06**: Playbook and `:swarm` nodes can name a `host:` for the agent and worktree.
- [ ] **SOS-07**: A prompt can be broadcast to a tag, agent states awaited across hosts and verdicts aggregated.
- [ ] **SOS-08**: Link heartbeats upgrade to a remote event subscription.
- [ ] **SOS-09**: Links can be nested, depth-limited and loop-detected by host id.
- [ ] **SOS-10**: A remote pane can be opened inside the local UI by attach-through.

### Safe Link & Path Opening (`LINK`, Phase 72.1)

- [x] **LINK-01**: Launchable or special files are never handed to the system opener from any surface (including `file://` URLs), refusals name the rule, and `file://host/...` opens only for an empty, `localhost` or local host.
- [x] **LINK-02**: Right click on an existing local path or directory (absolute, `~/`, cwd-relative, `:LINE[:COL]`) shows a link menu whose default opens an editor or pager pane; `:link-menu` / `:open-path` and the API reach the same actions.
- [ ] **LINK-03**: Hints mode opens links from the keyboard (label = menu, `Shift`+label = copy, `Tab` = insert mode) and works on the Linux text console.
- [ ] **LINK-04**: `OSC 8` hyperlink cells are tracked so link text is clickable and labelled, with the real URI shown before anything opens.
- [ ] **LINK-05**: Paths from remote panes are copied or opened in a new pane on the same remote, never locally; `--remote` thin clients are not offered App/Reveal.

### Stable Drawer & Guarded Session Moves (`STAB`, Phase 72.2)

- [ ] **STAB-01**: The navigator drawer keeps its scroll position: a click on a visible row moves no row, and the view scrolls only by wheel or page keys or by the minimum needed to show a newly selected row.
- [ ] **STAB-02**: A drawer press becomes a drag only after 2 or more cells of movement; the dragged window and the drop target are tracked by identity and resolved at the release position.
- [ ] **STAB-03**: Dropping a window on another session (drawer drag or window-grip drag) asks for confirmation; reordering inside a session stays immediate.
- [ ] **STAB-04**: The move-to-session picker opens with no session selected and works for a parked session's window.
- [ ] **STAB-05**: Undo of a cross-session move returns the same live program; nothing is respawned or killed.

### Multi-OS-Window Detach & Gather (`MOW`)

- [ ] **MOW-01**: Detach/gather state is a private registry driven by `Action::WindowHost` behind a `WindowHostBackend` trait, testable headless, with full surface parity and no UI mode.
- [ ] **MOW-02**: Spawn tickets are single-use, short-lived, `0600` and absent from argv and logs; wire additions keep existing golden vectors; a detached-window cap is enforced.
- [ ] **MOW-03**: Where native windows are unavailable (terminal UI, Windows before M4), detach falls back to an in-window float or view and gather re-docks it.
- [ ] **MOW-04**: The in-process GUI starts a scoped-only attach listener at the first pop-out.
- [ ] **MOW-05**: A user can pop a session into its own native window and gather it by session, window id or all.
- [ ] **MOW-06**: Pop-out, gather, child close, child crash and host shutdown never kill, respawn or signal a PTY; a detached child never reconnects.
- [ ] **MOW-07**: A thin GUI on a session host opens the child on its own machine, gated on a recent local gesture.
- [ ] **MOW-08**: `daemon restart --live` gathers all detached windows first.
- [ ] **MOW-09**: A user can tear one pane into its own window; gather restores its remembered slot, and a sole pane leaves a placeholder.
- [ ] **MOW-10**: A torn-out pane has exactly one PTY size owner, its detached window.
- [ ] **MOW-11**: A detached window can be torn off and raised from titlebar, key, command and API, with a fail-closed scope for its input.
- [ ] **MOW-12**: The Drawer can pop out into its own fully interactive, scope-isolated window.
- [ ] **MOW-13**: Gather panels returns the Drawer to the primary window.
- [ ] **MOW-14**: A pane can be torn off by dragging it past the window edge.
- [ ] **MOW-15**: Detached windows remember their bounds and render pixel scenes.
- [ ] **MOW-16**: Windows has native multi-window through a named-pipe thin transport.

## Backlog Requirements (Phases 999.x, unscheduled)

### 3D Session Explorer Finish (3X3-3X5) (999.1)

- [ ] **XPL-03**: 3D explorer viewer with an accessible DOM tree as the primary interface (3X3).
- [ ] **XPL-04**: Software WebGL with live test and click-to-focus, explorer window only (3X4).
- [ ] **XPL-05**: Explorer polish: reduced motion, flat mode, filter, theme sync, budgets, guide (3X5).

### Browser Window BW3-BW5 (999.2)

- [ ] **BW-03**: A window can be pinned to a region edge of its session.
- [ ] **BW-04**: A window can be pinned above all sessions and persisted.
- [ ] **BW-05**: Browser windows behave correctly on Windows and macOS.

### Agent Groups & Teams Core (OG1-OG5) (999.3)

- [ ] **OG-01**: Agent groups can be listed, shown and resolved from selectors, with caps and stale reasons.
- [ ] **OG-02**: Groups can be edited on every surface and persist across restarts.
- [ ] **OG-03**: Groups roll up member status and filter agent events.
- [ ] **OG-04**: Teams have exactly one lead and worker, reviewer and observer roles.
- [ ] **OG-05**: Fan-out to a group is planned, confirmed and audited with per-target refusals.

### Groups UI & Visualizer (OG6, AV1-AV6) (999.4)

- [ ] **OG-06**: Groups appear in the drawer and support mouse and key operations.
- [ ] **AV-01**: The GROUPS window shows the group tree from the group store.
- [ ] **AV-02**: It shows live rollup badges and a graph mode.
- [ ] **AV-03**: Groups can be organised by key, menu and drag.
- [ ] **AV-04**: Fan-out from the visualizer always passes a confirm modal.
- [ ] **AV-05**: Team roles and charter are shown and editable.
- [ ] **AV-06**: The domain ontology can be browsed read-only.

### Groups Export, Bridge Targets & Cross-Daemon (OG7-OG9) (999.5)

- [ ] **OG-07**: Groups export as json, jsonld, ttl and cypher.
- [ ] **OG-08**: The chat bridge can target groups with confirmation, off by default.
- [ ] **OG-09**: Grouping sessions can span daemons.

### Chat Bridge CB2-CB5 (999.6)

- [ ] **CB-02**: Alerts reach Discord and Slack, with a persisted reply map.
- [ ] **CB-03**: Discord replies and verbs reach the right agent pane.
- [ ] **CB-04**: Slack Socket Mode inbound matches Discord behaviour.
- [ ] **CB-05**: Bridge audit, status, setup docs and service units are complete.

### Quick Terminal Host Behaviour (QT4) (999.7)

- [ ] **QT-04**: Quick terminals spawn lazily on hosts, refuse read-only toggles and survive live restart on Unix.

### Minimize Tray TR3-TR4 (999.8)

- [ ] **TR-03**: Above-layer windows can be minimized to a workspace tray.
- [ ] **TR-04**: A tray item can be dragged onto a session row (optional).

### Cross-Host Window Move (DW3, deferred) (999.9)

- [ ] **DW-03**: A window can be moved to another host without restarting its program (Unix).

### Multi-Session Window Links (L0-L4) (999.10)

- [ ] **LNK-00**: Pane ids are process-wide with a permanent saved uid.
- [ ] **LNK-01**: A window can be linked into more than one session and keeps one program.
- [ ] **LNK-02**: Links persist, transfer and undo (format v3).
- [ ] **LNK-03**: Deleting or killing a home session re-homes linked windows.
- [ ] **LNK-04**: Move/Link has picker, command, RPC and MCP parity.

### Workspace Export/Import (E1-E5) (999.11)

- [ ] **WSX-01**: Git remotes are recorded per session without running git.
- [ ] **WSX-02**: A workspace exports as a `share` (default) or `backup` bundle with no planted secrets in `share`.
- [ ] **WSX-03**: Import treats bundles as untrusted, with dry run and parked commands.
- [ ] **WSX-04**: A new workstation reaches a working layout from one bundle.
- [ ] **WSX-05**: Scheduled or encrypted backup (separate decision).

## Out of Scope

Explicitly excluded. Documented to prevent scope creep.

| Feature | Reason |
|---------|--------|
| Custom GPU/OpenGL/WGPU windowing rasterizer | Breaks SSH, nested `tmux` portability, and lightweight TUI deployment; `Ratatui` + `Crossterm` runs inside any host terminal everywhere. |
| Sixel / Kitty pixel-image clipping across overlapping z-stacked panes | Character-cell overlays cannot cleanly clip half of a hardware Sixel bitmap across overlapping z-order layers in v1. |
| Mandatory cloud account or AI telemetry | Bilterm is a local-first, zero-latency systems tool. |

## Traceability

Which phases cover which requirements. Updated during roadmap creation.

| Requirement | Phase | Status |
|-------------|-------|--------|
| PTY-01 | Phase 1 | Complete |
| PTY-02 | Phase 1 | Complete |
| PTY-03 | Phase 1 | Complete |
| PTY-04 | Phase 2 | Complete |
| PANE-01 | Phase 1 | Complete |
| PANE-02 | Phase 2 | Complete |
| PANE-03 | Phase 2 | Complete |
| PANE-04 | Phase 2 | Complete |
| PANE-05 | Phase 2 | Complete |
| WM-01 | Phase 3 | Complete |
| WM-02 | Phase 3 | Complete |
| WM-03 | Phase 3 | Complete |
| WM-04 | Phase 3 | Complete |
| WM-05 | Phase 3 | Complete |
| UI-01 | Phase 4 | Complete |
| UI-02 | Phase 4 | Complete |
| UI-03 | Phase 4 | Complete |
| UI-04 | Phase 4 | Complete |
| UI-05 | Phase 4 | Complete |
| CFG-01 | Phase 4 | Complete |
| TMUX-01 | Phase 5 | Complete |
| TMUX-02 | Phase 5 | Complete |
| PLAT-01 | Phase 5 | Complete |
| QUAL-01 | Phase 5 | Complete |
| QUAL-02 | Phase 5 | Complete |
| QUAL-03 | Phase 5 | Complete |
| SEC-R01 | Phase 19 | Complete |
| SEC-R02 | Phase 19 | Complete |
| SEC-R03 | Phase 19 | Complete |
| SEC-R04 | Phase 19 | Complete |
| ARCH-R01 | Phase 22 | Complete |
| ARCH-R02 | Phase 21 | Complete |
| ARCH-R03 | Phase 23 | Complete |
| ARCH-R04 | Phase 20 | Complete |
| ARCH-R05 | Phase 23 | Complete |
| REC-02 | Phase 22 | Complete |
| DRW-01 | Phase 24 | Complete |
| DRW-02 | Phase 24 | Complete |
| FONT-01 | Phase 25 | Complete |
| TEK-01 | Phase 26 | Complete |
| CANV-01 | Phase 26 | Complete |
| CANV-02 | Phase 27 | Complete |
| SSH-GFX-01 | Phase 27 | Complete |
| CLI-GFX-01 | Phase 27 | Complete |
| SCRL-01 | Phase 29 | Complete |
| SCRL-02 | Phase 29 | Complete |
| SAFE-01 | Phase 30 | Planned |
| SAFE-02 | Phase 30 | Planned |
| THM-01 | Phase 31 | Planned |
| THM-02 | Phase 31 | Planned |
| DAEM-01 | Phase 32 | Planned |
| DAEM-02 | Phase 32 | Planned |
| TREE-01 | Phase 33 | Planned |
| TREE-02 | Phase 33 | Planned |
| PERS-01 | Phase 33 | Planned |
| PERS-02 | Phase 33 | Planned |
| MCP-01 | Phase 34 | Planned |
| MCP-02 | Phase 34 | Planned |

## Milestone v2.9 — Agent Fleet (Phases 50–52)

- [x] **FLT-01**: The slide-out drawer offers a Navigator left sidebar (`[drawer] style = "navigator"`): workspace > session > pane tree, per-pane agent-state dots (working / blocked / idle / done / errored), attention counts and jump-to-next-blocked, keyboard- and mouse-driven, Legacy output unchanged when not selected.
- [x] **FLT-02**: Agent traffic is observable: a bounded, redacted traffic bus, an `:agents zoom` window with a deterministic node/edge graph, and a read-only snoop view (compose line disabled until Phase 52).
- [x] **FLT-03**: The agents graph and sidebar state icons render as GUI vector graphics (no new dependency), with TUI braille fallback.
- [ ] **UNI-R01**: Surface uniformity rule (AGENTS.md convention 6): every capability has a mouse path, a key sequence working in GUI and TUI, and colon/palette/RPC/MCP commands, proven by parity tests. Applies to all phases from 50.1 on.
- [x] **FND-R01**: A read-only registry exposes agents, local/SSH/tmux sessions and per-session command history with stable ids.
- [x] **FND-R02**: `:find agent|session|history <text>` give ranked, selectable results that jump to the match.
- [x] **FND-R03**: SSH and tmux sessions are registered and searchable; capture gaps are documented.
- [x] **FND-R04**: `find.*` RPC/MCP, palette, completion, docs; bounded and redacted history.
- [x] **UIT-01**: `:agents demo stop` closes the demo's panes and clears its `[demo]` traffic events.
- [x] **UIT-02**: Every colon-command verb is reachable from the command palette (or listed as deliberately excluded), enforced by a test.
- [x] **UIT-03**: `:agents list` opens a floating, pinnable, key/mouse/verb-driven window listing only agents.
- [x] **UIT-04**: The window-tiling function includes the agents-list window.
- [x] **PST-01**: `:ssh-tmux` runs real ssh -tt + tmux -CC new -A with keepalive and honest status.
- [x] **PST-02**: tmux bridge hardened with reconnect/backoff and hydrate.
- [x] **PST-03**: exited remote panes held with banner; no fake remote badge on restore.
- [x] **PST-04**: keepalive/ControlPersist, tracing, headless tests.
- [x] **WIN-01**: First-class `FONTS` Window (`src/wm/fonts_window.rs`, `src/ui/fonts_window_ui.rs`, `src/input/fonts_window.rs`, `src/input/fonts_window_keys.rs`, `Action::FontsWindow(FontsWindowOp)`). Opened by `:fonts [verb]`, `:font list`, `:font presets`, `:font scan [dir]`, and menubar `View -> Fonts Window`. Supports `[•]` Pin (unpinned = `Enter` applies font and dismisses; pinned = stays open for live A/B comparison across presets & custom fonts), `[□]` Dock, `[×]` Close, `+`/`-` point-size step, `[`/`]` scale step, `a` apply to all panes, `s` rescan custom fonts dir, drag/resize.
- [x] **WIN-02**: First-class Pinnable `COMMAND PALETTE` Window (`src/wm/command_window.rs`, `src/ui/command_window_ui.rs`, `src/input/command_window.rs`, `src/input/command_window_keys.rs`, `Action::CommandWindow(CommandWindowOp)`). Opened by `:commands [verb]`, `:palette [verb]`, or pinning `Ctrl+P` (`Alt+P` / `*` in `Modal::Palette`). Supports unpinned one-shot execution (dismisses on `Enter`/`Esc`) and pinned workbench mode (`[•]` Pin keeps it open, executes commands repeatedly, and records command + output status in a scrollable `OUTPUT / HISTORY` pane at the bottom of the window).
- [x] **WIN-03**: First-class `SCRIPT STUDIO` Window (`src/wm/script_studio.rs`, `src/ui/script_studio_ui.rs`, `src/input/script_studio.rs`, `src/input/script_studio_keys.rs`, `Action::ScriptStudio(ScriptStudioOp)`). Opened by `:script [verb]` or `:studio [verb]`. Multi-line `:colon` & shell script editor + `[▶ Run (F5)]`, `[⏭ Step (F10)]` single-step debugger with program counter `▶`, `[↺ Reset]`, `[● Rec (Ctrl+R)]` live action recorder, `[✎ Edit (i)]`, `[💾 Save]` / `[📂 Load]` (`~/.config/bilterm/scripts/*.bt` via `secure_fs`), and live `RUN LOG` pane.
- [x] **AGT-01**: Agents running in panes/sessions can be addressed by stable names and exchange structured messages through a per-recipient mailbox (`agent.send`, `agent.inbox`, `agent.ack`, `agent.list`) over RPC, HTTP, MCP and `bilterm ctl`.
- [x] **AGT-02**: Messages can be delivered as mailbox entries, as a one-line "nudge" typed only into an idle/waiting pane, or as a `0600` file whose path is nudged; senders can wait for a reply with a timeout.
- [x] **AGT-03**: Coordination: subtree broadcast, `agent.message`/`agent.state` events on `/events`, unread badges in the sidebar, `:agent` commands, and a documented coordinator pattern; gated off by default with rate limits, a queue cap, a loop guard and logging.


## Daemon (Phase 55)

- [x] **DAEM-05**: Singleton daemon auto-dispatched under an exclusive lock.
- [x] **DAEM-06**: Opt-in named multi-daemon mode with isolated sockets and locks.
- [x] **DAEM-07**: Daemons discover each other; `daemon.list` RPC/MCP and `:daemon` verbs.
- [x] **DAEM-08**: Safe lifecycle: graceful stop, crash cleanup, version mismatch, no cross-daemon leakage.

## Drawer Window Peek & Live Preview Pane (Phase 56) — COMPLETE (`80994fb`, `PASS 129/129`, `GOLDENS OK 11`, PR #31)

- [x] **DRW-PEEK-01**: Transient non-destructive floating preview pane when scrolling or highlighting rows in the Classic or Navigator drawer, displaying live `CompositePane` output or saved-session snapshot.
- [x] **DRW-PEEK-02**: Keyboard navigation (`j`/`k`, `Up`/`Down`, `PageUp`/`PageDown`) and mouse wheel scrolling in drawer update preview; `Enter` commits focus/switch; `Esc` or clicking away dismisses peek.
- [x] **DRW-PEEK-03**: Surface uniformity (`UNI-R01`), configuration toggles (`[drawer] peek_preview = true`, delay, dimensions), and zero-`SIGWINCH` compositing across live, minimized, stacked, and background session panes.

## Smart Clipboard Paste Fix & Multi-Session Clipboard Viewer Window (Phase 57) — COMPLETE (`2f069bf`, `PASS 129/129`, `GOLDENS OK 11`, PR #31)

- [x] **CLIP-01**: Smart MIME-aware clipboard paste in `RawPtyPassthrough` / `ALT_SCREEN` mode wrapping text in `DECSET 2004` bracketed paste and passing media through, fixing `"No image or video found in clipboard"` in Herdr/Claude Code; `Shift+RightClick` pastes text over SGR mouse tracking; inbound `OSC 52` updates system clipboard and registry.
- [x] **CLIP-02**: Multi-session, multi-window tagged `ClipboardRegistry` capturing copy/cut/yank/kill/OSC-52/OS-sync events with secret redaction (`SEC-R01..04`).
- [x] **CLIP-03**: First-class floating, pinnable, dockable `CLIPBOARD` viewer window filterable by session, window, pin state, media, and fuzzy query.
- [x] **CLIP-04**: Full surface uniformity (`UNI-R01`) across Mouse, Keyboard (`Ctrl+Alt+V` / Leader `;`), `:clipboard` colon commands, palette, top menu, JSON-RPC, and MCP.

## Local AI Speech-to-Text Module (Phase 58)

- [x] **STT-01**: Pluggable Local AI STT backends: OpenAI-compatible `POST /v1/audio/transcriptions` (`whisper.cpp`, `speaches`, `LocalAI`, `vLLM`, `LM Studio`), Ollama multimodal/audio, and local CLI subprocess.
- [x] **STT-02**: Two-tier zero-bloat cross-platform audio capture (subprocess pipe default, opt-in `cpal` feature) with push-to-talk, VAD, and OIA `[🎙 REC]` status bar telemetry.
- [x] **STT-03**: Isolated subsystem seam (`src/stt/`), prompt buffer staging, voice-to-shell translation hook, security confinement (`SEC-R01..04`), and surface parity (`UNI-R01`).

## GUI Chrome Engine Web Browser Canvas & 60fps Video Player Canvas (Phase 59)

- [x] **WEB-01**: Embedded Chromium engine web browser canvas via CDP Screencast frame-sink (and optional CEF off-screen renderer) rendering 60fps RGBA frames into composite pane canvases under private profile isolation (`0700`).
  - Note: Phase 59 shipped a placeholder (Chrome was launched with no debugging channel and every call went to the synthetic engine). The real CDP engine (DevTools pipe, screencast frames decoded off the UI thread, per-launch `0700` profile, process-group cleanup) landed with `feat/browser-real-cdp`. No CEF renderer exists. Frame rate is whatever the screencast delivers, not a fixed 60fps.
- [x] **WEB-02**: Full interactive browser navigation (URL bar, mouse clicks/scrolls, keyboard input forwarded via CDP, history back/forward/reload, zoom, TUI sub-cell fallback).
  - Note: real as of `feat/browser-real-cdp`: keys, paste, mouse, wheel, resize and zoom reach the page; history comes from `Page.getNavigationHistory`. The TUI view is a half-block preview (no kitty/sixel output yet); tabs, find-in-page, link hints and the agent surface (`browser.text|screenshot|click|type|eval`) are not built.
- [x] **VID-01**: Embedded 60fps RGBA hardware-accelerated video player canvas powered by `ffmpeg` pipe / libavcodec with monotonic audio sync.
- [x] **VID-02**: On-screen transport controls (play/pause, seek, volume, loop, speed), Borland/OIA status bar integration, TUI sub-cell fallback (Kitty/Sixel/HalfBlock), and surface parity (`UNI-R01`).

## Multi-Surface Web Frontend Backend & `@agent-manager/protocol` Bridge (Phase 60)

- [x] **WEB-FE-01**: RFC 6455 WebSocket `GET /ws` server implementing `@agent-manager/protocol` v1 (`hello`/`hello_ack`, `agent:init_list`, `agent:output` delta streaming with `seq`/`resumeFrom`, `agent:input`/`resize`/`create`/`kill`/`update`/`broadcast`/`history`/`approve`).
- [x] **WEB-FE-02**: Atomic `workspace.view_model` RPC & REST endpoints (`GET /agents`, `GET /agents/:id`, `GET /logs/:id`, `POST /search`, `GET /tokens.css` exporting Phase 45 `DesignTokens` as CSS custom properties).
- [x] **WEB-FE-03**: Multi-client `ClientViewState` registry (`src/api/client_view.rs`) decoupling Web client viewport, focus, scrollback offset, and overlays from local TUI/GUI `WindowManager` state.
- [x] **WEB-FE-04**: `SEC-R01`-confined static SPA serving (`--web-dir` for `agent-manager-fe/dist` with SPA `index.html` fallback), opt-in `--cors-origin` for local Vite dev servers, and full `UNI-R01` surface parity (`:web` command, RPC `workspace.view_model`, MCP `bilterm_web_surface`).

## Window & Drawer Regression Fixes (Phase 61)

- [x] **FIX-01**: In Classic (legacy) drawer mode, `:drawer rows 2` renders two-line rows again (regression from ~2026-11-05), and the current row-lines setting is discoverable/toggleable from the drawer itself.
- [x] **FIX-02**: Menu `Window -> Zoom` toggles zoom correctly; while zoomed, mouse and key input route only to the zoomed pane and never fall through to panes/windows beneath.
- [x] **FIX-03**: Switching or toggling between stacked windows preserves each window/pane's prompt type, input mode, and current UI state (no cross-window state leakage or reset).

## Copy Mode Ergonomics & Nested-TUI Copy Fix (Phase 62)

- [x] **COPY-01**: Copying text from panes running nested TUIs with alt-screen + mouse tracking (e.g. `herdr`, Claude Code) works reliably via mouse (modifier override) and keyboard copy mode.
- [x] **COPY-02**: Copy mode is easy to discover and use: one-key entry/exit, on-screen key hints, arrow/vi/emacs selection, word/line/block modes, search, copy-on-release, and visual confirmation.

## Keyboard-First Navigation & Cross-OS Hotkey Harmonization (Phase 63)

- [x] **KEY-01**: Pure-keyboard navigation of windows, panes, drawers, and menus in both TUI and GUI without typing long colon commands (modal window mode + leader key with which-key hints).
- [x] **KEY-02**: Per-OS default keymap profiles (macOS, Windows, Linux) with a platform-aware modifier abstraction, platform-correct menu accelerator labels, and load-time conflict detection against OS/desktop, shell, editor, and nested-multiplexer bindings.
- [x] **KEY-03**: `Window -> Stack windows` (currently `Alt+M`, which conflicts with macOS Option-compose) and other conflicting defaults are rebound to harmonized, conflict-free bindings that work uniformly on all target OSes.

## First-Class Terminal Traffic Monitor (Phase 64)

- [x] **TRAF-01**: Zero-cost-when-disabled instrumentation seam at every terminal byte boundary (PTY, SSH, RPC/MCP/WebSocket clients, OSC/clipboard) feeding a `traffic` metrics layer placed correctly in the layer DAG.
- [x] **TRAF-02**: Bounded-memory traffic aggregation by connection (local vs each remote), session, window, pane, and direction with rolling rates, totals, and peaks.
- [x] **TRAF-03**: TRAFFIC monitor utility window (TUI + GUI) with group-by, sort, filter, and sparklines, plus optional OIA rate indicator.
- [x] **TRAF-04**: Full `UNI-R01` surface parity (`:traffic`, palette, menu, RPC `traffic.*`, MCP `bilterm_traffic`) with synthetic-traffic headless test fixtures and a perf budget.

## Architectural Guardrails & Type-Safe Domain Hardening (Phase 65)

- [x] **GUARD-01**: `SignalablePid` newtype strictly rejects `PID 0`, negative values, `PID 1`, and values exceeding `i32::MAX`; all internal process signaling and liveness probes (`libc::kill`) require `SignalablePid`.
- [x] **GUARD-02**: Remote pane transport decoupling via explicit `PaneTransport` enum (`Local`, `Remote`, `None`) separating local PTY from remote bridge, eliminating ambiguous boolean tap flags in `CompositePane`.
- [x] **GUARD-03**: Focus isolation in `src/input/mouse.rs`: clicking an inactive or unfocused window/pane is consumed strictly as a focus-and-raise event, preventing click bleed-through to child terminal applications or selection handlers.

## Live Foreground Agent Control Plane & Swarm Orchestration — Beyond Herdr (Milestone v3.3.0, Phases 66–71)

- [x] **LIVE-01**: Always-on foreground RPC socket (`0600`) served by both `App::run` (TUI) and `run_native_gui_window` (GUI), dispatching through `Action`/`WindowManager::apply`.
- [x] **LIVE-02**: Child PTY env injection (`BILTERM_SOCKET`, `BILTERM_INSTANCE_PID`, `BILTERM_WORKSPACE_ID`, `BILTERM_PANE_ID`) with automatic `from_pane` attribution on RPC calls from children.
- [x] **LIVE-03**: Multi-instance socket registry (`/run/user/<uid>/bilterm/instances/<pid>.sock`) validated via `SignalablePid`, with `--instance <pid|all>` federation.
- [x] **LIVE-04**: OIA `[RPC:LIVE]` indicator and `:rpc status|start|stop|clients` with `UNI-R01` parity.
- [x] **HERDR-01**: Hierarchical `w<N>:p<M>` and semantic (`@claude`, `@agy`, `@idle`, `@working`, `@blocked`) pane selectors.
- [x] **HERDR-02**: First-class CLI subcommands `bilterm agent list|prompt|wait|approve|interrupt|last-turn`, `pane list|read|split|focus|zoom|send`, `workspace list|select|new|rename`.
- [x] **HERDR-03**: Smart prompt injection engine auto-detecting shell `FloatingPrompt` vs raw TUI (`DECSET 2004` bracketed paste + submit chord).
- [x] **HERDR-04**: Zero-polling server-side blocking `agent.wait` waking on exact state transitions (`working->idle|blocked|done`, `OSC 133;D`).
- [x] **BEYOND-01**: Structured turn delta `agent.last_turn` (prompt, stripped markdown response, fenced `code_blocks`, `files_touched`, `duration_ms`, exit status).
- [x] **BEYOND-02**: Permission & confirmation gate interceptor with blocked-reason classifier and one-click `[Approve]`/`[Deny]` in Drawer Peek, `:agents list`, GUI toast, `bilterm agent approve`, and MCP.
- [x] **BEYOND-03**: Per-pane FIFO prompt queue (`:agent queue`, `bilterm agent prompt --queue`) auto-dispatching on `Working->Idle`.
- [x] **BEYOND-04**: Cross-agent shared context bus & scratchpad (`bilterm context set|get|watch|list`, `:context`, `bilterm://context/<key>`).
- [x] **SWARM-01**: Atomic git-worktree agent spawner (`:agent spawn`, `bilterm agent spawn --worktree <slug> --agent claude '<prompt>'`).
- [x] **SWARM-02**: Declarative DAG wave orchestrator (`:swarm run <plan.toml>`, `bilterm swarm run`) with `depends_on`, `worktree`, `prompt`, `verify_cmd`.
- [x] **SWARM-03**: Worktree diff inspector & one-key merge (`:swarm review`, `bilterm swarm status|diff|merge|clean`).
- [x] **SWARM-04**: Autonomous self-healing verification retry loop (`max_retries`, failing `verify_cmd` output fed back to the agent pane).
- [x] **HUD-01**: Agent Mission Control HUD (`:agents hud`, `Leader A`) with live mini viewports, velocity sparklines, queue depth, traffic arcs, and one-click `[Approve]`/`[Prompt]`/`[Diff]`/`[Zoom]`.
- [x] **HUD-02**: Per-turn time-travel scrubber (`:agent replay <pane>`).
- [x] **HUD-03**: Autonomous stall/loop watchdog (`[agents.watchdog]`) with alerting.
- [x] **HUD-04**: Full `UNI-R01` surface parity verified by `tests/phase70_agent_swarm_parity.rs`.
- [x] **COORD-01**: Canonical 5-level addressing hierarchy: Daemon (D) -> Workspace (W) -> Session (S) -> Window (Y) -> Pane (P; optional sub-pane / tmux `%id` / Herdr `w12:p6`).
- [x] **COORD-02**: Universal coordinate parser & resolver accepting `D:(W,S,Y,P)`, `(W,S,Y,P)`, `(W,S,Y)`, `(Wksp: W, Sess: S, Win: Y, Pane: P)`, colon paths `d0:w1:s1:y2:p1`, and Herdr `w12:p6` across CLI, RPC, MCP, and `:colon`.
- [x] **COORD-03**: Right-aligned window title-bar coordinate badge: `(Wksp: W, Sess: S, Win: Y, Pane: P)` (Verbose), `(W,S,Y,P)`/`(W,S,Y)` (Compact), or `(D:(W,S,Y,P))` (DaemonTuple), right of existing bar info, without breaking classic golden snapshots.
- [x] **COORD-04**: `:coords [verbose|compact|daemon|off|locate <coord>|copy]`, Command Palette, Menu Bar, RPC `coords.resolve`/`coords.format`, and MCP `bilterm_coords_resolve` (`UNI-R01`).

## Milestone v2.10 — Session Management & Packing Viewer (Phases 53–54)

- [x] **SES-01**: A window can be moved to another session (including nested) by key sequence, `:` command and Navigator right-click menu, without disturbing its panes' PTYs, scrollback or running commands.
- [x] **SES-02**: Sessions and windows can be renamed by right-click, key sequence and `:` command, with sanitised, deterministic duplicate handling.
- [x] **SES-03**: Windows in a session can be multi-selected and acted on in bulk (move, close, rename-prefix, tile, pin) by key, `:` command and menu; bulk close honours the exit guard.
- [x] **SES-04**: Move, rename and bulk actions are undo-safe single units and persist across session save/restore and daemon re-attach.
- [x] **SES-05**: All session/window management actions lower to `Action` via `WindowManager::apply`, are reachable via RPC/MCP/`bilterm ctl` with existing gating, and have key/mouse/colon parity tests.
- [x] **VIEW-01**: A deterministic treemap-style layout packs several sessions as rectangular containers, each with its windows packed inside, scaled to the available area.
- [x] **VIEW-02**: The packing is shown in a non-modal window in text mode (braille/box) and as GUI vector graphics, reusing Phase 50 rendering with no new dependency.
- [x] **VIEW-03**: Windows can be dragged between sessions in the viewer and in the Navigator tree by mouse (TUI and GUI), lowering to Phase 53's move action.
- [x] **VIEW-04**: Every drag gesture has a keyboard equivalent and a `:` command, with parity tests and keymap drift tests.

| Requirement | Phase | Status |
|-------------|-------|--------|
| FLT-01 | Phase 50 | Complete |
| FLT-02 | Phase 50 | Complete |
| FLT-03 | Phase 50 | Complete |
| UNI-R01 | Phases 50.1+ (cross-cutting) | In progress (50.1, 51, 55 parity matrices delivered) |
| FND-R01 | Phase 50.1 | Complete |
| FND-R02 | Phase 50.1 | Complete |
| FND-R03 | Phase 50.1 | Complete |
| FND-R04 | Phase 50.1 | Complete |
| UIT-01 | Phase 51 | Complete |
| UIT-02 | Phase 51 | Complete |
| UIT-03 | Phase 51 | Complete |
| UIT-04 | Phase 51 | Complete |
| PST-01 | Phase 51.1 | Complete |
| PST-02 | Phase 51.1 | Complete |
| PST-03 | Phase 51.1 | Complete |
| PST-04 | Phase 51.1 | Complete |
| WIN-01 | Phase 51.2 | Complete |
| WIN-02 | Phase 51.2 | Complete |
| WIN-03 | Phase 51.2 | Complete |
| AGT-01 | Phase 52 | Complete |
| AGT-02 | Phase 52 | Complete |
| AGT-03 | Phase 52 | Complete |
| SES-01 | Phase 53 | Complete |
| SES-02 | Phase 53 | Complete |
| SES-03 | Phase 53 | Complete |
| SES-04 | Phase 53 | Complete |
| SES-05 | Phase 53 | Complete |
| VIEW-01 | Phase 54 | Complete |
| VIEW-02 | Phase 54 | Complete |
| VIEW-03 | Phase 54 | Complete |
| VIEW-04 | Phase 54 | Complete |
| DAEM-05 | Phase 55 | Complete |
| DAEM-06 | Phase 55 | Complete |
| DAEM-07 | Phase 55 | Complete |
| DAEM-08 | Phase 55 | Complete |
| DRW-PEEK-01 | Phase 56 | Complete (`80994fb`, PR #31) |
| DRW-PEEK-02 | Phase 56 | Complete (`80994fb`, PR #31) |
| DRW-PEEK-03 | Phase 56 | Complete (`80994fb`, PR #31) |
| CLIP-01 | Phase 57 | Complete (`2f069bf`, PR #31) |
| CLIP-02 | Phase 57 | Complete (`2f069bf`, PR #31) |
| CLIP-03 | Phase 57 | Complete (`2f069bf`, PR #31) |
| CLIP-04 | Phase 57 | Complete (`2f069bf`, PR #31) |
| STT-01 | Phase 58 | Complete (Phase 58) |
| STT-02 | Phase 58 | Complete (Phase 58) |
| STT-03 | Phase 58 | Complete (Phase 58) |
| WEB-01 | Phase 59 | Complete (Phase 59) |
| WEB-02 | Phase 59 | Complete (Phase 59) |
| VID-01 | Phase 59 | Complete (Phase 59) |
| VID-02 | Phase 59 | Complete (Phase 59) |
| WEB-FE-01 | Phase 60 | Complete (Phase 60) |
| WEB-FE-02 | Phase 60 | Complete (Phase 60) |
| WEB-FE-03 | Phase 60 | Complete (Phase 60) |
| WEB-FE-04 | Phase 60 | Complete (Phase 60) |
| FIX-01 | Phase 61 | Complete (Phase 61) |
| FIX-02 | Phase 61 | Complete (Phase 61) |
| FIX-03 | Phase 61 | Complete (Phase 61) |
| COPY-01 | Phase 62 | Complete (Phase 62) |
| COPY-02 | Phase 62 | Complete (Phase 62) |
| KEY-01 | Phase 63 | Complete (Phase 63) |
| KEY-02 | Phase 63 | Complete (Phase 63) |
| KEY-03 | Phase 63 | Complete (Phase 63) |
| TRAF-01 | Phase 64 | Complete (Phase 64) |
| TRAF-02 | Phase 64 | Complete (Phase 64) |
| TRAF-03 | Phase 64 | Complete (Phase 64) |
| TRAF-04 | Phase 64 | Complete (Phase 64) |
| GUARD-01 | Phase 65 | Complete (Phase 65) |
| GUARD-02 | Phase 65 | Complete (Phase 65) |
| GUARD-03 | Phase 65 | Complete (Phase 65) |
| LIVE-01 | Phase 66 | Complete (Phase 66) |
| LIVE-02 | Phase 66 | Complete (Phase 66) |
| LIVE-03 | Phase 66 | Complete (Phase 66) |
| LIVE-04 | Phase 66 | Complete (Phase 66) |
| HERDR-01 | Phase 67 | Complete (Phase 67) |
| HERDR-02 | Phase 67 | Complete (Phase 67) |
| HERDR-03 | Phase 67 | Complete (Phase 67) |
| HERDR-04 | Phase 67 | Complete (Phase 67) |
| BEYOND-01 | Phase 68 | Complete (Phase 68) |
| BEYOND-02 | Phase 68 | Complete (Phase 68) |
| BEYOND-03 | Phase 68 | Complete (Phase 68) |
| BEYOND-04 | Phase 68 | Complete (Phase 68) |
| SWARM-01 | Phase 69 | Complete (Phase 69) |
| SWARM-02 | Phase 69 | Complete (Phase 69) |
| SWARM-03 | Phase 69 | Complete (Phase 69) |
| SWARM-04 | Phase 69 | Complete (Phase 69) |
| HUD-01 | Phase 70 | Complete (Phase 70) |
| HUD-02 | Phase 70 | Complete (Phase 70) |
| HUD-03 | Phase 70 | Complete (Phase 70) |
| HUD-04 | Phase 70 | Complete (Phase 70) |
| COORD-01 | Phase 71 | Complete (Phase 71) |
| COORD-02 | Phase 71 | Complete (Phase 71) |
| COORD-03 | Phase 71 | Complete (Phase 71) |
| COORD-04 | Phase 71 | Complete (Phase 71) |
| SOS-01 | Phase 72 | Complete (PR #362) |
| SOS-02 | Phase 72 | Complete (PR #362) |
| SOS-03 | Phase 72 | Complete (PR #362) |
| SOS-04 | Phase 72 | Complete (PR #362) |
| SOS-05 | Phase 72 | Complete (PR #362) |
| SOS-06 | Phase 78 | Planned |
| SOS-07 | Phase 78 | Planned |
| SOS-08 | Phase 78 | Planned |
| SOS-09 | Phase 79 | Planned |
| SOS-10 | Phase 79 | Planned |
| LINK-01 | Phase 72.1 | Complete (PR #366) |
| LINK-02 | Phase 72.1 | Complete (PR #366) |
| LINK-03 | Phase 72.1 | Planned |
| LINK-04 | Phase 72.1 | Planned |
| LINK-05 | Phase 72.1 | Planned |
| STAB-01 | Phase 72.2 | Planned |
| STAB-02 | Phase 72.2 | Planned |
| STAB-03 | Phase 72.2 | Planned |
| STAB-04 | Phase 72.2 | Planned |
| STAB-05 | Phase 72.2 | Planned |
| MOW-01 | Phase 73 | Planned |
| MOW-02 | Phase 73 | Planned |
| MOW-03 | Phase 73 | Planned |
| MOW-04 | Phase 74 | Planned |
| MOW-05 | Phase 74 | Planned |
| MOW-06 | Phase 74 | Planned |
| MOW-07 | Phase 74 | Planned |
| MOW-08 | Phase 74 | Planned |
| MOW-09 | Phase 75 | Planned |
| MOW-10 | Phase 75 | Planned |
| MOW-11 | Phase 75 | Planned |
| MOW-12 | Phase 76 | Planned |
| MOW-13 | Phase 76 | Planned |
| MOW-14 | Phase 77 | Planned |
| MOW-15 | Phase 77 | Planned |
| MOW-16 | Phase 77 | Planned |
| XPL-03 | Phase 999.1 | Backlog |
| XPL-04 | Phase 999.1 | Backlog |
| XPL-05 | Phase 999.1 | Backlog |
| BW-03 | Phase 999.2 | Backlog |
| BW-04 | Phase 999.2 | Backlog |
| BW-05 | Phase 999.2 | Backlog |
| OG-01 | Phase 999.3 | Backlog |
| OG-02 | Phase 999.3 | Backlog |
| OG-03 | Phase 999.3 | Backlog |
| OG-04 | Phase 999.3 | Backlog |
| OG-05 | Phase 999.3 | Backlog |
| OG-06 | Phase 999.4 | Backlog |
| AV-01 | Phase 999.4 | Backlog |
| AV-02 | Phase 999.4 | Backlog |
| AV-03 | Phase 999.4 | Backlog |
| AV-04 | Phase 999.4 | Backlog |
| AV-05 | Phase 999.4 | Backlog |
| AV-06 | Phase 999.4 | Backlog |
| OG-07 | Phase 999.5 | Backlog |
| OG-08 | Phase 999.5 | Backlog |
| OG-09 | Phase 999.5 | Backlog |
| CB-02 | Phase 999.6 | Backlog |
| CB-03 | Phase 999.6 | Backlog |
| CB-04 | Phase 999.6 | Backlog |
| CB-05 | Phase 999.6 | Backlog |
| QT-04 | Phase 999.7 | Backlog |
| TR-03 | Phase 999.8 | Backlog |
| TR-04 | Phase 999.8 | Backlog |
| DW-03 | Phase 999.9 | Backlog |
| LNK-00 | Phase 999.10 | Backlog |
| LNK-01 | Phase 999.10 | Backlog |
| LNK-02 | Phase 999.10 | Backlog |
| LNK-03 | Phase 999.10 | Backlog |
| LNK-04 | Phase 999.10 | Backlog |
| WSX-01 | Phase 999.11 | Backlog |
| WSX-02 | Phase 999.11 | Backlog |
| WSX-03 | Phase 999.11 | Backlog |
| WSX-04 | Phase 999.11 | Backlog |
| WSX-05 | Phase 999.11 | Backlog |

**Coverage:**

- Total tracked requirements: 225 total (traceability table rows)
- Mapped to phases: 225 (144 Complete, 12 Planned before v4.0; v4.0: 29 open; Backlog: 39)
- Unmapped: 0 ✓

---
*Requirements defined: 2026-10-19*
*Last updated: 2026-12-26: LINK-01..02 complete (PR #366); 2026-12-24: SOS-01..05 complete (PR #362); 2026-12-23: inserted Phase 72.2 (STAB-01..05) and Phase 72.1 (LINK-01..05); 2026-12-22 for milestone v4.0 (Phases 72–79) and Backlog (999.1–999.11)*
