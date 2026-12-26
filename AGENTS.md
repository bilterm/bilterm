<!-- GSD:project-start source:PROJECT.md -->

## Project

**Bilterm**

Bilterm is a terminal user interface (TUI) multiplexer, shell wrapper, and terminal emulator written in Rust using Ratatui. Inspired by classic **IBM mainframe terminals** (such as the IBM 3270 where the command prompt sits at the top of the screen) and **classic DOS Borland Turbo Vision / Turbo C / Turbo Pascal windowing systems** (double-line box-drawing borders, drop shadows, classic blue/cyan/yellow/white CGA/VGA palettes, window numbers, and top/bottom menu/hotkey bars), Bilterm treats the **floating command prompt + underlying output canvas as a single composite terminal pane**. These composite terminal panes can be split horizontally and vertically, or stacked in z-order (shuffled top-to-bottom or raised selectively via keyboard or mouse), with full `tmux` integration/support.

**Core Value:** A responsive composite terminal pane (movable/resizable floating command prompt over a full-PTY output canvas that scrolls underneath) that can be split horizontally/vertically, stacked/shuffled in z-order via keyboard or mouse, and integrated seamlessly with `tmux`.

### Constraints

- **Tech Stack**: Rust + Ratatui — Required by project vision for fast, zero-cost TUI rendering and cross-platform terminal manipulation.
- **Platform Priority**: Linux first, macOS second, Windows third — Ensures rapid iteration on POSIX PTY semantics while keeping cross-platform abstractions (`portable-pty`, `crossterm`) clean from day one.
- **Compatibility**: Must cleanly handle interactive TUI programs (`vim`, `htop`, `ssh`) per composite pane via Alternate Screen detection, and coexist/integrate cleanly with `tmux`.

<!-- GSD:project-end -->

<!-- GSD:stack-start source:research/STACK.md -->

## Technology Stack

## Recommended Stack

### Core Technologies

| Technology | Version | Purpose | Why Recommended |
|------------|---------|---------|-----------------|
| **Rust** | `1.88+` (Edition 2024) | Systems language & memory-safe concurrency | Required by `tui-term 0.3.4+` and modern `ratatui 0.30` modular workspace crates; zero-cost abstractions keep multi-pane 60–120 FPS cell buffer compositing under <1ms per frame. |
| **`ratatui`** | `0.30.2` | Immediate-mode TUI rendering engine & cell buffer compositor | Standard Rust TUI framework. Its immediate-mode intermediate `Buffer` architecture (`frame.buffer_mut()`) allows rendering a pane's PTY canvas first, then rendering `widgets::Clear` + the floating command prompt directly on top, and finally applying post-processing shaders/cell mutations for IBM 3270 cross-hair cursors and z-order window stacking. |
| **`crossterm`** | `0.29.0` (with `event-stream`) | Cross-platform host terminal manipulation & input events | Pairs directly with `ratatui 0.30`. Provides unified raw mode, SGR mouse drag/click/scroll capture (`EnableMouseCapture`), Kitty keyboard protocol flags (`PushKeyboardEnhancementFlags`), bracketed paste, and Windows Console API / ConPTY host compatibility. |
| **`portable-pty`** | `0.9.0` | Cross-platform pseudoterminal (PTY) allocation & process management | Maintained by the WezTerm project. Abstracts POSIX `openpty`/`forkpty` on Linux and macOS alongside Windows `ConPTY` behind a single `PtySystem` trait (`MasterPty`, `Child`, `CommandBuilder`), satisfying Bilterm's Linux -> macOS -> Windows priority without platform-ifdef spaghetti. |
| **`alacritty_terminal`** + **`vte`** | `0.26.0` / `0.15.0` | Primary virtual terminal state machine, ANSI/VT100 parser, scrollback grid & DECSET tracking | Battle-tested terminal emulation core. Unlike simpler screen scrapers, `alacritty_terminal::Term` natively tracks `TermMode::ALT_screen` (DECSET 1049 for auto-hiding the floating prompt during `vim`/`htop`), `TermMode::BRACKETED_PASTE`, mouse reporting modes, semantic OSC 133 shell prompt/command-block markers, and fast ring-buffer scrollback reflow on H/V pane resize. *(See `vt100-ctt` + `tui-term` below for rapid Phase 1 prototyping).* |
| **`tokio`** | `1.44+` (`full` / `rt-multi-thread`, `sync`, `process`, `io-util`, `time`) | Asynchronous event loop, multi-PTY stream multiplexing & timers | Multiplexes N concurrent PTY reader threads/streams, `crossterm::event::EventStream`, `tmux -CC` control mode stdout streams, and cursor blink ticks (`tokio::select!`) into a single lock-free `mpsc` render loop without frame starvation. |

### Supporting Libraries

| Library | Version | Purpose | When to Use |
|---------|---------|---------|-------------|
| **`vt100-ctt`** + **`tui-term`** | `0.17.1` / `0.3.4` | Drop-in `PseudoTerminal` Ratatui widget & lightweight VT100 screen parser | Use if you want immediate out-of-the-box `PseudoTerminal` widget rendering in Phase 1 before writing a custom `alacritty_terminal::grid::Grid` -> `ratatui::buffer::Buffer` adapter, or as a lightweight reference implementation. (`vt100-ctt` is the active 2025/2026 continuation of the unmaintained upstream `vt100 0.16.2` crate; `atuin-vt100 0.19.1` is also viable). |
| **`tui-textarea`** (`tui-textarea-2` / `edtui`) | `0.10.x` (for `ratatui 0.30`) | Multi-line command input widget for each pane's floating prompt | Provides multi-line text editing, cursor movement, yank/paste, undo/redo, and line-wrapping inside a bounded `ratatui::layout::Rect` so the floating prompt can dynamically resize vertically without owning the whole terminal screen. |
| **`tree-sitter`** + **`tree-sitter-bash`** | `0.24+` / `0.23+` | Incremental AST parsing & live shell syntax highlighting | Highlights commands, flags, pipes, strings, and syntax errors in real time inside each pane's floating command editor with sub-millisecond incremental re-parsing on every keystroke. |
| **`nucleo-matcher`** | `0.3.x` | Lock-free/high-speed fuzzy matching (from Helix editor) | Powers interactive command history search (`Ctrl+R`) inside the floating prompt and quick pane/window switcher overlays. |
| **`tmux_interface`** + **`nom`** | `0.4.0` (or `1.0`) / `8.0.0` | Tmux CLI command builder & `tmux -CC` control mode protocol parser | `tmux_interface` wraps standard `tmux` CLI invocations (`list-panes`, `split-window`, `send-keys`), while `nom` parses asynchronous `%output %pane_id`, `%layout-change`, and `%window-add` notifications emitted by `tmux -CC` control mode. |
| **`serde`** + **`toml`** | `1.0+` / `0.8+` | Configuration & layout serialization | Parses `~/.config/bilterm/config.toml` for IBM 3270 phosphor themes (green/amber/monochrome), cursor style defaults, keybindings, and saved composite pane layouts. |
| **`cassowary`** / `ratatui::layout` | Built-in (`0.30`) | Constraint-based H/V split tree & floating overlay geometry | Built into `ratatui::layout`. Use binary space partitioning (BSP tree of `Direction::Horizontal` / `Direction::Vertical` splits) for tiled panes, and explicit `Rect` intersection/clamping for stacked z-order panes and per-pane floating prompts. |
| **`color-eyre`** + **`tracing`** + **`tracing-appender`** | `0.6+` / `0.1+` / `0.2+` | Panic hooks (restoring raw mode) & non-blocking file logging | Critical for TUI development: `tracing` must write to a background file (`bilterm.log`) because `stdout`/`stderr` are owned by the alternate screen; `color-eyre` restores terminal state (`DisableMouseCapture`, leave raw mode) before printing crash backtraces. |
| **`insta`** | `1.42+` | Snapshot testing for `ratatui::backend::TestBackend` | Captures deterministic ASCII/ANSI snapshots of composite panes, floating prompt occlusion, z-order stacking, and IBM 3270 OIA status bars in CI without needing a real TTY. |

