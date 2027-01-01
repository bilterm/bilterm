# Bilterm Codebase Structure Map

[← Documentation Hub](README.md) | [Architecture Overview](architecture/OVERVIEW.md) | [Developer & Agent Guide](DEVELOPER_AND_AGENT_GUIDE.md)

This document pairs hand-authored subsystem context and layer-DAG rules with an auto-generated module inventory maintained by [`scripts/arch-check.py`](../scripts/arch-check.py) and backed by [`docs/architecture/module-map.json`](architecture/module-map.json).

---

## Incremental Architecture Workflow

Run the checker whenever adding, moving, splitting, or removing modules under `src/`:

```bash
# Verify live src/ matches module-map.json, CODEBASE_MAP.md, layer DAG, and LOC limits
python3 scripts/arch-check.py --check

# Inspect added/removed modules, LOC growth, budget crossings, and new cross-layer edges
python3 scripts/arch-check.py --diff

# Regenerate module-map.json and update only the bounded ARCH-MAP block below
python3 scripts/arch-check.py --update

# Run via the standard verification harness
./scripts/verify.sh --only arch
```

- **Hand-authored sections** outside `<!-- ARCH-MAP:START -->` and `<!-- ARCH-MAP:END -->` are preserved verbatim by `--update`.
- **ARCH-R04 line-budget ceilings**: files `> 1000` LOC emit a `warning:`; files `> 1200` LOC fail `--check` and `./scripts/verify.sh --only arch`.
- **Deterministic diffs**: `module-map.json` sorts all keys and arrays and omits timestamps/SHAs so unrelated commits never churn the map.

---

## Layer DAG & Enforcement Rules

The dependency rules enforced by `scripts/arch-check.py` match [`tests/phase64_layer_dag.rs`](../tests/phase64_layer_dag.rs):

```mermaid
flowchart TB
    subgraph Surfaces["Control, UI & Orchestration Surfaces"]
        API["api (JSON-RPC / HTTP / WS / MCP)"]
        UI["ui (3-Pass Ratatui & GPU Compositor)"]
        INPUT["input (Keymap / Modal / Mouse)"]
        COLON["colon_command (:command parser/exec)"]
        ATTACH["attach / thin (Remote Attach & Relay)"]
    end

    subgraph Core["Workspace & Domain Layer"]
        WM["wm (WindowManager / SplitTree / ZStack)"]
        TMUX["tmux (Outer $TMUX & tmux -CC)"]
        DAEMON["daemon / swarm / remote / hosts"]
        CONFIG["config (mod.rs free of crate::traffic)"]
    end

    subgraph PaneLayer["Composite Pane Layer"]
        PANE["pane (CompositePane / Prompt / CopyMode)"]
    end

    subgraph TermLayer["Terminal Emulation & PTY Layer"]
        VT["vt (VtParser / Snapshot / Worker)"]
        PTY["pty (portable-pty / Line Discipline)"]
    end

    subgraph Leaf["Pure Leaf Layer"]
        TRAFFIC["traffic (Zero external crate:: imports)"]
    end

    API --> WM
    UI --> WM
    INPUT --> WM
    COLON --> WM
    WM --> PANE
    WM --> TMUX
    WM --> CONFIG
    PANE --> VT
    PANE --> PTY
    VT --> PTY
    PANE --> TRAFFIC
    VT --> TRAFFIC
    PTY --> TRAFFIC
    CONFIG -. "config/traffic.rs only" .-> TRAFFIC
```

Enforced invariants:
1. **`traffic` is a leaf module**: files under `src/traffic/**/*.rs` may only reference `crate::traffic`, never any other `crate::` subsystem.
2. **`config/mod.rs` isolation**: `src/config/mod.rs` must not reference `crate::traffic` (conversion lives in `src/config/traffic.rs`).
3. **Forbidden upward imports**:
   - `src/pty/**` must not import `crate::vt`, `crate::pane`, `crate::wm`, `crate::ui`, or `crate::api`.
   - `src/vt/**` must not import `crate::pane`, `crate::wm`, `crate::ui`, or `crate::api`.
   - `src/pane/**` must not import `crate::wm`, `crate::ui`, `crate::api`, or `crate::config`.

