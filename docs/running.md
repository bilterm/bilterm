# Running Bilterm: CLI Reference, Native `--gui` Mode, Shells, Tab Completions & Configuration (`v3.2.0`)

[← Back to Documentation Hub](README.md) | [← Back to Project README](../README.md)

## Table of Contents

- [1. Prerequisites, Installation & Complete CLI Reference](#1-prerequisites-installation--complete-cli-reference)
- [2. Shells & Tab Command Completions](#2-shells--tab-command-completions)
  - [Which Shell Does Bilterm Run?](#which-shell-does-bilterm-run)
  - [How Does Tab Command Completion Work?](#how-does-tab-command-completion-work)
- [3. Configuration Reference (`~/.config/bilterm/config.toml`)](#3-configuration-reference-configbiltermconfigtoml)
- [4. Environment Variables & Exit Codes](#4-environment-variables--exit-codes)

---

## 1. Prerequisites, Installation & Complete CLI Reference

### System Requirements
- **Rust**: `1.88+` (Edition 2024)
- **OS**: Linux (primary POSIX PTY + native X11 `--gui`), macOS (POSIX PTY + Cocoa `--gui`), or Windows (`ConPTY` + Win32 GDI `--gui`)

### Build & Run
```bash
cargo build --release
./target/release/bilterm
```

### Starting from the desktop (app launcher, Win+R, Spotlight)

A bare `bilterm` started by the desktop opens the native GUI window; started from a shell (a TTY is attached) it stays the terminal UI. `--tui` or `BILTERM_GUI=0` always selects the terminal UI. `--tui` on its own (or with only `-c FILE`) counts as a bare launch: the thin client on Linux/macOS, the in-process UI on Windows, following `ui_mode` and `--in-process` like plain `bilterm`.

| OS | What counts as a desktop start | GUI | If the GUI is unavailable (or there is no display) |
|----|--------------------------------|-----|-----------------------------------------------------|
| Linux | no TTY on stdin/stdout and `DISPLAY` set (X11 or XWayland) | X11 window | terminal: `$BILTERM_TERMINAL`, `$TERMINAL`, `xdg-terminal-exec`, `x-terminal-emulator`, gnome-terminal, kgx, ptyxis, konsole, xfce4-terminal, alacritty, kitty, foot, wezterm, ghostty, tilix, mate-terminal, lxterminal, urxvt, xterm (first installed one; needs `DISPLAY` or `WAYLAND_DISPLAY`) |
| Windows | the process is the sole owner of its console (Win+R, Explorer) | Win32 window | Windows Terminal (`wt.exe`), `pwsh.exe`, `powershell.exe`, `cmd.exe`; a start inside a console just runs the TUI there |
| macOS | `Bilterm.app` always passes `--gui` | Cocoa window | iTerm2 if installed (`/Applications` or `~/Applications`), otherwise Terminal.app |

A Wayland-only session (`WAYLAND_DISPLAY` without `DISPLAY`) has no native GUI (it is X11), so it opens the TUI in a terminal. If the GUI fails to start (no libX11, unreachable display, window creation error), bilterm does not exit silently: it falls back to `bilterm --tui` in the same terminal when started from a shell, or in one of the terminals above otherwise. The relaunched process carries `BILTERM_RELAUNCHED=1` and `--tui`, so it never loops; from a bare GUI launch it is a bare `--tui` launch, i.e. the thin client on Linux/macOS (or what `ui_mode` / `--in-process` select). The selection is the pure function `launcher_terminal::terminal_candidates`.

Thin GUI (opt-in): `gui_ui_mode = "thin"` in `config.toml` makes a bare GUI launch (a desktop start, `Bilterm.app`, `-G` alone or with `-c FILE`, `BILTERM_GUI=1`) open the thin GUI, a window that is a thin client of host `main` (Linux/X11 and macOS), like `bilterm --thin-gui`. `--in-process` always gets the in-process GUI back. The default stays the in-process GUI. A thin GUI that cannot start reports why and exits; it does not fall back to a terminal. See user guide chapter 19.

### Complete CLI Options (`v3.2.0`)
```bash
bilterm                                         # Launch the TUI (Linux/macOS: thin client of host `main`; Windows: in-process, auto-resumes kept terminals)
bilterm --in-process                            # The old in-process UI (default on Windows; Linux/macOS default is the thin client of host `main`; config ui_mode)
bilterm --thin                                  # Thin client of the per-user host `main` (the bare-launch default on Linux/macOS)
bilterm --thin-gui                              # Opt-in thin GUI window of host `main` (Linux/X11, macOS; config gui_ui_mode = "thin" for -G/desktop launches; --in-process wins)
bilterm --fresh                                 # (in-process UI) Skip auto-reattach to terminals kept running by the last quit (see user guide 15; config auto_reattach)
bilterm remote list|add|check                  # Named machines for `bilterm --remote NAME` (user guide 15)
bilterm attach [session] / -a / --attach        # Re-attach to live background daemon or restore saved multi-pane layout
bilterm ls / sessions / --list-sessions         # List live background daemon sockets & saved .toml session layouts
bilterm -G / --gui                              # Launch standalone native desktop GUI window (X11 / Win32 / Cocoa)
bilterm --tui                                   # Force the terminal UI (also BILTERM_GUI=0), even from a desktop launcher; same UI choice as a bare `bilterm`
bilterm --gui --gui-font "JetBrains Mono" --gui-font-size 16 # Native GUI with custom font family & point size
bilterm --gui --gui-font-file /path/to/font.ttf --gui-font-size 15 # Native GUI with explicit TTF/OTF file
bilterm -T / --theme ibm-3278-green             # Launch with a specific color palette preset
bilterm -m / --mcp                              # Run Model Context Protocol (MCP 2024-11-05) server over stdio
bilterm -d / --headless                         # Run headless JSON-RPC 2.0 daemon (default: private 0600 Unix socket)
bilterm -d -l 127.0.0.1:7370 -t ~/.config/bilterm/token # Run headless daemon on loopback TCP (requires 0600 token file)
bilterm -d -l 0.0.0.0:7370 -r -t ~/.config/bilterm/token # Listen on remote TCP (requires -r and 0600 token file)
bilterm -d --name alpha                         # Named daemon on its own socket (daemons/daemon-alpha.sock); run as many as you like
bilterm daemon list                             # List daemons (name, status, PID, version, socket); --json for scripts
bilterm daemon new                          # Create a NEW daemon (first free daemon-N; refuses existing names; --host-ptys)
bilterm daemon start alpha                      # Start named daemon in the background (no-op if running)
bilterm daemon status alpha                     # Exit 0 running, 3 stopped/crashed
bilterm daemon stop alpha [--force]             # Stop a daemon by name
bilterm agents-md                               # Print the control guide for AI agents (Markdown; no daemon needed)
bilterm agents-md --install [PATH]              # Add or refresh that guide as a marked block in ./AGENTS.md (or PATH, e.g. CLAUDE.md)
bilterm agent guide @claude                     # Hand the guide to a running agent pane (same as :agent guide)
bilterm ctl workspace.status                    # Query running Bilterm instance over default Unix domain socket
bilterm ctl --daemon-name alpha daemon.status   # Query the named daemon (or BILTERM_DAEMON=alpha)
bilterm ctl 127.0.0.1:7370 workspace.status     # Query running Bilterm instance over TCP
bilterm ctl -t ~/.config/bilterm/token 10.0.0.1:7370 workspace.status # Query authenticated instance
bilterm -S ~/.local/state/bilterm/snapshots     # Set directory for confined workspace snapshots
bilterm run <playbook.toml>                     # Execute a declarative TOML automation playbook and exit (or -p / --playbook)
bilterm plot [kind] [csv] [-o <file>] [-b <mode>] # Render high-res chart inline over SSH/terminal or export .svg/.ppm
bilterm -g / --gui-dump <path.ppm|path.svg>     # Render workspace framebuffer snapshot (.ppm or .svg)
bilterm -C / --completions bash|zsh|fish        # Generate shell completions for bash, zsh, or fish
bilterm -s / --session <name>                   # Use (and restore) a named persistent command-history session
bilterm -P / --profile <name>                   # Launch with layout profile (default, single, dual-v, dual-h, main-side, quad, cascade, or custom)
bilterm -c / --config <config.toml>             # Load configuration from custom TOML file path
bilterm -M / --man                              # Print roff(7) manual page (docs/bilterm.1)
bilterm -v / -V / --version                     # Print version (bilterm 3.1.0)
bilterm -h / --help                             # Print CLI usage summary
```

Font choices made at runtime (`:font <name>`, `:font cycle`, `:fontsize`, `Cmd`/`Ctrl` `=` `-` `0`) are written back to `config.toml` (`font_family`, `font_size_pt`, `font_scale_pct`) and stored in the saved session, so they survive a restart. `:font` writes at once; zoom steps (`Cmd`/`Ctrl` `=` `-` `0`, wheel, `:fontsize`) change the screen at once and write `config.toml` once, about 1 s after the last step (and on exit). A session records its font only after you changed it at runtime (or restored one that had it), so a font you hand-edit in `config.toml` is not overridden by sessions that never changed it. Over the API/MCP the config write needs `[api] allow_config_write = true`. If the requested family is not installed the GUI falls back along its chain and the status line says so (`font 'X' not installed, using Menlo`).

`daemon stop` stops any daemon that `daemon list` shows as `running`. If it cannot (a daemon without a lock record whose process the system cannot identify from its socket; only Linux and macOS can), it exits 1 and names the socket instead of reporting that nothing was running. A `running` row whose PID cannot be proven shows `unknown` in the PID column (`null` in `--json`).

*(See **[Chapter 8: Extended CLI, Native `--gui` Mode & Typography Examples](user-guide/08-extended-cli-and-gui-examples.md)** for comprehensive CLI examples).*

### Daemon Security & Authentication

- **Default Unix Domain Socket**: `bilterm --headless` binds a private Unix domain socket located at `$XDG_RUNTIME_DIR/bilterm/bilterm.sock` (or `/tmp/bilterm-<uid>/bilterm.sock` if `$XDG_RUNTIME_DIR` is unset) created with file permissions `0600` inside a `0700` directory. Peer credentials (`SO_PEERCRED`) are verified on every connection, dropping non-matching UIDs.
- **Listen Policy**: TCP listener endpoints are restricted to loopback (`127.0.0.1`, `::1`, `localhost`) by default and always require `--token-file`. Binding non-loopback addresses (`0.0.0.0`, LAN IPs) is refused unless `--allow-remote` is passed alongside a mandatory `--token-file` containing a bearer token.
- **Bearer Token Authentication**: When a token is configured (via `--token-file <path>` or `BILTERM_TOKEN_FILE`), all connections must complete an `auth.login` handshake as their first request. Any unauthenticated command is rejected with error code `-32001` and the connection is closed.
- **Generating a Token File**:
  ```bash
  umask 077
  head -c 32 /dev/urandom | base64 > ~/.config/bilterm/token
  ```
  Token files must be regular files with mode `0600` (owned by user, no group or other permissions).
- **Remote Plaintext Caveat**: Note that `--allow-remote` transmits bearer tokens over plaintext TCP. An SSH tunnel (`ssh -L 7370:127.0.0.1:7370 user@host`) or VPN is strongly recommended when accessing Bilterm over untrusted networks.
- **Snapshot Directory Confinement**: Direct RPC and MCP `workspace.snapshot` commands require `ppm_path` to be a bare file name confined to the snapshot directory (default `$XDG_STATE_HOME/bilterm/snapshots` or `--snapshot-dir <path>`). Directory traversal (`../`), absolute paths, and planted symlinks are rejected.

---

## 2. Shells & Tab Command Completions

### Which Shell Does Bilterm Run?

Bilterm is **shell-agnostic**: it spawns your real interactive system shell inside a pseudoterminal (`portable-pty`) for every Composite Pane and for the Guake drop-down terminal (`src/pty/mod.rs`, `resolve_default_shell_for_os`):

| Platform | Environment Variable Checked | Fallback Shell | Supported Shells |
|----------|------------------------------|----------------|------------------|
| **Linux** | `$SHELL` | `/bin/sh` | `bash`, `zsh`, `fish`, `nu`, `dash`, `ksh`, `sh` |
| **macOS** | `$SHELL` | `/bin/sh` | `zsh` (macOS default), `bash`, `fish`, `nu`, `sh` |
| **Windows** | `%COMSPEC%` | `powershell.exe` | `powershell.exe`, `pwsh.exe`, `cmd.exe`, `wsl.exe` |

To launch Bilterm with a specific shell for a session, set `SHELL` when invoking `bilterm`:

```bash
SHELL=/bin/zsh bilterm
SHELL=/usr/bin/fish bilterm --gui --gui-font "JetBrains Mono" --gui-font-size 16
```

---

### How Does Tab Command Completion Work?

Bilterm supports **two complementary `<Tab>` completion modes** depending on whether you are typing in the **Command Prompt Box (`INPUT: CMD BOX`)** or directly in **Raw PTY Mode (`INPUT: RAW PTY`)**:

#### Mode 1: Built-in Context-Aware Completion in `INPUT: CMD BOX` (`src/pane/completion.rs`)

When typing inside Bilterm's floating or split command prompt (`==> `), pressing **`Tab`** (or **`Shift+Tab`** to cycle backwards) invokes Bilterm's zero-latency completion engine (`compute_completions`):

1. **`:colon` Commands & Sub-Arguments**:
   - If the line begins with `:`, Bilterm completes all built-in multiplexer commands (`:mcp`, `:detach`, `:attach`, `:exit-guard`, `:respawn-pane`, `:scroll`, `:more`, `:prompt`, `:split`, `:vsplit`, `:layout`, `:deck`, `:focus`, `:zoom`, `:quake`, `:theme`, `:outline`, `:border`, `:shadows`, `:glyphs`, `:cursor`, `:crosshair`, `:fkeybar`, `:history`, `:block`, `:yank`, `:clear`, `:raw`, `:help`, `:quit`, `:quit!`, `:fontsize`, `:font`, `:canvas`, `:drawer`, `:ssh`, `:ssh-tmux`, `:remote`, `:session`, `:record`, `:spotlight`, `:focalzoom`, `:resize`, `:move`, `:equalize`).
   - Pressing `Tab` after a command space (e.g., `:mcp <Tab>`, `:exit-guard <Tab>`, `:scroll <Tab>`, `:session <Tab>`, `:prompt <Tab>`, `:outline <Tab>`, `:theme <Tab>`, `:shadows <Tab>`, `:history <Tab>`, `:crosshair <Tab>`, `:font <Tab>`, `:canvas <Tab>`, `:drawer <Tab>`) completes valid sub-arguments.
2. **Command Position (First Token on a Line or After `|` / `;` / `&&`)**:
   - **Explicit Paths**: If the token starts with `./`, `../`, `/`, or `~/`, Bilterm completes matching filesystem entries relative to the child shell's live working directory.
   - **Shell Builtins & Keywords**: Matches standard shell builtins (`cd`, `echo`, `export`, `source`, `alias`, `unalias`, `history`, `jobs`, `fg`, `bg`, `kill`, `pwd`, `read`, `set`, `unset`, `shift`, `test`, `time`, `trap`, `type`, `ulimit`, `umask`, `wait`, `which`, `sudo`, `env`, `exec`, `eval`, `exit`, `return`, `true`, `false`).
   - **`$PATH` Executables**: Scans every directory in your `$PATH` environment variable, verifying POSIX executable permission bits (`mode & 0o111 != 0` on Unix), and deduplicates matching binary names.
3. **Argument Position (Subsequent Tokens)**:
   - **Live Working Directory Tracking**: Resolves relative paths against the child shell's actual current working directory — tracked automatically via `OSC 7` (`\x1b]7;file://hostname/path\x07`) and Linux `/proc/<shell_pid>/cwd` inspection!
   - **Tilde (`~/`) Expansion**: Expands `~/` against `$HOME` while preserving the `~/` prefix in your command buffer.
   - **Directory Traversal**: Appends `/` to completed directories without a trailing space so you can press `Tab` repeatedly to drill down nested directory trees.
4. **Environment Variables (`$VAR` and `${VAR}`)**:
   - Any token starting with `$` or `${` completes against all live environment variables in the process environment (`$PATH`, `$HOME`, `${XDG_CONFIG_HOME}`, etc.).
5. **Longest Common Prefix (LCP) & Visual Candidate Ribbon**:
   - **Single Match**: Immediately completes the token in-place (appending a trailing space for commands/files, or `/` for directories).
   - **Multiple Matches**: Expands the **Longest Common Prefix (LCP)** and displays a bottom ribbon inside the prompt box:
     ```text
     TAB: cargo  [cargo-clippy]  cargo-fmt  cargo-nextest
     ```
     Press **`Tab`** / **`Shift+Tab`** to cycle through candidates in-place, any character key to commit the selection and keep typing, or **`Esc`** to dismiss the ribbon.

#### Mode 2: Native Shell Completion in `INPUT: RAW PTY` (`F12` / `Ctrl+G`)

If you toggle `INPUT: RAW PTY` (via **`F12`**, **`Ctrl+G`**, or `:raw`), pressing **`Tab`** sends raw `0x09` (`\t`) directly to your underlying `$SHELL` PTY, triggering your shell's native programmable completion (`zsh` `compsys`, `bash-completion`, `fish` completions, or `fzf` tab widgets).

---

## 3. Configuration Reference (`~/.config/bilterm/config.toml`)

| Key | Type | Allowed Values | Default |
|-----|------|----------------|---------|
| `theme` | `string` | `"turbo-blue"`, `"turbo-cyan"`, `"ibm-3278-green"`, `"ibm-3279-amber"`, `"ibm-mono"`, `"cyberpunk-neon"`, `"solarized-dark"`, `"dracula"`, `"gruvbox-dark"`, `"tokyo-night"` | `"turbo-blue"` |
| `glyphs` | `string` | `"unicode"`, `"cp437"`, `"nerd-font"`, `"ascii"` | `"unicode"` |
| `cursor_style` | `string` | `"solid-block"`, `"blinking-hollow-block"`, `"underscore"`, `"vertical-bar"` | `"solid-block"` |
| `window_outline` | `string` | `"double"`, `"solid"`, `"rounded"`, `"thick"`, `"dotted"`, `"dashed"`, `"quadruple"`, `"ascii"` | `"double"` |
| `prompt_outline` | `string` | `"double"`, `"solid"`, `"rounded"`, `"thick"`, `"dotted"`, `"dashed"`, `"quadruple"`, `"ascii"` | `"double"` |
| `shadow_style` | `string` | `"none"`, `"translucent"`, `"theme-tinted"`, `"solid-half-block"` | `"translucent"` |
| `drop_shadows` | `bool` | `true`, `false` | `false` |
| `crosshair_cursor` | `bool` | `true`, `false` | `false` |
| `crosshair_fullscreen` | `bool` | `true`, `false` | `false` |
| `show_dos_fkey_bar` | `bool` | `true`, `false` | `false` |
| `history_enabled` | `bool` | `true`, `false` | `true` |
| `history_max_files` | `usize` | `1..=10000` (retained session dirs) | `25` |
| `history_dir` | `string` (optional) | Directory path | `None` |
| `history_session` | `string` | Session name (`--session <name>` overrides) | `"default"` |
| `coords.badge` | `string` (`[coords]`) | `"off"`, `"compact"`, `"verbose"`, `"daemon"` (window title-bar coordinate badge; `:coords <style>` overrides at runtime) | `"off"` |
| `layout_autosave` | `bool` | `true`, `false` (automatically saves pane/window layout changes to active profile) | `true` |
| `default_layout_mode` | `string` | `"tiled"`, `"stacked"`, `"tabbed"` (layout of a fresh start; restored sessions keep their saved layout) | `"tiled"` |
| `default_layout_profile` | `string` | Default layout profile restored on startup (`"default"`, `"single"`, `"dual-v"`, `"dual-h"`, `"main-side"`, `"quad"`, `"cascade"`, or custom) | `"default"` |
| `active_layout_profile` | `string` | Initial active layout profile (`--profile <name>` overrides) | `"default"` |
| `history_max_entries` | `usize` | Entries kept per session file before compaction | `100000` |
| `session_history_limit` | `usize` | Shell history entries each window keeps in a saved session / checkpoint (newest kept, secret-looking lines dropped; enforced on save and load) | `1000` |
| `history_load_limit` | `usize` | Prior commands restored into a new pane | `10000` |
| `default_prompt_anchor` | `string` | `"top"`, `"bottom"`, `"floating"`, `"split-top"`, `"split-bottom"` | `"top"` |
| `default_prompt_height` | `u16` | `3..=12` | `3` |
| `default_prompt_mode` | `string` | `"terminal"`, `"float"`, `"fixed"` | `"terminal"` |
| `drawer.open` | `bool` | `true`, `false` | `true` (`false` under auto-hide) |
| `confirm_quit` | `bool` | `true`, `false` | `true` |
| `show_menu_bar` | `bool` | `true`, `false` | `false` |
| `crt_scanlines` | `bool` | `true`, `false` | `false` |
| `triggers` | `array of strings` | Case-insensitive output highlight patterns | `[]` |
| `[scrollback] memory_budget` | `string` / `int` | `"auto"` (10% of RAM, min 64 MiB), `"<n>%"` of RAM, `"<n>[K/M/G/T]iB"`, or bytes | `"auto"` |
| `[scrollback] max_lines` | `string` / `int` | `"auto"` (hard default of 100000 lines per pane, still bounded by the budget) or a fixed per-pane line cap | `"auto"` |
| `[scrollback] min_lines` | `int` | Floor that contraction never goes below; yields to the memory budget (each pane keeps at least 200 rows) when many panes would exceed it | `2000` |
| `[recording] max_bytes` | `int` / `string` | Cap on one in-memory recording (`"64MiB"`, `"128M"`, bytes); reaching it stops and saves the recording and shows a notice | `"64MiB"` |
| `[scrollback] initial_lines` | `int` | Capacity a new pane starts at before doubling | `10000` |
| `[scrollback] low_memory_pct` | `u8` | Shrink panes when available RAM falls below this % of total | `10` |
| `[restore] mode` | `string` | `"resume"` (agents, ssh and watchers relaunch paced; shells that run a command, `watch`, and other typed commands are parked), `"layout-only"` (everything parked), `"off"` (nothing queued) | `"resume"` |
| `[restore] background` | `string` | `"on-focus"` (panes of unfocused sessions start when the session is first focused), `"trickle"` (also once the focused session drained) | `"on-focus"` |
| `[restore] agent_concurrency` | `usize` | Agents that may be starting at once (min 1; halved while a provider back-off is active) | `2` |
| `[restore] agent_spacing_ms` | `u64` | Minimum ms between agent launches (plus up to 1000 ms deterministic jitter) | `2000` |
| `[restore] load_ceiling` | `f64` | Defer launches while 1-minute load average per core is at or above this | `0.75` |

**Launching parked panes.** Every pane in the restore carries a chip on its top border: `⏳ #3 queued`, `▶ starting`, `⏸ parked`, `↻ retrying`, `✖ failed (n/3)`, and `✔ resumed` for 20 s after a launch. Any of these launches a parked or queued pane at once, exactly once: click its chip, press `Enter` on its row in the AGENTS list (`Ctrl+Alt+N`) or the drawer, press `Enter` in the pane itself (the command is pre-typed), or run `:restore now [pane]`. `Ctrl+X Insert` or `:restore all` queues every parked pane for the paced launch; bare `Ctrl+R` stays the prompt's fuzzy history search. A toast announces the wave ("restoring 27 agents, 2 at a time") and summarises it ("restore done: 25 resumed, 2 parked"). The same operations exist as the `session.restore.*` RPC and the `bilterm_restore` MCP tool.

**Resuming agent conversations.** Each checkpoint records, per agent pane (`claude`, `agy`, `cursor-agent`, `grok`, `codex`), the conversation id and where it came from (`pidfile`: claude's `~/.claude/sessions/<pid>.json` or grok's `~/.grok/active_sessions.json`; `argv`: a `--resume`/`--conversation` already on the command line). On restore such a pane runs the agent's own resume command with the flags you typed (`claude --model sonnet` becomes `claude --model sonnet --resume <id>`) and drops continue flags and old prompts. An agent with no known id is parked with its typed command pre-typed instead of starting a fresh conversation; `:restore now <pane>` runs it anyway. `:restore status` lists a `note` per pane saying which of the two happened. An agent that falls back to the shell within 10 s of its launch counts as a failed start (retried with backoff, then given up). Session files written by this version are format v2; v1 files still load.

**Agent accounts (profiles).** If an agent runs with its own configuration directory (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `GROK_HOME`, `OPENCODE_CONFIG_DIR` or `PI_CODING_AGENT_DIR`, for example through a `claude-ultra` alias), bilterm records that directory with the pane, looks up the conversation there, and restores with it (`CLAUDE_CONFIG_DIR=<dir> claude --resume <id>`, no alias needed). A pane without an id keeps it in the parked command. The directory name (`claude-ultra`) is shown in the AGENTS list and `:restore status`, and as `agent_profile` / `profile` in their API data. Only that one variable is read from the process; nothing else from its environment is stored or shown. It works on Linux and macOS; on Windows and remote panes the default directory is assumed. To install the hooks into a profile, set its variable: `CLAUDE_CONFIG_DIR=~/.claude-ultra bilterm integration install claude` (also `CODEX_HOME`, `GROK_HOME`). `codex` panes usually have no exact conversation id and are then parked.

**The restore never types over you.** A queued command is typed only when the pane's shell is in front and at its prompt (its OSC 133 mark, else 1.5 s of quiet output), with no password prompt or full-screen program, nothing half-typed in the prompt editor, and the pane not read-only. Until then it waits without using up a retry; after 5 minutes it is parked. If you or an API caller write to the pane first, the command is dropped (the wave summary counts it), and if you do so after the launch, an agent that then exits is taken as quit on purpose and is not restarted. `:restore now <pane>` and `:restore all` ask again. On Windows and on remote panes the program in front cannot be detected, so only the other checks apply there.

**All sessions come back.** A quit, crash or host stop records every live session (in `workspace.restore` beside the session files, or in the host's journal), not only the one in front. The next start opens the session that was in front (a session named with `-s` takes precedence); the others are restored with their windows, working directories and commands when you first switch to them, through the same paced queue. With `[restore] background = "trickle"` they are instead brought up one at a time once the front session has finished launching. `:session list` marks them `(pending restore)` and `:restore status` (also `session.restore.status` and `bilterm_restore`) lists them; `:restore all` covers parked panes of sessions already brought up, not waiting ones. A waiting session you never open stays recorded for the next start. Sessions you ended (`:session kill` or `delete`, the Exit Guard) and sessions whose programs still run in a background host are not restored; `[restore] mode = "off"` restores none, `"layout-only"` parks everything. Switching sessions in the middle of a restore pauses the commands of the one you left until you return.

**Quit, reboot and crashes.** A clean quit (or a TUI or GUI stopped by SIGTERM) saves a final snapshot while your programs are still alive. If they are still running in the background host that quit created, the next start reattaches to them; if they are gone (reboot, `:quit --end`, a platform without hand-off) the next `bilterm` start of the same session resumes the layout and agents as described above. `[restore] mode = "off"` disables this, and a workspace whose terminals had all exited is not resumed. A session host stopped with `bilterm daemon stop`, logout or reboot restores on its next start; `:quit --end` leaves it nothing to restore. The host journal is `<state>/bilterm/journals/host-<name>.journal.toml` (`$XDG_STATE_HOME` or `~/.local/state`), so logout does not delete it. A journal left in the runtime directory is adopted once. Just after a boot (uptime under 90 s) or on a busy machine (load per core above 0.5) the first launch waits for the load to settle, at most 60 s; `:restore now <pane>` skips the wait. If bilterm died while a restore was still launching, the next start is in safe mode: bare shells are queued and agents, ssh and other commands stay parked (`:restore status`, then `:restore now <pane>`).

**Agent hooks (`bilterm integration`).** `bilterm integration install [claude|codex|grok|agy]` makes the agent itself report its conversation id at session start, the most exact source (`hook`, never replaced by another). It runs only when you ask; it adds one entry to the agent's own configuration (`~/.claude/settings.json`, `~/.codex/hooks.json`, `~/.grok/hooks/bilterm.json`, `~/.gemini/config/hooks.json`; `CLAUDE_CONFIG_DIR` and `CODEX_HOME` are honoured) plus a `bilterm-agent-state.sh` script, keeps other hooks such as herdr's, and saves `<file>.bilterm-bak` before the first change. `status` shows the state, `uninstall` removes only bilterm's entries. The script does nothing unless `BILTERM_SOCKET` and `BILTERM_PANE_ID` are set, and sends only the id and the hook's process id. A session host sets `BILTERM_SOCKET` (the stable `host-<name>.sock`) and `BILTERM_PANE_ID` on every pane it spawns, including shells started before the listener serves. The server uses the connection's peer pid, not that JSON field. A report is accepted only when that peer's ancestry reaches the pane's foreground agent, so an agent that the agent starts itself (`claude -p` in its shell), `bilterm ctl`, or an in-process MCP call cannot take over the pane's conversation. A symlink in the agent's config is followed only when it points at a regular file named `settings.json`, `hooks.json` or `bilterm.json` owned by you. Codex additionally needs `hooks = true` under `[features]` and asks you to trust the new hook. Run `install` again after moving the bilterm binary. opencode has no integration yet.

For a `cursor-agent` pane that no hook or command line names, bilterm takes a conversation only when exactly one file under `~/.cursor/chats` was created after that agent started in the pane's directory (`scrape`). Two files, or the same file claimed by two panes, leave the id unknown. agy conversation files record no directory and are not assigned this way, so install the `agy` hook if you want those ids.
| `[keybindings]` | `table` | Custom keychord -> `:command` mappings (e.g. `"Ctrl+T" = ":split v"`) | `{}` |
| `[remotes.<name>]` | `table` | Named SSH / `herdr`-style remote host profiles (`destination`, `port`, `identity_file`, `tmux_session`, `rpc_endpoint`, `jump_host`) | `{}` |

---

## 4. Environment Variables & Exit Codes

| Variable / Code | Description |
|-----------------|-------------|
| `SHELL` | Default POSIX shell spawned on Linux/macOS (fallback: `/bin/sh`) |
| `COMSPEC` | Default shell spawned on Windows (fallback: `powershell.exe`) |
| `TMUX` | Auto-detected for outer `tmux` coexistence and `DCS tmux;` clipboard passthrough |
| `BILTERM_TOKEN_FILE` | Path to a mode `0600` bearer token file for JSON-RPC 2.0 authentication |
| `XDG_CONFIG_HOME` | Override base directory for `bilterm/config.toml` |
| `XDG_STATE_HOME` | Override base directory for `bilterm/history/*.log`, `bilterm/snapshots/*.ppm` and `bilterm/journals/host-<name>.journal.toml` |
| `XDG_RUNTIME_DIR` | Override base directory for private `0700` Unix RPC socket, shell hooks, exports, and recordings |
| `RUST_LOG` | Tracing filter written to `./bilterm.log` (e.g., `RUST_LOG=bilterm=debug`) |
| **Exit Code `0`** | Clean exit (`:quit`, `:q`, `Ctrl+Q`, playbook success, or last pane closed) |
| **Exit Code `1`** | Initialization, playbook assertion failure, or fatal runtime I/O error (after `TerminalRestoreGuard` restores host terminal state) |