### Development Tools

| Tool | Purpose | Notes |
|------|---------|-------|
| **`cargo-nextest`** | Fast parallel test runner | Essential for running PTY integration tests (`portable-pty` shell spawning + `TestBackend` snapshot assertions) in isolated processes. |
| **`tokio-console`** | Async task & channel inspector | Diagnoses backpressure or stalled PTY reader tasks when high-throughput commands (`cat hugefile`, `yes`) flood a pane. |
| **`vttest`** / **`esctest`** | VT100/ANSI escape sequence compliance suite | Run inside a Bilterm composite pane to verify cursor addressing, alternate screen switching (`DECSET 1049`), and color rendering. |

## Installation

# Cargo.toml (Rust 2024 Edition, MSRV 1.88+)

# Core TUI & Terminal Manipulation

# Cross-Platform PTY & Terminal Emulation State Machine

# Optional rapid-prototyping widget layer:

# Floating Command Prompt Editor, Syntax Highlighting & Fuzzy History

# Async Runtime & Channels

# Tmux Integration & Control Mode Parsing

# Configuration, Error Handling & Diagnostics

## Architecture & Rationale for Bilterm's Core Mechanics

### 1. Composite Pane Rendering & Floating Overlays (`ratatui 0.30`)

- **Why `ratatui` works best here:** Ratatui renders into an in-memory 2D grid of `Cell` structs (`ratatui::buffer::Buffer`) before diffing and flushing to `crossterm`.
- **Layering within a Composite Pane:**

### 2. IBM 3270 Mainframe Aesthetics & Cross-Hair Cursors

- Hardware terminal cursors only support a single coordinate and cannot draw a full-row + full-column cross-hair confined to an individual split pane.
- Using `ratatui::buffer::Buffer`, Bilterm can render a **software cross-hair cursor** per active pane by iterating over all cells in `pane_rect` sharing `cursor_x` (vertical hair) or `cursor_y` (horizontal hair) and mutating their `Style` (e.g., phosphor green underline/dim background tint `#003300` or amber `#331900`), while applying `Modifier::REVERSED` or custom block glyphs (`█`, `▯`, `_`, `▏`) at `(cursor_x, cursor_y)`.

### 3. Virtual Terminal Emulation (`alacritty_terminal` vs `vt100-ctt`)

- **`alacritty_terminal 0.26` (Recommended Primary):** Gives direct programmatic access to `TermMode` bitflags (`ALT_SCREEN`, `SHOW_CURSOR`, `APP_CURSOR`, mouse modes), damage tracking (only re-rendering changed cells), large scrollback history with line-wrapping reflow on resize, and custom `vte::Perform` hooks to intercept OSC 133 semantic prompt sequences (`\x1b]133;A\x07` through `D`) for **Command Block Separation** (jumping between prior commands in scrollback).
- **`vt100-ctt 0.17.1` + `tui-term 0.3.4` (Prototyping Alternative):** Extremely simple API (`parser.process(&bytes)`, `parser.screen().alternate_screen()`). Great for a Day-1 spike, but lacks `alacritty_terminal`'s text reflow on horizontal split resize and OSC 133 extensibility. Wrap the terminal emulator behind an internal `TerminalBackend` trait so either can be swapped cleanly.

### 4. Cross-Platform PTY + Async Event Loop (`portable-pty` + `tokio`)

- `portable-pty` readers (`MasterPty::try_clone_reader()`) use blocking OS reads (particularly on Windows ConPTY pipes and macOS kqueue/dev-ptmx).
- **Standard Pattern:** Spawn a dedicated `tokio::task::spawn_blocking` reader thread per composite pane that reads 4KB–64KB chunks from `portable-pty` and forwards them over a bounded `tokio::sync::mpsc::channel` to the state coordinator, ensuring bursts of PTY output (`find /`) never block UI input events or panic async runtimes on Windows/macOS.

### 5. Dual-Mode `tmux` Integration

- **Mode A — Running *inside* `tmux` (`$TMUX` detected):** Query and enable `allow-passthrough on` via `tmux_interface` where needed, forward outer resize/focus events, and default Bilterm's prefix key (e.g., `Ctrl+A` or `Alt+Space` or 3270 `Attn`/`PA1` mapped keys) so `Ctrl+B` passes cleanly to `tmux` (or vice versa).
- **Mode B — Controlling `tmux` as a backend (`tmux -CC` control mode):** Spawn `tmux -CC new-session` or `attach` via `tokio::process::Command`, parse line-oriented `%output %pane_id <octal-escaped-bytes>` and `%layout-change` events using `nom 8.0`, and pipe each `%pane_id` byte stream into its corresponding Bilterm `CompositePane` VT parser. This gives Bilterm instant `tmux` session persistence across SSH disconnects while retaining Bilterm's local floating command prompt per pane!

## Alternatives Considered

| Recommended | Alternative | When to Use Alternative |
|-------------|-------------|-------------------------|
| **`alacritty_terminal 0.26`** | **`vt100-ctt 0.17.1`** + **`tui-term 0.3.4`** | Use `vt100-ctt` + `tui-term` in Phase 1 if you want a 50-line working PTY canvas before implementing custom scrollback reflow and OSC 133 command-block tracking. |
| **`tui-textarea-2 0.10`** | **`edtui`** (`0.9+`) | Use `edtui` if users specifically want modal Vim-first keybindings inside the floating command prompt out of the box rather than Emacs/Readline-style shell bindings. |
| **`tree-sitter 0.24`** | **`syntect 5.2+`** | Use `syntect` if you want TextMate grammar highlighting for dozens of languages inside scrollback previews; `tree-sitter-bash` is faster and more accurate for live shell command input. |
| **`portable-pty 0.9.0`** | **`pty-process 0.5`** / **`rustix-openpty`** | Only if Windows support were dropped permanently. Since Windows (`ConPTY`) is a stated Phase 3 target, `portable-pty` is mandatory. |