---

## Top-Level Module Responsibilities

| Subsystem | Role |
| --- | --- |
| `lib`, `main`, `app` | Crate root declarations, CLI/daemon entrypoint, and `tokio::select!` event loop (`app.rs` + `app/pacing.rs`). |
| `action`, `action_keys`, `action_tests`, `command_registry`, `colon_command` | Canonical `Action` enum (`ARCH-R01`), shortcut/key metadata, `:colon` parser/executor, and `#[path]`-included `action_tests.rs`. |
| `input` | Declarative keybinding tables (`keymap.rs`), modal router (`handle_wm_key_event`), SGR mouse handlers, and VT/CSI-u encoders. |
| `wm` | Encapsulated `WindowManager` (`ARCH-R02`), BSP `split_tree`, `z_stack`, session/restore management, drawers/trays, dispatch, and director orchestration. |
| `pane` | Encapsulated `CompositePane`, floating command prompt, tab completion, fuzzy history, copy mode, browser/video canvases. |
| `vt`, `pty` | VT100/Xterm/Ghostty state machine, `VtWorkerHandle`, `.cast` recording, `portable-pty` session lifecycle, and 3-signal line discipline. |
| `ui` | 3-pass Ratatui compositor, GPU/GUI surface helpers, chrome, shadows, themes, glyphs, modals, drawers, and OIA status bar. |
| `api`, `mcp_console` | JSON-RPC 2.0 Unix socket server, HTTP/WebSocket web surfaces, MCP stdio server, playbooks, and interactive MCP console. |
| `attach`, `thin`, `daemon`, `hosts`, `remote`, `remote_cli`, `tmux` | Live daemon supervision/transfer, thin attach client/relay, SSH host fleet, and dual-mode `tmux` / `tmux -CC` bridge. |
| `config`, `error`, `secure_fs`, `version_info`, `cli`, `agent_guide` | TOML/INI config loading, typed errors + terminal restore guard, `0700`/`0600` confinement (`secure_fs.rs` + `secure_fs/private_secret.rs`), CLI parsing, and version/guide helpers. |
| `clipboard`, `clipboard_image`, `editor`, `ext_browser`, `url_open`, `launcher`, `launcher_terminal`, `speech`, `stt`, `swarm`, `integration`, `traffic` | Supporting desktop/clipboard/editor/URL/launcher/voice/swarm integrations and leaf byte-accounting `traffic` layer. |
| `bridge`, `dos` | Optional Cargo-feature modules (`--features chat-bridge` and `--features dos`). |

---

## Generated Module Inventory

<!-- ARCH-MAP:START -->
### Live Snapshot Summary

| Metric | Value |
| --- | ---: |
| Top-level modules | 48 |
| Rust source files (`src/**/*.rs`) | 1002 |
| Total lines of code | 289,060 |
| Cross-module dependency edges (`crate::`) | 330 |
| Soft-limit warnings (`> 1000` LOC) | 22 |
| Hard-limit violations (`> 1200` LOC) | 0 |
| Layer-DAG violations | 0 |

### Top-Level Module Inventory

