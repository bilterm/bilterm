# Bilterm User Guide (`v3.2.0`)

[← Back to Project README](../../README.md) | [Starter Packs (`starter-packs/`)](../../starter-packs/README.md)

Welcome to the official User Guide for **Bilterm (`v3.2.0`)** — the Rust + Ratatui terminal multiplexer, native desktop GUI terminal (`--gui`), composite-pane shell wrapper, remote SSH fleet manager, and AI-automatable terminal emulator inspired by **IBM 3270 Mainframe Terminals** and **DOS Borland Turbo Vision (Turbo C / Turbo Pascal IDE)**.

> **Quick Interactive Help (`<F1>`)**: At any time inside Bilterm, press **`F1`** or run **`:help`** to open the scrollable Borland Turbo Vision Help Modal directly on screen (`Up`/`Down`/`PageUp`/`PageDown` to scroll, `F1`/`Esc` to close).

![Bilterm Multi-Pane Composite Workspace & SSH Fleet](../assets/screenshot-workspace.png)

---

## 11-Chapter User Guide Index

1. **[Chapter 1: Getting Started & Core Concepts](01-getting-started.md)**
   - Building & launching (TUI and `--gui`), Composite Window Pane architecture (`OutputCanvas` + `FloatingCommandPrompt` + `OIA Status Bar`), per-pane independent font scaling (`v1.12.0`), all-border mouse resizing, Alternate Screen (`DECSET 1049`) auto-hide, and `!ECHO LOCK` password protection.
2. **[Chapter 2: The Command Prompt, Tab Completion, History & Command Blocks](02-floating-command-prompt.md)**
   - Top/Bottom/Floating/Split positioning (`Alt+T`, `Alt+B`, `Alt+S`), resizable width (`Alt+[`/`Alt+]`, mouse border drag) & height (`Alt+Plus`/`Alt+Minus`), scrollable multi-line editing (`Shift+PageUp`/`Shift+PageDown`), running command banner (`⟳ RUNNING:`), Tab completion (`Tab`/`Shift+Tab`), Borland Command History Pop-up (`Alt+P` / `:history`), session persistence, and `OSC 133` block jumping.
3. **[Chapter 3: Multi-Pane Window Manager, Z-Order Stacking, Mouse Frame Resizing & Guake Quick Terminal](03-window-manager-and-z-stack.md)**
   - Horizontal/Vertical binary splits (`F2`/`Alt+H`, `Alt+V`), all-border & all-corner mouse frame drag resizing (`v1.12.0`), independent per-pane font scaling (`Ctrl++`/`Ctrl+-`), Borland Turbo Vision overlapping Z-order stack (`Cmd+L` / `Ctrl+Shift+L`), deck shuffling (`F6`/`Alt+Tab`), selective raise (`Alt+1..9`, mouse click), Slide-Out Drawer (`F7` / `:drawer`), and the persistent Guake/Quake drop-down terminal (`F10` / `Alt+\`` / `:quake`).
4. **[Chapter 4: Retro Mainframe & DOS Aesthetics, Outlines, Drop Shadows, Cross-Hairs & Config](04-themes-glyphs-and-config.md)**
   - 8 border outline styles (`:outline`), 4 DOS drop-shadow modes (`:shadows`), 10 retro & modern palettes (`:theme`), 4 glyph packs (`:glyphs`), pane-local vs. full-screen IBM 3270 cross-hairs (`Alt+X` / `:crosshair`), OIA status bar telemetry, and `config.toml` / `.ini` configuration.
5. **[Chapter 5: First-Class `tmux` Integration, SSH Domains & `herdr` Fleet Management](05-tmux-integration.md)**
   - Outer `$TMUX` coexistence (`DCS tmux;` passthrough for `OSC 52` clipboard), `tmux -CC` Control Mode synchronization, `:ssh` composite panes, `:ssh-tmux` persistent sessions, and `:remote` fleet federation.
6. **[Chapter 6: Complete CLI, Keyboard, Mouse & `:command` Reference](06-keyboard-mouse-and-command-reference.md)**
   - Exhaustive tables of all CLI flags and subcommands, function keys (`F1`–`F12`), `Ctrl+B`/`Ctrl+X` leader chords, `Alt+` chords, per-pane font scaling shortcuts, mouse drag/click/scroll gestures, and every `:colon` command across all subsystems.
7. **[Chapter 7: Troubleshooting & FAQ](07-troubleshooting-and-faq.md)**
   - Diagnostic log inspection (`bilterm.log`), per-pane font zoom inside `nmon`/`htop`, multi-pane mouse resizing, terminal recovery, password prompt routing, CJK/Emoji border alignment, and common questions.
8. **[Chapter 8: Extended CLI, Native `--gui` Mode & Typography Examples](08-extended-cli-and-gui-examples.md)**
   - Copy-pasteable CLI recipes for `--gui --gui-font "..." --gui-font-size 16`, per-pane font scaling (`Ctrl++`/`Ctrl+-`), headless JSON-RPC daemons (`--headless`, `bilterm ctl`), MCP AI server (`--mcp`), TOML playbooks (`bilterm run`), and high-DPI charts (`bilterm plot`).
