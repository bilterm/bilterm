# Bilterm System Architecture Overview

Bilterm is a terminal user interface (TUI) multiplexer, shell wrapper, and terminal emulator written in Rust using `ratatui`, `crossterm`, `portable-pty`, `vt100-ctt`, and `tokio`. It fuses two classic computing paradigms into a single **Composite Window Pane** architecture:
1. **IBM 3270 Mainframe Terminals**: A movable, pinnable, resizable command entry field (`FloatingCommandPrompt`) and Operator Information Area (`OiaStatusBar`) overlaid over a full-height terminal output canvas (`OutputCanvas`).
2. **DOS Borland Turbo Vision (Turbo C / Turbo Pascal IDE)**: Double-line active window borders (`╔═╗`), single-line inactive borders (`┌─┐`), translucent 2-column right / 1-row bottom character-cell drop shadows (`0x08` attribute dimming), window number badges (`[1]`, `[2]`), clickable `[▪]` close / `[↕]` zoom / `◢` resize widgets, and a bottom Function-Key bar (`F1 Help  F2 Split ...`).

---

## 1. Component Architecture Diagram

```mermaid
flowchart TD
    subgraph Host["Host Terminal (crossterm Raw Mode + Alternate Screen + SGR 1006 Mouse)"]
        EV["Crossterm EventStream (Key / Mouse / Paste / Resize)"]
        STDOUT["Ratatui CrosstermBackend + Outbound OSC 52 / DCS tmux; Passthrough"]
    end

    subgraph AppLoop["Async Event Coordinator (src/app.rs)"]
        SELECT["tokio::select! Loop (16ms Frame Tick)"]
        ROUTER["Modal Input Router (src/input/mod.rs)"]
    end

    subgraph WM["Multi-Pane Window Manager (src/wm/)"]
        SPLIT["Binary Split Tree (src/wm/split_tree.rs)"]
        ZSTACK["Z-Order Deck Stack (src/wm/z_stack.rs)"]
        QUAKE["Persistent Guake QuickTerminal (src/wm/quick_terminal.rs)"]
    end

    subgraph Pane["CompositePane (src/pane/)"]
        PROMPT["FloatingPromptState (Multi-line Vec<String>, Undo/Redo)"]
        HL["Shell Syntax Highlighter (src/pane/highlight.rs)"]
        FUZZY["Nucleo Fuzzy History Search (src/pane/fuzzy_history.rs)"]
        COLON["Colon Command Engine (src/pane/colon_command.rs)"]
        LD["3-Signal Line-Discipline Detector (src/pty/line_discipline.rs)"]
        VT["VtParser (vt100-ctt + DECSET 47/1047/1049/2004 + OSC 52/133)"]
        PTY["PtySession (portable-pty + Deduplicated SIGWINCH)"]
    end

    subgraph Compositor["Immediate-Mode Buffer Compositor (src/ui/)"]
        OCC["Wide-Grapheme Boundary Sanitizer (occlude_rect)"]
        CHROME["Borland Frame & Translucent Drop Shadow (src/ui/chrome.rs)"]
        XHAIR["IBM 3270 Cross-Hair Ruler & Carets (src/ui/cursor.rs)"]
        THEME["Theme Palette & Glyph Pack Registry (src/ui/theme.rs, glyphs.rs)"]
    end

    EV --> SELECT --> ROUTER
    ROUTER --> WM --> Pane
    PTY --> VT --> Compositor --> STDOUT
    PROMPT --> HL --> Compositor
    FUZZY --> Compositor
    OCC --> Compositor
    CHROME --> Compositor
    XHAIR --> Compositor
    THEME --> Compositor
```

---

## 2. Module Responsibilities