| Module | Kind | Entry | Files | LOC | Children | Budget | Fan-out | Fan-in |
| --- | --- | --- | ---: | ---: | ---: | --- | ---: | ---: |
| `action` | file | `src/action.rs` | 1 | 821 | 0 | OK | 12 | 12 |
| `action_keys` | file | `src/action_keys.rs` | 1 | 79 | 0 | OK | 0 | 1 |
| `action_tests` | file | `src/action_tests.rs` | 1 | 1,056 | 0 | WARN (1) | 12 | 0 |
| `agent_guide` | file | `src/agent_guide.rs` | 1 | 185 | 0 | OK | 1 | 2 |
| `api` | dir | `src/api/mod.rs` | 75 | 18,940 | 74 | WARN (1) | 24 | 13 |
| `app` | paired | `src/app.rs` | 2 | 647 | 1 | OK | 10 | 4 |
| `attach` | dir | `src/attach/mod.rs` | 52 | 13,691 | 45 | OK | 17 | 8 |
| `bridge` | dir | `src/bridge/mod.rs` | 11 | 2,811 | 10 | OK | 5 | 0 |
| `cli` | dir | `src/cli/mod.rs` | 15 | 3,365 | 14 | OK | 9 | 1 |
| `clipboard` | file | `src/clipboard.rs` | 1 | 756 | 0 | OK | 1 | 8 |
| `clipboard_image` | dir | `src/clipboard_image/mod.rs` | 4 | 1,221 | 3 | OK | 2 | 6 |
| `colon_command` | dir | `src/colon_command/mod.rs` | 70 | 12,452 | 69 | WARN (2) | 27 | 9 |
| `command_registry` | file | `src/command_registry.rs` | 1 | 731 | 0 | OK | 4 | 1 |
| `config` | dir | `src/config/mod.rs` | 21 | 3,265 | 20 | OK | 14 | 13 |
| `daemon` | dir | `src/daemon/mod.rs` | 22 | 7,648 | 20 | WARN (1) | 8 | 11 |
| `dos` | dir | `src/dos/mod.rs` | 40 | 10,437 | 11 | OK | 4 | 2 |
| `editor` | dir | `src/editor/mod.rs` | 13 | 5,279 | 12 | WARN (1) | 6 | 9 |
| `error` | file | `src/error.rs` | 1 | 236 | 0 | OK | 4 | 16 |
| `ext_browser` | file | `src/ext_browser.rs` | 1 | 150 | 0 | OK | 1 | 4 |
| `fs_guard` | file | `src/fs_guard.rs` | 1 | 630 | 0 | OK | 0 | 10 |
| `fs_guard_sites_tests` | file | `src/fs_guard_sites_tests.rs` | 1 | 120 | 0 | OK | 7 | 0 |
| `fs_guard_tests` | file | `src/fs_guard_tests.rs` | 1 | 161 | 0 | OK | 0 | 0 |
| `hosts` | dir | `src/hosts/mod.rs` | 8 | 1,690 | 7 | OK | 10 | 7 |
| `input` | dir | `src/input/mod.rs` | 74 | 18,368 | 73 | WARN (3) | 19 | 11 |
| `integration` | dir | `src/integration/mod.rs` | 5 | 804 | 4 | OK | 3 | 0 |
| `launcher` | file | `src/launcher.rs` | 1 | 384 | 0 | OK | 4 | 3 |
| `launcher_terminal` | file | `src/launcher_terminal.rs` | 1 | 331 | 0 | OK | 0 | 1 |
| `lib` | file | `src/lib.rs` | 1 | 45 | 0 | OK | 0 | 0 |
| `links` | dir | `src/links/mod.rs` | 11 | 2,552 | 10 | OK | 3 | 15 |
| `main` | file | `src/main.rs` | 1 | 1,097 | 0 | WARN (1) | 0 | 0 |
| `mcp_console` | dir | `src/mcp_console/mod.rs` | 1 | 811 | 0 | OK | 3 | 3 |
| `pane` | dir | `src/pane/mod.rs` | 50 | 17,642 | 35 | WARN (3) | 14 | 15 |
| `pty` | dir | `src/pty/mod.rs` | 13 | 2,953 | 12 | OK | 5 | 12 |
| `remote` | dir | `src/remote/mod.rs` | 1 | 618 | 0 | OK | 3 | 9 |
| `remote_cli` | file | `src/remote_cli.rs` | 1 | 513 | 0 | OK | 5 | 1 |
| `secure_fs` | paired | `src/secure_fs.rs` | 2 | 1,046 | 1 | OK | 0 | 26 |
| `speech` | dir | `src/speech/mod.rs` | 15 | 2,735 | 14 | OK | 2 | 4 |
| `stall_watchdog` | file | `src/stall_watchdog.rs` | 1 | 239 | 0 | OK | 0 | 2 |
| `stt` | dir | `src/stt/mod.rs` | 6 | 2,021 | 5 | OK | 2 | 6 |
| `swarm` | dir | `src/swarm/mod.rs` | 6 | 1,111 | 5 | OK | 2 | 3 |
| `thin` | dir | `src/thin/mod.rs` | 25 | 6,876 | 18 | OK | 19 | 8 |
| `tmux` | dir | `src/tmux/mod.rs` | 10 | 3,484 | 9 | WARN (1) | 8 | 6 |
| `traffic` | dir | `src/traffic/mod.rs` | 8 | 2,271 | 7 | OK | 0 | 13 |
| `ui` | dir | `src/ui/mod.rs` | 116 | 39,702 | 91 | WARN (3) | 22 | 13 |
| `url_open` | file | `src/url_open.rs` | 1 | 329 | 0 | OK | 3 | 5 |
| `version_info` | file | `src/version_info.rs` | 1 | 76 | 0 | OK | 0 | 6 |
| `vt` | dir | `src/vt/mod.rs` | 25 | 10,636 | 24 | WARN (1) | 5 | 12 |
| `wm` | dir | `src/wm/mod.rs` | 282 | 86,045 | 196 | WARN (4) | 30 | 19 |