9. **[Chapter 9: Real-World Use Cases, Workflows & Architecture Ideas](09-use-cases-and-workflows.md)**
   - 9 comprehensive architectures & workflows: Multi-Agent AI Coding Swarms, Remote Agents over SSH, Remote Development (`:ssh-tmux`), Robot Scripting & Deterministic QA, CI/CD Verification Harnesses, Daily Power-User Operations, Polyglot Developer Layouts, Live Escape-Sequence Debugging (`F9`), and Custom Per-Pane Font Layouts (`nmon`).
10. **[Chapter 10: Security Architecture & Operational Best Practices](10-security-and-best-practices.md)**
    - Defense-in-depth engineering reference covering 3-Signal `!ECHO LOCK`, `/dev/random` flood & escape-trap sanitization, clipboard paste-injection guards, private `0700`/`0600` filesystem confinement, Unix socket `SO_PEERCRED` + bearer-token RPC security, and SSH argument-injection prevention.
11. **[Chapter 11: The Navigator Sidebar & Agent Traffic Window](11-navigator-sidebar-and-agent-traffic.md)**
    - Optional agent-aware drawer style (`[drawer] style = "navigator"`): workspace > session > pane tree with working/blocked/idle/done/errored state dots, attention jump (`<Leader> !`), pairing/fan-out comms glyphs, full key and mouse operation tables, the AGENT TRAFFIC window (`<Leader> a` / `:agents`) with node graph and conversation snoop view, GUI vector rendering, and honest known limits.
    - The GROUPS window (`:groupview`, `:groups`, Window mode `G`): the session-to-window tree with per-session status rollups, `groupview.tree` RPC and `bilterm_agents_list` `view: "tree"` MCP read (milestone AV, phase AV0).
12. **[Chapter 12: Find: Agents, Sessions & Command History](12-find-registry-and-history.md)**
    - The Find window (`Ctrl+Alt+F`, `:find agent|session|history`, View menu): fuzzy ranked search of agents, live and saved sessions, and command history; every row shows its source (`[live]`, `[saved:<name>]`, `[log:<name>]`); secrets are masked and counted; `:finder` verbs; `find.*` RPC and `bilterm_find` MCP; SSH and tmux coverage and known gaps G1 to G10.
13. **[Chapter 13: The Traffic Monitor](13-traffic-monitor.md)**
    - The TRAFFIC MONITOR window (`Ctrl+Alt+T`, `:traffic`, `:netmon`): bytes per connection, session, window, pane, origin, locality and direction, sparklines, pause, drill-down, `traffic.*` RPC and `bilterm_traffic` MCP.
14. **[Chapter 14: The Browser Canvas](14-browser-canvas.md)**
    - A real web page in a pane (`:browser open <url>`, `Ctrl+Alt+B`): headless Chrome over a private DevTools pipe, keyboard focus and the `Ctrl+]` escape hatch, mouse, resize and zoom, what the status line says about the running engine, allowed URLs, profile isolation, environment switches and known limits.
15. **[Chapter 15: Attaching to a Session Host](15-attaching-to-a-session-host.md)**
    - `--headless --host-ptys --attach`, `bilterm attach <host|sock> [--ro]`, detach/pane keys, exit codes, limits, security model and known gaps.
16. **[Chapter 16: Retro Speech](16-retro-speech.md)**
    - `:say` and `bilterm say`: an offline 1980s-style formant speech synthesizer (robot, tron, votrax, sam, dectalk voices), speed and pitch, WAV output, limits, `speech.*` RPC and `bilterm_speech` MCP.
17. **[Chapter 17: The Remote tmux Manager](17-remote-tmux-manager.md)**
    - Several `:ssh-tmux` remotes at once, new windows / panes / sessions on a remote, `:tmux`, `Ctrl+Alt+Q` manager window (text and GUI), `bilterm tmux`, `tmux.list` / `tmux.op` RPC and `bilterm_tmux` MCP.
18. **[Chapter 18: Mouse Selection, URLs and File Paths](18-mouse-selection-and-urls.md)**
    - Drag, word, line and block selection, mouse-reporting bypass, click a URL to select and open it, right-click browser menu, file paths (editor, pager, default app, copy, insert), `:open-url` / `:link-menu` (alias `:url-menu`) / `:open-path`, `[browser] url_click*` and `[links]` settings, thin-client behaviour and security.
19. **[Chapter 19: The Thin GUI](19-thin-gui.md)**
    - `bilterm --thin-gui` and `gui_ui_mode = "thin"`: a native window (Linux/X11, macOS) that is a thin client of host `main`; `--in-process` fallback, client-local zoom keys (`Ctrl`/`Cmd`), the `:font` notice, pixel surfaces and their caps, known gaps.
20. **[Chapter 20: Linked Hosts](20-linked-hosts.md)**
    - Cross-host control over ssh: `:hosts`, `--on NAME|@tag`, the `on` param, host-prefixed selectors, per-host results, async tickets, permissions, limits and troubleshooting.

---

See **[`docs/user-guide/README.md`](README.md)** for the full single-page guide with screenshots, starter packs, and configuration tables.