| Module | File Path | Core Types & Responsibilities |
|--------|-----------|-------------------------------|
| **Application Loop** | `src/app.rs` | `App`: Multiplexes `crossterm::event::EventStream`, multi-PTY reader channels, 16ms frame ticks, and outbound `OSC 52` / `DCS tmux;` clipboard flushing. |
| **Error & Lifecycle Guard** | `src/error.rs` | `BiltermError`, `TerminalRestoreGuard`: Idempotent RAII + panic-hook restoration of raw mode, alternate screen, SGR mouse capture, and bracketed paste. |
| **PTY Engine** | `src/pty/mod.rs` | `PtyConfig`, `PtySession`, `default_shell_for_platform`: Cross-platform PTY spawning (`portable-pty`) with background blocking reader threads and deduplicated `SIGWINCH` resizing. |
| **Filesystem Guard** | `src/fs_guard.rs`, `src/pty/bounded_spawn.rs` | `Guard`, `Answer` (`Ready`/`Failed`/`Unresponsive`), `CwdFallback`: user-influenced filesystem questions and child spawns run on a helper thread with a deadline, so a hung mount cannot block the main loop; dead mounts are remembered with at most one waiting probe each. |
| **Stall Watchdog** | `src/stall_watchdog.rs` | `busy` guards around main-loop work; one `WARN` when one runs over 2 s, one on recovery. |
| **Line-Discipline Detector** | `src/pty/line_discipline.rs` | `LineDisciplineState`, `InputRoutingMode`, `inspect_pty_fd`: Combines `OSC 133`, `tcgetpgrp`, and `tcgetattr` (`!ECHO` / `!ICANON`) to protect `sudo`/`ssh` passwords and interactive REPLs. |
| **VT100 & Ghostty Engine** | `src/vt/mod.rs`, `snapshot.rs`, `worker.rs`, `ghostty_backend.rs` | `VtParser`, `GridSnapshot`, `VtWorkerHandle`, `GhosttyCAbiTerminal`, `TerminalGraphicPlacement`, `TerminalNotification`: Tracks VT100/Xterm/TrueColor grids, `DECSET ?1/?47/?1000..1007/?1047/?1049/?2004/?2026/?2027/?2031/?2048`, Kitty keyboard (`CSI > flags u`), `DECRPM`, `XTGETTCAP`/`DECRQSS`, `OSC 4/8/9/9;4/10/11/12/52/133/777`, Kitty Graphics (`APC G`), DEC Sixel (`DCS q`), soft-wrapped scrollback reflow, and Asciicast v2 `.cast` recording. |
| **Composite Pane** | `src/pane/mod.rs`, `prompt_editor.rs`, `modes.rs` | `CompositePane`, `FloatingPromptState`, `PromptAnchor`: Encapsulated pane coupling a full-height `OutputCanvas` with an overlaid multi-line `FloatingCommandPrompt`, Vi Copy Mode, QuickSelect 3270 Field Hints (`[a]..[z]`), Read-Only Field Lock (`🔒 PROT`), and `force_command_prompt` (`asciinema` harmony) while guaranteeing **zero `SIGWINCH`** when the prompt moves or hides. |
| **Syntax & Fuzzy History** | `src/pane/highlight.rs`, `src/pane/fuzzy_history.rs` | `tokenize_shell_line`, `FuzzyHistorySearchState`: Live lexical shell highlighting and `nucleo-matcher` `Ctrl+R` reverse history search. |
| **Unified Action & Colon Engine** | `src/action.rs`, `src/colon_command/{mod,parse,execute}.rs` | `Action` (`ColonCommand`), `parse_colon_command`, `execute_wm_colon_command`: Canonical action enum and `:colon` command parser/executor invoked by `WindowManager::apply(Action)`. |
| **Declarative Input & Keymap** | `src/input/{mod,keymap,modal,mouse,encode}.rs` | `DEFAULT_LEADER_BINDINGS`, `DEFAULT_GLOBAL_BINDINGS`, `DEFAULT_PANE_BINDINGS`, `is_leader_key_with_tmux` (`Ctrl+B` + `Ctrl+X` with `$TMUX` fallback), held-`Ctrl` normalization, SGR 1006 mouse translation, and VT/Kitty CSI-u encoders. |
| **Window Manager** | `src/wm/mod.rs`, `session.rs`, `split_tree.rs`, `z_stack.rs`, `quick_terminal.rs` | `WindowManager`, `Modal`, `Focus`, `SplitTree`, `ZStack`, `QuickTerminal`, `SavedWorkspaceSession`: Encapsulated workspace manager for H/V binary splits, z-order deck shuffling/selective raise, persistent Guake drop-down terminal, TOML session serialization, Fuzzy Command Palette (`Ctrl+P`), and `WorkspaceRecorder` whole-workspace `.cast` recording. |
| **UI Compositor & GPU Renderer** | `src/ui/mod.rs`, `renderer.rs`, `occlusion.rs`, `chrome.rs`, `cursor.rs`, `modals.rs`, `theme.rs`, `glyphs.rs`, `status_bar.rs` | `WorkspaceFrameRenderer`, `RatatuiWorkspaceRenderer`, `GuiWorkspaceRenderer`, `GuiFrameSurface`, `WorkspaceWidget`, `CompositePaneWidget`: Multi-pass TUI and GPU quad/glyph/texture compositor with 2-column CJK/Emoji boundary sanitization, Focal Spotlight/Focal Zoom lenses, and CRT scanlines. |
| **Configuration** | `src/config/mod.rs` | `BiltermConfig`, `parse_ini_theme`: Declarative `~/.config/bilterm/config.toml` (`[keybindings]`, `[scrollback]`, `triggers`, `crt_scanlines`) and `.ini` theme import. |
| **Tmux Integration** | `src/tmux/mod.rs` | `TmuxEnv`, `wrap_tmux_dcs_passthrough`, `TmuxControlBridge`, `TmuxControlSubprocess`: Outer `$TMUX` coexistence + bi-directional `tmux -CC` control mode daemon and pane synchronizer. |

---

## 3. Architecture Decision Records (ADRs)

- [ADR-001: CompositePane Zero-SIGWINCH Overlay Geometry](adr/ADR-001-composite-pane-zero-sigwinch.md)
- [ADR-002: Three-Signal Line-Discipline & Password Lock Detection](adr/ADR-002-three-signal-line-discipline.md)
- [ADR-003: Hybrid Binary Split Tree & Z-Order Deck Stack Window Manager](adr/ADR-003-hybrid-split-tree-and-z-stack.md)
- [ADR-004: Two-Column Wide-Grapheme Occlusion Boundary Sanitization](adr/ADR-004-wide-grapheme-occlusion.md)
- [ADR-005: Dual-Mode `tmux` Coexistence & `tmux -CC` Control Mode Bridge](adr/ADR-005-dual-mode-tmux-integration.md)
- [ADR-006: Unified `Action` Command Vocabulary, Encapsulated Workspace Invariants & Whole-Workspace `.cast` Compositor Recorder](adr/ADR-006-unified-action-keymap-and-workspace-recorder.md)
- [ADR-007: `TerminalBackend` Port Trait & Unwired-Subsystem Resolution (`ARCH-R03`, `ARCH-R05`)](adr/ADR-007-terminal-backend-trait-and-subsystem-resolution.md)
- [ADR-008: Agent Traffic Bus (`FLT-02`, Phase 50)](adr/ADR-008-agent-traffic-bus.md)