### Directory & Paired Submodule Breakdown

| Parent | Sub-dirs | Flat child files | Largest child (LOC) |
| --- | --- | ---: | --- |
| `api` | - | 74 | `mcp` (1,179) |
| `app` | - | 1 | `pacing` (147) |
| `attach` | `client` (7) | 44 | `client` (1,878) |
| `bridge` | - | 10 | `config` (452) |
| `cli` | - | 14 | `dispatch_watch` (614) |
| `clipboard_image` | - | 3 | `source` (387) |
| `colon_command` | - | 69 | `execute_wm` (1,153) |
| `config` | - | 20 | `dotted` (384) |
| `daemon` | `transfer` (2) | 19 | `supervisor` (1,007) |
| `dos` | `backend` (11), `image` (17), `launch` (3) | 8 | `image` (3,793) |
| `editor` | - | 12 | `preview` (1,019) |
| `hosts` | - | 7 | `link` (448) |
| `input` | - | 73 | `mouse_wm` (1,078) |
| `integration` | - | 4 | `tests` (144) |
| `links` | - | 10 | `safety_tests` (422) |
| `pane` | `browser_canvas` (13), `video_canvas` (3) | 33 | `browser_canvas` (4,251) |
| `pty` | - | 12 | `writer` (325) |
| `secure_fs` | - | 1 | `private_secret` (213) |
| `speech` | - | 14 | `service` (330) |
| `stt` | - | 5 | `provider` (513) |
| `swarm` | - | 5 | `heal` (226) |
| `thin` | `gui` (7) | 17 | `gui` (1,838) |
| `tmux` | - | 9 | `reconnect` (385) |
| `traffic` | - | 7 | `meter` (746) |
| `ui` | `design` (6), `drawer` (6), `gui_font` (11), `gui_macos` (4), `tui_media_gfx` (2) | 86 | `gui_font` (4,388) |
| `vt` | - | 24 | `backend` (788) |
| `wm` | `director` (14), `dispatch` (5), `drawer` (13), `group_view` (5), `quick_terminal` (5), `registry` (9), `semantic` (18), `session_find` (5), `tool_registry` (6), `traffic_monitor` (2), `tray` (5), `wall` (10) | 184 | `director` (5,786) |

### Line-Budget Watchlist (`> 1000` / `> 1200` LOC)