## What NOT to Use

| Avoid | Why | Use Instead |
|-------|-----|-------------|
| **`reedline`** or **`rustyline`** | They assume exclusive ownership of the host terminal's raw mode, cursor position, and `stdout` stream. Calling `reedline.read_line()` inside a `ratatui` draw loop corrupts the screen buffer and blocks multi-pane rendering. | **`tui-textarea` (`tui-textarea-2`)** rendered into a `ratatui::layout::Rect` buffer widget, paired with **`tree-sitter-bash`** and **`nucleo-matcher`**. |
| **Unmaintained `tui-rs`** | Archived in 2023; lacks `Buffer` compositing ergonomics, `Clear` widget fixes, and modern `crossterm` support. | **`ratatui 0.30.2`** |
| **Unmaintained upstream `vt100` (`0.16.2`)** | Upstream lags on modern CSI/OSC sequences and `ratatui 0.30` trait bounds, causing panics on malformed UTF-8 or modern TUI sequences inside sub-panes. | **`alacritty_terminal 0.26.0`** (or **`vt100-ctt 0.17.1`** if using `tui-term`). |
| **`termion` or `termwiz` as host backend** | `termion` is Unix-only (breaks Windows target). `termwiz` has weaker integration with third-party `ratatui` widget ecosystems than `crossterm`. | **`crossterm 0.29.0`** |
| **Direct async `tokio::fs::File` wraps on PTY master FDs** | Fails or deadlocks on macOS (`kqueue` does not poll `/dev/ptmx` identically to Linux `epoll`) and Windows (`ConPTY` uses anonymous/named pipes). | **`portable-pty 0.9.0`** wrapped in dedicated `tokio::task::spawn_blocking` reader loops feeding a bounded `tokio::sync::mpsc` channel. |

## Stack Patterns by Variant

- Spawn local shells (`$SHELL` / `pwsh.exe`) via `portable-pty` per `CompositePane`.
- When user submits a command in the Floating Command Prompt, write `command + "\n"` to that pane's `MasterPty` writer; when the pane enters `ALT_SCREEN` (DECSET 1049) or Raw Passthrough mode, forward keystrokes directly to `MasterPty` and auto-hide the floating prompt.
- Replace local `portable-pty` spawning with a single `tokio::process::Command::new("tmux").arg("-CC")` bridge.
- Route floating command prompt submissions via `tmux send-keys -t %pane_id` and feed `%output %pane_id` streams into the pane's `alacritty_terminal::Term` state machine.
- Emit `\x1bPtmux;\x1b...\x1b\\` passthrough sequences when necessary, enable `focus-events` and SGR mouse passthrough, and expose a status indicator in the IBM 3270 Operator Information Area (OIA) bottom bar showing outer `tmux` coexistence state.

## Version Compatibility

| Package A | Compatible With | Notes |
|-----------|-----------------|-------|
| `ratatui@0.30.2` | `crossterm@0.29.0` | `ratatui 0.30` re-exports compatible backend traits for `crossterm 0.29`. Pin both to avoid duplicate `crossterm` versions in `Cargo.lock`. |
| `tui-term@0.3.4` | `ratatui@0.30.x`, `vt100-ctt@0.17.1` | Requires Rust `1.86.0+` MSRV. |
| `tui-textarea-2@0.10.x` | `ratatui@0.30.x` | Use `tui-textarea-2` package alias in `Cargo.toml` if upstream `tui-textarea` has not bumped its `ratatui-core 0.30` peer dependency. |
| `alacritty_terminal@0.26.0` | `vte@0.15.0` | Always use the exact `vte` version re-exported by `alacritty_terminal::vte` to avoid trait version mismatches on `vte::Perform`. |

## Sources

- `crates.io/crates/ratatui` — Verified `0.30.2` modular release and `crossterm 0.29.0` pairing (HIGH confidence)
- `crates.io/crates/portable-pty` — Verified `0.9.0` WezTerm cross-platform PTY abstraction for Linux/macOS/Windows ConPTY (HIGH confidence)
- `crates.io/crates/alacritty_terminal` — Verified `0.26.0` release (April 2026) and `TermMode::ALT_SCREEN` / `Grid` capabilities (HIGH confidence)
- `crates.io/crates/tui-term` & `vt100-ctt` — Verified `tui-term 0.3.4` (MSRV 1.86) and `vt100-ctt 0.17.1` Ratatui widget ecosystem compatibility (HIGH confidence)
- `crates.io/crates/tui-textarea-2` & `tmux_interface` — Verified `0.10.x` and `0.4.0` versions for multi-line Ratatui input and tmux CLI control (HIGH confidence)

<!-- GSD:stack-end -->

<!-- GSD:conventions-start source:CONVENTIONS.md -->

## Conventions

> **Full Engineering & Agent Reference:** Always consult [`docs/DEVELOPER_AND_AGENT_GUIDE.md`](docs/DEVELOPER_AND_AGENT_GUIDE.md), [`docs/LESSONS_LEARNED_COMPOUNDED.md`](docs/LESSONS_LEARNED_COMPOUNDED.md), and [`docs/AGENT_AUTONOMY_AND_PERMISSIONS.md`](docs/AGENT_AUTONOMY_AND_PERMISSIONS.md) before modifying state, keybindings, commands, security boundaries, or agent execution permissions.

1. **Module & Function Size Ceilings (`ARCH-R04`, `ARCH-R01`)**:
   - Every Rust source file under `src/**/*.rs` SHOULD target **~800–1000 lines** (soft goal; test backstop 1200). The aim is modular, understandable, maintainable code: split into cohesive submodules (`foo/mod.rs` + children) when it makes sense, not to satisfy a fixed threshold.
   - `src/input/mod.rs::handle_wm_key_event` MUST remain **`<= 80` lines**; all keyboard shortcuts live in declarative `KeyBinding` tables in `src/input/keymap.rs`.
2. **Unified `Action` Dispatch (`ARCH-R01`)**:
   - Every user-triggerable operation (leader chord, global/pane shortcut, `:colon` command, Fuzzy Command Palette item, top menu bar action, JSON-RPC `"wm.command"`/`"command.execute"`, MCP tool, or TOML Playbook `colon` step) MUST lower to `crate::action::Action` (`pub type ColonCommand = crate::action::Action;`) and execute through `WindowManager::apply(&mut self, action: Action) -> ActionResult`.
   - Every new `Action` variant MUST be covered in `src/action.rs::tests::every_action_is_reachable_from_keymap_colon_or_rpc`.