| File | LOC | Status |
| --- | ---: | --- |
| `src/wm/layout_profile.rs` | 1,180 | WARN (> 1000) |
| `src/api/mcp.rs` | 1,179 | WARN (> 1000) |
| `src/wm/mod.rs` | 1,177 | WARN (> 1000) |
| `src/pane/mod.rs` | 1,170 | WARN (> 1000) |
| `src/colon_command/execute_wm.rs` | 1,153 | WARN (> 1000) |
| `src/vt/mod.rs` | 1,127 | WARN (> 1000) |
| `src/ui/help_catalog.rs` | 1,119 | WARN (> 1000) |
| `src/tmux/mod.rs` | 1,112 | WARN (> 1000) |
| `src/main.rs` | 1,097 | WARN (> 1000) |
| `src/pane/completion.rs` | 1,095 | WARN (> 1000) |
| `src/colon_command/parse_visual.rs` | 1,094 | WARN (> 1000) |
| `src/input/mouse_wm.rs` | 1,078 | WARN (> 1000) |
| `src/input/mod.rs` | 1,070 | WARN (> 1000) |
| `src/input/mouse.rs` | 1,063 | WARN (> 1000) |
| `src/action_tests.rs` | 1,056 | WARN (> 1000) |
| `src/pane/scroll.rs` | 1,038 | WARN (> 1000) |
| `src/wm/session.rs` | 1,032 | WARN (> 1000) |
| `src/ui/mod.rs` | 1,025 | WARN (> 1000) |
| `src/ui/drawer/navigator.rs` | 1,024 | WARN (> 1000) |
| `src/editor/preview.rs` | 1,019 | WARN (> 1000) |
| `src/daemon/supervisor.rs` | 1,007 | WARN (> 1000) |
| `src/wm/v2_runtime.rs` | 1,004 | WARN (> 1000) |

### Cross-Module Dependency Summary

| Module | Depends on (`crate::`) | Depended by |
| --- | --- | --- |
| `action` | `action_keys`, `colon_command`, `config`, `daemon`, `editor`, `hosts`, `links`, `pane`, `speech`, `stt`, `ui`, `wm` | `action_tests`, `api`, `attach`, `colon_command`, `command_registry`, `config`, `hosts`, `input`, `pane`, `thin`, `ui`, `wm` |
| `action_keys` | - | `action` |
| `action_tests` | `action`, `api`, `colon_command`, `config`, `editor`, `hosts`, `input`, `links`, `pane`, `pty`, `ui`, `wm` | - |
| `agent_guide` | `secure_fs` | `api`, `wm` |
| `api` | `action`, `agent_guide`, `app`, `attach`, `clipboard_image`, `colon_command`, `command_registry`, `config`, `daemon`, `editor`, `error`, `hosts`, `input`, `pane`, `pty`, `remote`, `secure_fs`, `stall_watchdog`, `stt`, `traffic`, `ui`, `version_info`, `vt`, `wm` | `action_tests`, `app`, `attach`, `bridge`, `cli`, `colon_command`, `daemon`, `dos`, `editor`, `hosts`, `input`, `integration`, `wm` |
| `app` | `api`, `error`, `input`, `pane`, `pty`, `stall_watchdog`, `tmux`, `traffic`, `ui`, `wm` | `api`, `attach`, `ui`, `wm` |
| `attach` | `action`, `api`, `app`, `clipboard_image`, `colon_command`, `daemon`, `error`, `input`, `links`, `pane`, `secure_fs`, `thin`, `ui`, `url_open`, `version_info`, `vt`, `wm` | `api`, `colon_command`, `daemon`, `input`, `pty`, `thin`, `ui`, `wm` |
| `bridge` | `api`, `cli`, `daemon`, `secure_fs`, `wm` | - |
| `cli` | `api`, `config`, `daemon`, `error`, `hosts`, `secure_fs`, `speech`, `thin`, `wm` | `bridge` |
| `clipboard` | `traffic` | `clipboard_image`, `colon_command`, `editor`, `input`, `pane`, `thin`, `ui`, `wm` |
| `clipboard_image` | `clipboard`, `secure_fs` | `api`, `attach`, `config`, `input`, `pane`, `thin` |
| `colon_command` | `action`, `api`, `attach`, `clipboard`, `config`, `daemon`, `dos`, `editor`, `error`, `ext_browser`, `fs_guard`, `hosts`, `input`, `links`, `pane`, `remote`, `secure_fs`, `speech`, `stt`, `swarm`, `thin`, `tmux`, `traffic`, `ui`, `version_info`, `vt`, `wm` | `action`, `action_tests`, `api`, `attach`, `command_registry`, `hosts`, `input`, `ui`, `wm` |
| `command_registry` | `action`, `colon_command`, `pane`, `ui` | `api` |
| `config` | `action`, `clipboard_image`, `error`, `hosts`, `input`, `pane`, `remote`, `secure_fs`, `stt`, `traffic`, `ui`, `url_open`, `vt`, `wm` | `action`, `action_tests`, `api`, `cli`, `colon_command`, `editor`, `error`, `hosts`, `input`, `remote_cli`, `thin`, `ui`, `wm` |
| `daemon` | `api`, `attach`, `pane`, `pty`, `secure_fs`, `thin`, `version_info`, `wm` | `action`, `api`, `attach`, `bridge`, `cli`, `colon_command`, `launcher`, `mcp_console`, `thin`, `ui`, `wm` |
| `dos` | `api`, `fs_guard`, `secure_fs`, `vt` | `colon_command`, `wm` |
| `editor` | `api`, `clipboard`, `config`, `fs_guard`, `secure_fs`, `wm` | `action`, `action_tests`, `api`, `colon_command`, `fs_guard_sites_tests`, `input`, `pane`, `ui`, `wm` |
| `error` | `config`, `input`, `launcher`, `secure_fs` | `api`, `app`, `attach`, `cli`, `colon_command`, `config`, `input`, `pane`, `pty`, `remote`, `remote_cli`, `thin`, `tmux`, `ui`, `vt`, `wm` |
| `ext_browser` | `links` | `colon_command`, `links`, `url_open`, `wm` |
| `fs_guard` | - | `colon_command`, `dos`, `editor`, `links`, `pane`, `pty`, `swarm`, `ui`, `url_open`, `wm` |
| `fs_guard_sites_tests` | `editor`, `links`, `pane`, `pty`, `swarm`, `ui`, `wm` | - |
| `fs_guard_tests` | - | - |
| `hosts` | `action`, `api`, `colon_command`, `config`, `remote`, `remote_cli`, `secure_fs`, `thin`, `vt`, `wm` | `action`, `action_tests`, `api`, `cli`, `colon_command`, `config`, `wm` |
| `input` | `action`, `api`, `attach`, `clipboard`, `clipboard_image`, `colon_command`, `config`, `editor`, `error`, `links`, `mcp_console`, `pane`, `pty`, `secure_fs`, `tmux`, `traffic`, `ui`, `vt`, `wm` | `action_tests`, `api`, `app`, `attach`, `colon_command`, `config`, `error`, `pane`, `thin`, `ui`, `wm` |
| `integration` | `api`, `secure_fs`, `wm` | - |
| `launcher` | `daemon`, `launcher_terminal`, `secure_fs`, `thin` | `error`, `thin`, `ui` |
| `launcher_terminal` | - | `launcher` |
| `lib` | - | - |
| `links` | `ext_browser`, `fs_guard`, `url_open` | `action`, `action_tests`, `attach`, `colon_command`, `ext_browser`, `fs_guard_sites_tests`, `input`, `pane`, `remote`, `thin`, `tmux`, `ui`, `url_open`, `vt`, `wm` |
| `main` | - | - |
| `mcp_console` | `daemon`, `ui`, `wm` | `input`, `ui`, `wm` |
| `pane` | `action`, `clipboard`, `clipboard_image`, `editor`, `error`, `fs_guard`, `input`, `links`, `pty`, `remote`, `secure_fs`, `tmux`, `traffic`, `vt` | `action`, `action_tests`, `api`, `app`, `attach`, `colon_command`, `command_registry`, `config`, `daemon`, `fs_guard_sites_tests`, `input`, `remote`, `tmux`, `ui`, `wm` |
| `pty` | `attach`, `error`, `fs_guard`, `secure_fs`, `traffic` | `action_tests`, `api`, `app`, `daemon`, `fs_guard_sites_tests`, `input`, `pane`, `thin`, `tmux`, `ui`, `vt`, `wm` |
| `remote` | `error`, `links`, `pane` | `api`, `colon_command`, `config`, `hosts`, `pane`, `remote_cli`, `thin`, `tmux`, `wm` |
| `remote_cli` | `config`, `error`, `remote`, `secure_fs`, `thin` | `hosts` |
| `secure_fs` | - | `agent_guide`, `api`, `attach`, `bridge`, `cli`, `clipboard_image`, `colon_command`, `config`, `daemon`, `dos`, `editor`, `error`, `hosts`, `input`, `integration`, `launcher`, `pane`, `pty`, `remote_cli`, `speech`, `stt`, `swarm`, `thin`, `ui`, `vt`, `wm` |
| `speech` | `secure_fs`, `stt` | `action`, `cli`, `colon_command`, `wm` |
| `stall_watchdog` | - | `api`, `app` |
| `stt` | `secure_fs`, `traffic` | `action`, `api`, `colon_command`, `config`, `speech`, `wm` |
| `swarm` | `fs_guard`, `secure_fs` | `colon_command`, `fs_guard_sites_tests`, `wm` |
| `thin` | `action`, `attach`, `clipboard`, `clipboard_image`, `config`, `daemon`, `error`, `input`, `launcher`, `links`, `pty`, `remote`, `secure_fs`, `tmux`, `ui`, `url_open`, `version_info`, `vt`, `wm` | `attach`, `cli`, `colon_command`, `daemon`, `hosts`, `launcher`, `remote_cli`, `ui` |
| `tmux` | `error`, `links`, `pane`, `pty`, `remote`, `traffic`, `vt`, `wm` | `app`, `colon_command`, `input`, `pane`, `thin`, `wm` |
| `traffic` | - | `api`, `app`, `clipboard`, `colon_command`, `config`, `input`, `pane`, `pty`, `stt`, `tmux`, `ui`, `vt`, `wm` |
| `ui` | `action`, `app`, `attach`, `clipboard`, `colon_command`, `config`, `daemon`, `editor`, `error`, `fs_guard`, `input`, `launcher`, `links`, `mcp_console`, `pane`, `pty`, `secure_fs`, `thin`, `traffic`, `version_info`, `vt`, `wm` | `action`, `action_tests`, `api`, `app`, `attach`, `colon_command`, `command_registry`, `config`, `fs_guard_sites_tests`, `input`, `mcp_console`, `thin`, `wm` |
| `url_open` | `ext_browser`, `fs_guard`, `links` | `attach`, `config`, `links`, `thin`, `wm` |
| `version_info` | - | `api`, `attach`, `colon_command`, `daemon`, `thin`, `ui` |
| `vt` | `error`, `links`, `pty`, `secure_fs`, `traffic` | `api`, `attach`, `colon_command`, `config`, `dos`, `hosts`, `input`, `pane`, `thin`, `tmux`, `ui`, `wm` |
| `wm` | `action`, `agent_guide`, `api`, `app`, `attach`, `clipboard`, `colon_command`, `config`, `daemon`, `dos`, `editor`, `error`, `ext_browser`, `fs_guard`, `hosts`, `input`, `links`, `mcp_console`, `pane`, `pty`, `remote`, `secure_fs`, `speech`, `stt`, `swarm`, `tmux`, `traffic`, `ui`, `url_open`, `vt` | `action`, `action_tests`, `api`, `app`, `attach`, `bridge`, `cli`, `colon_command`, `config`, `daemon`, `editor`, `fs_guard_sites_tests`, `hosts`, `input`, `integration`, `mcp_console`, `thin`, `tmux`, `ui` |

### Layer-DAG Compliance

PASS — no layer-DAG violations detected.
<!-- ARCH-MAP:END -->