3. **Encapsulated State Invariants (`ARCH-R02`)**:
   - Never make `WindowManager` topology fields (`panes`, `layout`, `z_order`, `focused_pane_id`, `zoomed_pane_id`, `modal`, `workspace_recorder`) or `CompositePane` internal fields (`prompt`, `vt_worker`, `line_discipline`, `mode`, `focus`) `pub`.
   - Pane removal MUST go exclusively through `WindowManager::remove_pane(id)` (`debug_assert!` verifies post-conditions across `panes`, `layout`, `z_order`, `focused_pane_id`, and `zoomed_pane_id`).
   - Command submission MUST go exclusively through `CompositePane::submit_command(&mut self) -> Result<Option<SubmittedCommand>>`.
   - Overlays are mutually exclusive via `Modal` (`None`, `Help`, `CommandPalette`, `Inspector`, `TopMenu`); intra-pane focus is mutually exclusive via `Focus` (`FloatingPrompt`, `RawPassthrough`, `HistoryPopup`, `CopyMode`).
4. **Filesystem & Credential Confinement (`SEC-R01..04`)**:
   - All runtime state, session TOMLs, history exports, `.cast` recordings,Unix RPC sockets, and snapshots MUST use `src/secure_fs.rs` (`ensure_private_dir` `0700`, `write_private_file_atomic` `0600`, `validate_safe_name` rejecting `..`, `/`, `\`, NUL).
   - Never pass secrets on CLI argv; use `--token-file <path>` (`0600`).
5. **Context Window & Token-Efficiency Discipline (`PERF-CTX-01..03`)**:
   - **Compact Between Tasks**: Recommend or run `/compact` after updating `.planning/CHECKPOINT.md` when switching between major tasks so tool turns do not replay large historical contexts.
   - **Quiet Cargo Flags (`-q` / `--quiet`)**: Always pass `-q` (`cargo build -q`, `cargo clippy -q --all-targets -- -D warnings`, `cargo test -q`) to suppress routine `Compiling ...` and `test ... ok` lines (~90% token reduction).
   - **Scripted Verification (`scripts/verify.sh`) — default gate**: one command, one output line. `PASS <passed>/<total> <secs>s` means done: do NOT read logs. `FAIL <n>/<total>: clippy t:foo -> ...` means read only `target/verify/<stage>/fail.txt` (<=40 lines), then `target/verify/<stage>/log` if still unclear. Result tree: `target/verify/STATUS` (PASS|FAIL), `summary.tsv` (stage, status, secs), `<stage>/{status,fail.txt,log}`. Flags: `--quick` (clippy+unit), `--failed` (rerun only failures), `--only <stage>...`, `--list`, `--status` (re-read last result, no run). Stages are one per `tests/*.rs` (`t:<name>`) plus `clippy`, `unit`; `fmt` is opt-in (legacy drift). New test suites get picked up automatically; new gates (security, perf, arch) go in as new stages in the same script with the same file contract. Never run bare `cargo test` and read its output when this script covers it. On Windows use `pwsh scripts/verify.ps1` (same line, same files). CI fan-out: `--integration` (every `tests/*.rs`, no clippy/unit) and `--shard K/N`. Skipped or ignored tests are listed in `target/verify/skips.txt`. Coverage has the same contract: `scripts/coverage.sh` prints `PASS coverage N%` or `FAIL coverage N%: <module> X%<floor%` against `.github/coverage-floor.txt` (details in `target/coverage/summary.md`; `--gaps`, `--update-floor`). New integration tests use `tests/common/mod.rs` (isolated env, deadlines instead of sleeps, visible skips); see `docs/TEST_COVERAGE.md` section 8. **Merge gate is local**: hosted GitHub Actions are manual-only, so run `scripts/ci-local.sh` (build + Windows type-check (SKIP without `rustup target add x86_64-pc-windows-msvc`) + full verify + goldens + cargo-deny + N-1 live hand-over via `scripts/handover-n1.sh`, build cached under `$CARGO_TARGET_DIR/n1`, SKIP on Windows or an unbuildable tag; `--quick` drops N-1, `--coverage`) before pushing or merging, and do not push to "see if CI passes".
   - **Worktree Storage**: create worktrees with `scripts/worktree.sh new <name> [branch]`, not under `/tmp` (quota'd tmpfs; a full test build is ~9G even with reduced debug info). Roots come from `git config bilterm.worktreeRoot` / `bilterm.targetRoot` (machine-local). Existing worktree out of space: `scripts/worktree.sh relocate-target`.
   - **Delegate Build/Test Loops to `flash` Subagent**: Run multi-step `cargo build -q` / `cargo clippy -q` / `cargo test -q` verification loops inside an isolated `flash` subagent (`invoke_subagent` with `Model: "flash"`) so compiler/test logs never bloat the main conversation history.
6. **Surface Uniformity (`UNI-R01`)**: every functionality MUST be reachable on every surface, with the same behaviour:
   - **Mouse**: a click (or drag/wheel where natural) path, in GUI and TUI.
   - **Keys**: a key sequence that works in both GUI mode and TUI (terminal) mode, declared in a `KeyBinding` table (leader chord if no free global chord).
   - **Commands**: a `:` colon command, a palette entry, a help line, and RPC/HTTP/MCP/`bilterm ctl` access (existing write gate applies), all lowering to `Action` via `WindowManager::apply`.
   - A feature is not done until a parity test shows all paths reach the same `Action`/state; a deliberate exception needs an entry with a reason in the exclusion table (palette parity) or the plan's `uniformity_exceptions`. New phases list the mouse, key, command and API path for each capability in their success criteria.
<!-- GSD:conventions-end -->

<!-- GSD:architecture-start source:ARCHITECTURE.md -->

## Architecture

Bilterm is organized as a cycle-free modular DAG under `src/` (`vt` / `config` / `theme` / `tmux` / `util` → `pane` → `wm` → `action` / `colon_command` / `input` → `api` / `app` → `lib` / `main`):

- **`src/action.rs` & `src/colon_command/{mod,parse,execute,complete}.rs`**: Canonical `Action` enum (`60+` variants), `:colon` parser, `WindowManager::apply(Action)` executor (`execute_colon_command`), and `<Tab>` completion.
- **`src/input/{mod,keymap,modal,mouse,normalize}.rs`**: Declarative keymap tables (`DEFAULT_LEADER_BINDINGS`, `DEFAULT_GLOBAL_BINDINGS`, `DEFAULT_PANE_BINDINGS`), dual `Ctrl+B`/`Ctrl+X` leader with `$TMUX` fallback and held-`Ctrl` normalization, modal key handlers, SGR mouse routing, and macOS `Option`-as-`Alt` normalization.
- **`src/pane/{mod,prompt,prompt_editor,render,overlays,discipline,completion,selection,hints}.rs`**: `CompositePane` (combining `OutputCanvas`, `FloatingCommandPrompt`, and 3270 `OiaStatusBar`), 3-signal `!ECHO LOCK` + `asciinema` `force_command_prompt` override, `DECSET 1049` alternate screen auto-hide, Vi copy mode, and QuickSelect field hints.
- **`src/wm/{mod,layout_tree,render,shaders,palette,session,fleet}.rs`**: Multi-pane BSP `SplitNode` tiling, Z-order `z_order: Vec<PaneId>` cascade, Guake drop-down pane, 3-pass Ratatui compositor + CRT/cross-hair/spotlight/focal-zoom shaders, and `WorkspaceRecorder` whole-workspace `.cast` recording.
- **`src/vt/{mod,worker,snapshot,parser,graphics,recording}.rs`**: Dedicated `portable-pty` reader + `alacritty_terminal 0.26` worker thread publishing immutable `Arc<GridSnapshot>` frames via `tokio::sync::watch` (60 FPS flood immunity), Kitty/Sixel graphics, and Asciicast v2 `.cast` recorders (`SessionRecorder` & `WorkspaceRecorder`).
- **`src/api/{mod,rpc,mcp,playbook,gui_renderer}.rs`**: JSON-RPC 2.0 server/client, native MCP `2024-11-05` stdio server, TOML automation playbooks, and headless `.ppm` renderer.
- **`src/wm/registry/{mod,types,live,rank,capture,saved,remote}.rs` & `src/pane/redact.rs`**: The Find registry behind `:find` / `Ctrl+Alt+F` (Phase 50.1). Live rows, fuzzy ranking, the bounded command ring, saved-session and `history.log` reads (all masked on read), SSH/tmux transport facts, and the secret-looking command classifier (`classify`). Results carry `source` and a masked count; secret text is never stored or serialised. See [user guide chapter 12](docs/user-guide/12-find-registry-and-history.md).
- **Phase 50.1 Find surface**: `src/colon_command/{parse_find,execute_find}.rs` (`:find` grammar and executor), `src/wm/find_cmd.rs` (WM-side Find ops), `src/input/find_modal.rs` (Find modal keys), `src/ui/find_ui.rs` (Find modal render), `src/pane/capture.rs` (per-pane command capture outbox types), and the `find.agents` / `find.sessions` / `find.history` RPC methods in `src/api/rpc.rs`.
- **Keyboard ownership of the side windows** (`FOCUS-01`): `src/wm/keyboard_focus.rs` is the only place that lists the focusable windows (`KeyboardOwner`, `WindowManager::keyboard_owner|take_keyboard|release_keyboard|settle_keyboard_owner|keyboard_focus_ring`, `FocusOp` -> `Action::KeyboardFocus`; `:focus all [prev]` = `Ctrl+Alt+X` / `Ctrl+Alt+Z` (any terminal; `Ctrl+Alt+Tab` / `Ctrl+Alt+Shift+Tab` on kitty/GUI) walks panes then the ring; `Ctrl+Tab` / `Ctrl+Shift+Tab` = `DeckNext` / `DeckPrev`). `apply` and the pointer wrapper settle to one owner; new windows add a `KeyboardOwner` variant instead of blur lists. `src/input/focus_keys.rs` (cycle chord `Ctrl+Alt+O`, key dispatch by owner, `handle_wm_mouse_event` wrapper), `src/colon_command/parse_focus.rs` (`:focus cycle [prev]|pane|<window>`), `src/ui/kbd_badge.rs` (`KBD:<WINDOW>` status badge). Esc in a non-modal side window is its `Blur` op (never closes); a row click / Enter in the AGENTS list or the drawer hands the pane the keyboard and leaves the window open (`drawer_jump_to_selected`; `Space` / `:drawer raise` raises without handing over). `KBD:DRAWER` and the inactive pane are shown except for the Classic drawer style in the Legacy/`:modern`/`:liquid` looks (`drawer_focus_chrome_pinned`, classic goldens). Tests: `tests/side_window_focus.rs`, `tests/drawer_keyboard_handover.rs`. See [user guide chapter 11](docs/user-guide/11-navigator-sidebar-and-agent-traffic.md#keyboard-focus-of-the-side-windows).
- **UI choice (thin-client PR 10, `src/thin/mod.rs` `choose_with_default`/`DEFAULT_UI`)**: a bare `bilterm` (or only `-c FILE`) is the thin client on Unix and the in-process UI on Windows; `--in-process` / `ui_mode = "in-process"` force the old UI, `--thin` / `ui_mode = "thin"` the thin one; any other arg keeps in-process. Real-binary tests that need the in-process UI must pass `--in-process` (or a session flag such as `--tui`), never rely on a bare launch.
- **GUI thin client (PR 11, opt-in `bilterm --thin-gui` or config `gui_ui_mode = "thin"` on a bare GUI launch; Linux/X11 and macOS windows)**: selection `src/thin/mod.rs` `choose_gui_with_default`/`gui_selected`/`DEFAULT_GUI_UI` (in-process until the soak; flipping it needs owner approval; `--in-process` wins over `--thin-gui` and the config); user guide chapter 19; shared front-end-agnostic session core `src/thin/session_core.rs` (`LinkState`, `HostSink`, `ReconnectUi`, `reconnect`, `bye`/`lost`; used by both `src/thin/session.rs` (terminal) and `src/thin/gui/session.rs` (GUI, talks to the window over `ToWindow`/`FromWindow` channels, tests with a fake `WindowSink` in `src/thin/gui/session_tests.rs`)). Windows: `src/ui/gui_font/linux_x11/thin_x11.rs` (X11), `src/ui/gui_macos/thin_cocoa.rs` + AppKit-free `src/thin/gui/mac_core.rs` (macOS); paint prep `src/thin/gui_paint.rs` (headless tests `src/thin/gui_paint_tests.rs`, measurements `gui_thin_spike_measure` `#[ignore]`); canvases take `GuiFontPrefs` (`src/ui/gui_font/prefs.rs`). Spike, decisions and port plan: `docs/plans/gui-thin-client-spike.md`.
- **Session-host attach (P2, `src/attach/**`)**: sibling socket `host-<name>.attach.sock` (0600, peer-uid checked) served by `--headless --host-ptys --attach`; client is `bilterm attach <host|sock> [--ro]` (`src/attach/client/`). Read surfaces: `:daemon attach`, `attach.clients`, MCP `attach_clients`. Kick: `:daemon attach kick <id>|--ro`, `attach.kick`, MCP `bilterm_daemon` `attach_kick` (`DaemonSupervisorOp::AttachKick`; refused for attach-origin `Act`). Live session transfer (unix, `docs/plans/session-handover-spike.md`): `src/daemon/transfer/{mod,wire}.rs` (protocol over `host-<name>.xfer.sock` / `.takeover.sock`, `0600`, same-uid), `src/wm/session_transfer.rs` (stage / commit / rollback / install), `src/pane/handover.rs` (release, export, rebuild a pane), `src/pty/handover.rs` (`release` / `reclaim` / `adopt`, `child_watch.rs`); `DaemonSupervisorOp::{SessionTransfer, RestartLive}` -> `:daemon transfer|restart --live`, `:session transfer`, RPC `session.transfer` / `daemon.restart`, MCP `bilterm_daemon` `session_transfer|restart`, CLI `bilterm daemon transfer|restart --live`, `--takeover` start-up flag (`src/daemon/restart_live.rs`); tests `tests/{session_transfer,daemon_restart_live,pty_handover}.rs`. Limits in `src/attach/limits.rs`. Host log `<runtime>/logs/host-<name>.log` (`src/daemon/hostlog.rs`, written by the supervisor, read by `bilterm daemon logs`); thin-client skew/restart notices `src/thin/skew.rs`. Thin-client transports (`--remote HOST` via `ssh ... bilterm attach-proxy`, `--socket PATH`): `src/thin/{transport,connect}.rs`; e2e `tests/thin_remote_e2e.rs` (`--remote` via `BILTERM_REMOTE_COMMAND="<bilterm> attach-proxy"`, no ssh). Real-PTY smoke: `scripts/attach_smoke.py` (local only). `DaemonRequest::Attach/Detach` stay the in-process `:mcp attach` model and are NOT the wire protocol. See [user guide chapter 15](docs/user-guide/15-attaching-to-a-session-host.md).
- **Phase 64-03 Traffic Monitor window** (TMON-03..05): `src/wm/traffic_monitor{,_geometry}.rs` + `traffic_monitor/data.rs` (state, `TrafficMonitorOp`, geometry, snapshot JSON), `src/ui/traffic_monitor_{ui,gui}.rs`, `src/input/traffic_monitor{,_keys}.rs` (`Ctrl+Alt+T`, Leader `$`), `src/colon_command/parse_traffic.rs` (`:traffic`, `:netmon`), `src/api/rpc_traffic.rs` (`traffic.snapshot|history|window|reset|config`) and MCP tool `bilterm_traffic` (MCP lists 27 tools: Phase 70 appended `bilterm_agent_control`). See [user guide chapter 13](docs/user-guide/13-traffic-monitor.md).
- **Tabbed layout** (`WorkspaceLayoutMode::Tabbed`): `src/wm/tabbed.rs` (mode names/cycle, lenient `Deserialize` so unknown saved values load as `Tiled`, `tab_order` = `ordered_pane_ids`, `tab_bar_rect`, `with_hidden_tab_rects` keeps hidden PTYs at the content size, `select_tab`/`step_tab`), `src/ui/tab_bar.rs` (shared layout + hit-test + render), `src/input/tab_bar_mouse.rs` (one call from `input/mouse.rs`). `:layout tabbed`, `:tab <n>` (`Action::TabSelect`), Window mode `b`, `default_layout_mode` config. Tests: `src/wm/tabbed_tests.rs`.
- **Pane-mail envelope** (`src/wm/pane_mail.rs`, `src/ui/pane_mail_ui.rs`, `[ui] pane_mail_indicator|pane_mail_flash` in `src/config/ui.rs`): closed envelope (blinking ~1 Hz) on a pane title while another session / tool / agent has messaged it, open envelope once read, ASCII `[M]`/`[m]` with the `ascii`/`cp437` glyph packs. State is private on `WindowManager`; set only at the choke points `record_traffic_with` (non-`User` `Exec`/`Keys` to a pane: `pane.send`, `pane.send_keys`, `find send` over RPC/MCP/CLI), `pane_input_bytes` (attach) and agent mail `Send`/`Broadcast`. Local typing never sets it. Read by focus dwell (1 s), local keypress, `:mail ack [pane|all]` (`Action::PaneMail`), `pane.mail_ack`; `:mail status`, `pane.mail_state` and the `mail` object in `pane.list`/`workspace.status`; MCP `bilterm_agent_control` `pane_mail_state|pane_mail_ack`; CLI `bilterm pane mail|mail-ack`. Tests: `tests/pane_mail_envelope.rs`, `src/wm/pane_mail_tests.rs`.
- **Remote origin badge** (`src/wm/pane_origin.rs`): `WindowManager::pane_origin(id)` derives `local|ssh|tmux-link|attach-client|remote-daemon|other` (+ host) from `remote_target`, the tmux link bridge and the fleet; unknown is local. Shown as text tag `[R:host]` (glyph only in unicode packs) on the pane title, drawer rows and OIA status line (`sync_origin_badges` -> `CompositePane::origin_badge`); `:remote status [pane]`, RPC `remote.status`, `remote` field of `pane.list`/`workspace.status`, `bilterm pane remote`, MCP `agent_control action=remote_status`. The attach client status line shows `[R:host]`.
- **Remote tmux manager (multi-remote ssh-tmux)** (`docs/plans/remote-tmux-manager.md`, [chapter 17](docs/user-guide/17-remote-tmux-manager.md)): `src/wm/tmux_slots.rs` (active link record + parked `LinkSlot`s swapped in per operation via `with_slot`; `tick_tmux_link` ticks every slot; `link_views()` for read-only access: never read `tmux_link`/`tmux_bridge` directly for a pane that may belong to another remote), `src/tmux/inventory.rs` (pure session/window parse, name validation, tmux command builders), `src/wm/tmux_manage{,_cmd}.rs` (`RemoteTmuxOp` -> `Action::RemoteTmux`, executor, inventory pump; inventory is only requested on demand), `src/wm/tmux_tree.rs` (remotes > sessions > windows read model shared by every surface), `src/wm/tmux_manager.rs` + `src/ui/tmux_manager_ui.rs` + `src/input` (manager window `Modal::TmuxManager`), `src/colon_command/{parse,execute}_tmux.rs` (`:tmux`), `src/api/rpc_tmux.rs` (`tmux.list|op`), MCP `bilterm_tmux`, CLI `src/cli/tmux_cmd.rs`. Chords `Ctrl+Alt+Q` / `Ctrl+Alt+C` (leader keyspace is full). Tests: `tests/remote_tmux_manager.rs`, `tests/remote_tmux_surfaces.rs`, `tests/tmux_manager_window.rs`.
- **Phase 70 Mission Control HUD, replay and watchdog** (HUD-01..04): `src/wm/agents_hud_cmd.rs` (`HudOp`/`ReplayOp`/`WatchdogOp` -> `Action::AgentsHud|AgentsReplay|AgentsWatchdog`), `src/wm/agents_hud{,_feed}.rs` (state, ops, shared `agent_approve_pane`, poll-tick feed) over the models `mission_control_hud.rs`, `turn_replay.rs`, `agent_watchdog.rs`; `src/ui/agents_hud_ui.rs`, `src/input/agents_hud.rs` (leader `*`; `A` is the AGENTS list), `src/colon_command/{parse,execute}_agents_hud.rs` (`:agents hud ...`, `:agent replay <pane>`, `:agents watchdog`), `[agents.watchdog]` in `src/config/agents.rs`, `src/api/{rpc_agent_hud,agents_hud_json}.rs` (`agent.hud|replay|watchdog`), MCP `bilterm_agent_control`, CLI `bilterm agent hud|replay|watchdog`. HUD never resizes a PTY; Diff is a status-only gap until a Phase 69 `:swarm review` surface exists. Parity matrix: `tests/phase70_agent_swarm_parity.rs` (Phases 68/69 listed as ignored gaps).
- **Chat bridge CB0** (`docs/plans/chat-bridge-discord-slack.md` section 4, no network): `agent.interrupt` -> `Action::AgentInterrupt` (`src/wm/agent_interrupt.rs`, `:agent interrupt [PANE]`, CLI `bilterm agent interrupt`, MCP `bilterm_agent_control action=interrupt`; PROT and `!ECHO LOCK` refuse, no override); `agent.events` long-poll (`src/api/agent_events.rs`, parked in `AgentWaiters`) over the 1024-event debounced ring `src/wm/agent_events.rs` (`[agents.events] debounce_ms`, fed by `update_agent_states`); `pane_key` + `host_ptys` (`src/wm/pane_key.rs`, `CompositePane::spawn_generation`) in `pane.list` / `agent.list`, accepted by `coords.resolve` and every `target_pane` RPC; `agent.last_turn {redact}`; `secure_fs::read_private_secret` (`src/secure_fs/private_secret.rs`, unix only for now). Tests: `tests/cb0_chat_bridge_rpc.rs` plus unit tests in those modules.
- **Chat bridge CB1** (`--features chat-bridge`, default OFF, no new deps; `src/bridge/**`, plan section 8.1): `bilterm bridge init|check|run` (dispatched in `main` before the runtime; `run` needs `--mock` until CB3/CB4 add transports). The bridge is an RPC client (`bridge::HostRpc`; `SocketRpc` reuses `send_rpc_request_with_token`, `unix:` only) and targets every call by `pane_key` with `source = bridge:<platform>:<user>`. Pipeline in `bridge/engine.rs`: `gate.rs` (fail-closed allowlists, loop guard, age, dedupe, rate limit, write policy) -> `parse.rs` (fixed verbs) -> `resolve.rs` (5.3 precedence, ambiguity refusal) -> RPC; `audit.rs` JSONL 0600. Never add `allow_echo_lock`/`force` to bridge params (unit + integration tests enforce it). Tests: `tests/cb1_chat_bridge.rs`; verify stage `bridge`.
- **Agent guide** (`AGUIDE-01`): `docs/agent-guide.md` is the one agent-facing guide, embedded by `src/agent_guide.rs` (`GUIDE`, `MCP_INSTRUCTIONS`, `--install` marker merge, `bilterm agents-md`). Served by MCP `initialize` `instructions` + resource `bilterm://agents-md`, RPC `agent.guide`, CLI `bilterm agent guide`, and injected by `:agent guide [<pane-id>|all|--print]` (`src/wm/agent_guide.rs`, `Action::AgentGuide`; `Ctrl+Alt+G`, leader `^`, menu Help): the guide goes to a `0600` file in the private runtime dir and one pointer line goes through `CompositePane::inject_prompt` (shell panes get a `#` comment). Edit the guide there, never a copy; `tests/agent_guide.rs` fails when it names a colon command, CLI subcommand, RPC method, MCP tool or resource that does not exist.
- **Phase 51 agents list, demo stop and dock** (UIT-01..04): `src/wm/agents_list.rs` (`AgentsListState`), `src/wm/agents_list_cmd.rs` (`AgentsListOp` apply), `src/wm/agents_list_geometry.rs` (layout and hit table), `src/wm/agents_demo.rs` (`:agents demo` / `demo stop` bookkeeping), `src/wm/panel_dock.rs` (`:arrange` dock strip, `set_panel_docked`), `src/colon_command/{parse_agents_list,execute_agents_list}.rs`, `src/input/{agents_list,agents_list_keys}.rs` (key and mouse planner, toggle chord `Ctrl+Alt+N`), `src/ui/agents_list_ui.rs` (renderer), and `src/api/rpc_agents.rs` (`agents.list` / `agents.demo`). The palette `PALETTE_EXCLUSIONS` table lives in `src/command_registry.rs`. See [user guide chapter 11](docs/user-guide/11-navigator-sidebar-and-agent-traffic.md).
- **Links** (`URL-01`, `LINK-02`, [chapter 18](docs/user-guide/18-mouse-selection-and-urls.md)): `src/links/**` (path tokens and resolution, file classification in `safety.rs`, `file://` gate, editor/pager argv; imports nothing from `wm`, `pane`, `ui` or `api`), `src/wm/url_open.rs` (`Action::OpenUrl`, `UrlOpenTarget` local vs thin client, `set_url_opener` / `set_path_launcher` test seams, client open queue), `src/wm/link_menu.rs` (`Action::LinkMenu`, alias `:url-menu`), `src/wm/open_path.rs` + `open_path_insert.rs` + `program_lookup.rs` (`Action::OpenPath`, program panes), `src/config/links.rs` (`[links]`, never settable over the API), `src/vt/{url_detect,link_hit}.rs`, `src/url_open.rs`, `src/input/url_mouse.rs`, `src/ui/link_menu_ui.rs`; thin-client routing in `src/api/host_compose.rs` (`open_url`, `open_path_local`) and `src/thin/session.rs`. Rule: **no file reaches a system opener except through `links::safety`**. Hints (`LINK-03`): `src/pane/hints.rs` (mode, pick), `src/wm/hints.rs` (runs a pick via `Action::LinkMenu`, so API keys meet its write gate), `Action::Hints`. Parity: `tests/link_surfaces.rs`, `tests/link_hints.rs`.
- **Opt-in DOS mode (`--features dos`, `src/dos/**`, `docs/plans/dos-mode.md`)**: off by default, never bundled (FreeDOS 1.4 is GPL-2.0+ / mixed per-package terms and QEMU is GPL-2.0; downloaded on demand from official hosts with pinned SHA256 in `src/dos/manifest.toml` and launched as a separate child process). Pure-Rust sparse MBR+FAT16 `c.img` builder (`fatfs` 0.3.6 + `fscommon`, `DeviceIoControl(FSCTL_SET_SPARSE)` on Windows NTFS) with boot sector captured at `dos setup` via guest `sys c:`. Backends behind `DosBackend`: `qemu-curses` (`LaunchPlan::Pty`) and `qemu-textbuf` (`LaunchPlan::Bridge`, QMP `pmemsave` of `0xB8000` + BDA `0x400`, CP437 -> 24-bit ANSI renderer, QMP `quit` clean stop and `sessions/run-*` cleanup). Surfaces (`UNI-R01`, verified in `tests/dos_surface_parity.rs`): `bilterm dos <run|setup|doctor|status|remove|reset|snapshot|restore>`, `:dos ...` (`src/colon_command/{parse,execute}_dos.rs`, `Action::Dos*`), RPC `dos.run|setup|doctor|status|remove|reset|snapshot|restore` (`src/api/rpc_dos.rs`), MCP `bilterm_dos` (`action=...`), and background `dos-job` worker (`WindowManager::spawn_dos_job`).

See [`docs/DEVELOPER_AND_AGENT_GUIDE.md`](docs/DEVELOPER_AND_AGENT_GUIDE.md) and [`docs/architecture.md`](docs/architecture.md) for full details, Mermaid diagrams, and live debugging workflows (`<F9>` 3270 Inspector, `RUST_LOG=bilterm=debug` -> `bilterm.log`, `bilterm ctl`).
## Automation API and command parity (Phase 49)

- **Every action has a colon command.** All keybindings, palette entries, RPC and MCP calls lower to `Action` and run through `WindowManager::apply`. `src/command_registry.rs::catalog()` joins Tab completion (`COLON_COMMANDS`), the Ctrl+X palette (`PALETTE_CATALOG`), F1 help and `EXTRA` (descriptions and alias targets) into one read-only catalog that backs `:commands` and `bilterm://commands`. The parser stays hand-written. Drift tests fail when a completion command has no description, an alias target is missing, names are duplicated, a palette example head is not in the catalog, or the parser does not know a catalog command; `src/action.rs` tests cover that every `Action` has a colon form and keymap entries round-trip.
- **Transports** (all run the same `AutomationControlPlane::dispatch_method`; method list: `bilterm::api::RPC_METHODS`):
  1. JSON-RPC 2.0 over a Unix socket (default) or `--headless --listen` TCP; `bilterm ctl [-t FILE] [ENDPOINT] <METHOD> [JSON_PARAMS]` (the endpoint may be omitted).
  2. Loopback-only HTTP + SSE: `bilterm --headless --http 127.0.0.1:PORT` (`POST /rpc`, `GET /events`, `GET /health`, bearer token file written 0600 to the private runtime dir, Host/Origin checks, size limits).
  3. MCP over stdio (`bilterm --mcp`): 13 tools (including `bilterm_find`, a read-only search over `find.*`, and `bilterm_agents_list` / `bilterm_agents_demo`) plus resources `bilterm://state|config|commands|pane/<id>`. Error codes: JSON-RPC dispatch failures are `-32000` (parse `-32700`, invalid request `-32600`); MCP uses `-32602` for missing params/unknown tool and `-32601` for unknown methods.
- **Write gate.** Over RPC/HTTP/MCP/`pane.send_keys`, config-mutating commands (`:set`, `:config save`, `:appearance save`) are refused unless `[api] allow_config_write = true` in `config.toml` (default `false`); the `[api]` section is never settable over the API. Reads (`:get`, `:state`, `:config list`, `:commands`) always work and return structured `data` in the `wm.command` result. Persistence only happens on explicit `:config save` / `:appearance save`. `[api] allow_artifact_write` (default `false`) is a narrow flag that allows only `editor.artifact` / `editor.broadcast` over the API (`allow_config_write` also allows them); editor file verbs stay behind `allow_config_write` and are confined to the editor cwd via `editor::io::confine_to_root`.
- **Conformance.** `tests/api_conformance.rs` drives one request table through direct dispatch, TCP, HTTP and MCP (identical results, error shapes, write gate), sweeps every runnable non-alias catalog example through `wm.command` (explicit skip list with reasons), and checks `RPC_METHODS` against the dispatcher source and `parse_ctl_args`.
- **Checklist: adding a command so everything stays in sync.**
  1. `Action` variant (`src/action.rs`) + parse (`src/colon_command/parse.rs`) + execute (`execute*.rs`).
  2. Add the name (and sub-arguments) to the Tab-completion table (`src/pane/completion.rs`), a palette entry in `PALETTE_CATALOG` and/or a help line; add an `EXTRA` row in `src/command_registry.rs` only if neither has a description (aliases: set the target).
  3. Make it reachable from keymap, colon or RPC in `every_action_is_reachable_from_keymap_colon_or_rpc`.
  4. Return structured output through `take_command_data` if callers should read it back; config-writing commands must go through `config_write_denied`.
  5. A new RPC method goes in `dispatch_method` AND `RPC_METHODS` (the conformance test fails otherwise); a new MCP tool needs a mapping in `src/api/mcp.rs` and `mcp_tools_list`.
  6. Run `scripts/verify.sh` (one line: `PASS n/n`; on FAIL read `target/verify/<stage>/fail.txt`).
<!-- GSD:architecture-end -->

<!-- GSD:skills-start source:skills/ -->

## Project Skills & Superpowers Integration

Bilterm uses **OpenGSD** (`.planning/`) for milestone/phase orchestration paired with **Superpowers** (`~/.gemini/config/plugins/superpowers/skills/`) and **SWE-Skills** (`~/.gemini/config/plugins/swe-skills/skills/`) for execution discipline:

| Workflow Stage | Primary Skill | Purpose |
|----------------|---------------|---------|
| **Ideation & Design** | `brainstorming` + `/gsd-discuss-phase` | Explore user intent, visual layout trade-offs, and ADRs before writing code. |
| **Planning** | `writing-plans` + `/gsd-plan-phase` | Decompose phases into bite-sized, contract-driven tasks with explicit verification commands. |
| **Implementation** | `test-driven-development` + `subagent-driven-development` | Write failing unit/integration/snapshot tests (`insta` + `TestBackend`) first, then implement minimal passing Rust code. |
| **Debugging** | `systematic-debugging` + `/gsd-debug` | Isolate PTY/VT100/termios/layout bugs with deterministic reproduction tests before proposing fixes. |
| **Quality & Completion** | `verification-before-completion` + `requesting-code-review` | Run `cargo test` and `cargo clippy --all-targets -- -D warnings` with fresh evidence before any commit or release claim. |
| **Context Compaction** | `compacting-context-safely` | Update `.planning/CHECKPOINT.md` and `.planning/STATE.md` with verified working-tree state before resetting context or ending a session. |
<!-- GSD:skills-end -->

<!-- GSD:workflow-start source:GSD defaults -->

## GSD Workflow Enforcement

Before using Edit, Write, or other file-changing tools, start work through a GSD command so planning artifacts and execution context stay in sync.

Use these entry points:

- `/gsd-quick` for small fixes, doc updates, and ad-hoc tasks
- `/gsd-debug` for investigation and bug fixing
- `/gsd-execute-phase` for planned phase work

Do not make direct repo edits outside a GSD workflow unless the user explicitly asks to bypass it.
<!-- GSD:workflow-end -->

<!-- GSD:profile-start -->

## Developer Profile

> Profile not yet configured. Run `/gsd-profile-user` to generate your developer profile.
> This section is managed by `generate-claude-profile` -- do not edit manually.
<!-- GSD:profile-end -->

## Release checklist (installer dependency)

`scripts/install.sh` / `scripts/install.ps1` download prebuilt archives (`bilterm-<triple>.tar.gz` / `.zip` plus `SHA256SUMS`) from GitHub Releases and never fall back to a source build for piped installs. A release is **not done** until `gh release view <tag> --json assets` lists the platform archives (see `scripts/build-release-assets.sh`). If the latest release lacks an asset the installer falls back to the newest release that has one and warns.

Installer behaviour test (no network, no cargo): `scripts/tests/install_prebuilt_test.sh`.
