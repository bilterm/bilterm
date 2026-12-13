<!-- markframe:start -->
<p align="center">
  <picture><source media="(prefers-color-scheme: dark)" srcset="./brand/readme/hero.svg"/><source media="(prefers-color-scheme: light)" srcset="./brand/readme/hero-light.svg"/><img src="./brand/readme/hero.svg" width="100%" alt="Bilterm -- Composite-pane TUI, GUI &amp; AI control plane."/></picture>
</p>

<p align="center">
  <a href="#install"><picture><source media="(prefers-color-scheme: dark)" srcset="./brand/readme/nav-install.svg"/><source media="(prefers-color-scheme: light)" srcset="./brand/readme/nav-install-light.svg"/><img src="./brand/readme/nav-install.svg" alt="Install"/></picture></a>&nbsp;
  <a href="#about"><picture><source media="(prefers-color-scheme: dark)" srcset="./brand/readme/nav-about.svg"/><source media="(prefers-color-scheme: light)" srcset="./brand/readme/nav-about-light.svg"/><img src="./brand/readme/nav-about.svg" alt="About"/></picture></a>&nbsp;
  <a href="#whats-new-in-bilterm-v37-and-v36"><picture><source media="(prefers-color-scheme: dark)" srcset="./brand/readme/nav-what-s-new.svg"/><source media="(prefers-color-scheme: light)" srcset="./brand/readme/nav-what-s-new-light.svg"/><img src="./brand/readme/nav-what-s-new.svg" alt="What's New"/></picture></a>&nbsp;
  <a href="#quick-start"><picture><source media="(prefers-color-scheme: dark)" srcset="./brand/readme/nav-quick-start.svg"/><source media="(prefers-color-scheme: light)" srcset="./brand/readme/nav-quick-start-light.svg"/><img src="./brand/readme/nav-quick-start.svg" alt="Quick Start"/></picture></a>&nbsp;
  <a href="#shortcuts"><picture><source media="(prefers-color-scheme: dark)" srcset="./brand/readme/nav-shortcuts.svg"/><source media="(prefers-color-scheme: light)" srcset="./brand/readme/nav-shortcuts-light.svg"/><img src="./brand/readme/nav-shortcuts.svg" alt="Shortcuts"/></picture></a>&nbsp;
  <a href="https://bsommers.github.io/bilterm/"><picture><source media="(prefers-color-scheme: dark)" srcset="./brand/readme/nav-live-site.svg"/><source media="(prefers-color-scheme: light)" srcset="./brand/readme/nav-live-site-light.svg"/><img src="./brand/readme/nav-live-site.svg" alt="Live Site"/></picture></a>
</p>

<p align="center">
  <a href="#about"><picture><source media="(prefers-color-scheme: dark)" srcset="./brand/readme/card-composite-terminal-panes.svg"/><source media="(prefers-color-scheme: light)" srcset="./brand/readme/card-composite-terminal-panes-light.svg"/><img src="./brand/readme/card-composite-terminal-panes.svg" width="48.8%" alt="Composite Terminal Panes"/></picture></a>&nbsp;
  <a href="./docs/API.md"><picture><source media="(prefers-color-scheme: dark)" srcset="./brand/readme/card-native-mcp-agent-mailboxes.svg"/><source media="(prefers-color-scheme: light)" srcset="./brand/readme/card-native-mcp-agent-mailboxes-light.svg"/><img src="./brand/readme/card-native-mcp-agent-mailboxes.svg" width="48.8%" alt="Native MCP &amp; Agent Mailboxes"/></picture></a>
  <br/>
  <a href="./docs/VISUAL_GALLERY.md"><picture><source media="(prefers-color-scheme: dark)" srcset="./brand/readme/card-tiled-stacked-tabbed-ui.svg"/><source media="(prefers-color-scheme: light)" srcset="./brand/readme/card-tiled-stacked-tabbed-ui-light.svg"/><img src="./brand/readme/card-tiled-stacked-tabbed-ui.svg" width="48.8%" alt="Tiled, Stacked &amp; Tabbed UI"/></picture></a>&nbsp;
  <a href="./docs/user-guide/05-tmux-integration.md"><picture><source media="(prefers-color-scheme: dark)" srcset="./brand/readme/card-thin-client-ssh-tmux.svg"/><source media="(prefers-color-scheme: light)" srcset="./brand/readme/card-thin-client-ssh-tmux-light.svg"/><img src="./brand/readme/card-thin-client-ssh-tmux.svg" width="48.8%" alt="Thin Client &amp; SSH + tmux"/></picture></a>
</p>

---
<!-- markframe:end -->

<!-- markframe:block:sec-install:start -->
<a id="install"></a>
<p align="center">
  <picture><source media="(prefers-color-scheme: dark)" srcset="./brand/readme/section-sec-install.svg"/><source media="(prefers-color-scheme: light)" srcset="./brand/readme/section-sec-install-light.svg"/><img src="./brand/readme/section-sec-install.svg" width="100%" alt="01 -- Install (One Line)"/></picture>
</p>
<!-- markframe:block:sec-install:end -->

<!-- markframe:block:install-cli:start -->
<p align="center">
  <picture><source media="(prefers-color-scheme: dark)" srcset="./brand/readme/code-install-cli.svg"/><source media="(prefers-color-scheme: light)" srcset="./brand/readme/code-install-cli-light.svg"/><img src="./brand/readme/code-install-cli.svg" width="100%" alt="SESSION 1 — DOWNLOADS PREBUILT BINARY TO ~/.LOCAL/BIN (PASS --FROM-SOURCE TO BUILD)"/></picture>
</p>

<details>
<summary>Copy runnable commands</summary>

```bash
URL=https://raw.githubusercontent.com/bsommers/bilterm/main/scripts/install.sh
curl -fsSL "$URL" | bash
curl -fsSL "$URL" | bash -s -- --tag v3.7.0
```

</details>
<!-- markframe:block:install-cli:end -->

Linux and macOS (x86_64 and arm64). It downloads the prebuilt `bilterm-<target>.tar.gz` from GitHub Releases, verifies it against `SHA256SUMS`, installs to `~/.local/bin` (no sudo; add `--prefix DIR` to change it), and clears the macOS quarantine flag. Latest release: **v3.7.0**. The Windows archives of 3.7.0 are unverified on a real display.

<!-- markframe:block:sec-about:start -->
<a id="about"></a>
<p align="center">
  <picture><source media="(prefers-color-scheme: dark)" srcset="./brand/readme/section-sec-about.svg"/><source media="(prefers-color-scheme: light)" srcset="./brand/readme/section-sec-about-light.svg"/><img src="./brand/readme/section-sec-about.svg" width="100%" alt="02 -- About Bilterm"/></picture>
</p>
<!-- markframe:block:sec-about:end -->

**Bilterm** is a retro-futuristic terminal multiplexer, native desktop GUI terminal (`--gui`), composite-pane shell wrapper, resilient remote SSH/`tmux` fleet manager, and autonomous AI agent control plane written in Rust with [Ratatui](https://ratatui.rs/). Inspired by **IBM 3270 Mainframe Terminals**, **DOS Borland Turbo Vision**, and **TRON's Master Control Program (`MCP`)**, Bilterm treats a **movable/resizable floating command prompt + underlying scrolling PTY output canvas + 3270 Operator Information Area (OIA) status bar as a single composite terminal pane**.

<!-- markframe:block:bilterm-layers:start -->
<p align="center">
  <picture><source media="(prefers-color-scheme: dark)" srcset="./brand/readme/diagram-bilterm-layers.svg"/><source media="(prefers-color-scheme: light)" srcset="./brand/readme/diagram-bilterm-layers-light.svg"/><img src="./brand/readme/diagram-bilterm-layers.svg" width="100%" alt="BILTERM RUNTIME ARCHITECTURE -- CLIENTS &amp; UI / WINDOW MANAGER / HOST &amp; SECURITY"/></picture>
</p>
<!-- markframe:block:bilterm-layers:end -->

<!-- markframe:block:bilterm-specs:start -->
<p align="center">
  <picture><source media="(prefers-color-scheme: dark)" srcset="./brand/readme/table-bilterm-specs.svg"/><source media="(prefers-color-scheme: light)" srcset="./brand/readme/table-bilterm-specs-light.svg"/><img src="./brand/readme/table-bilterm-specs.svg" width="100%" alt="TABLE 1 — BILTERM PLATFORM, WORKSPACE, AND AUTOMATION OVERVIEW"/></picture>
</p>
<!-- markframe:block:bilterm-specs:end -->

<p align="center">
  <img src="docs/assets/screenshot-drawer.png" alt="Bilterm tiled windows with the navigator drawer (Turbo Blue)" width="920" />
</p>

<p align="center">
  <em>Live site: <strong><a href="https://bsommers.github.io/bilterm/">https://bsommers.github.io/bilterm/</a></strong> &bull; <strong><a href="docs/VISUAL_GALLERY.md">Visual Gallery</a></strong> (session find, editor menu bar, pane mail, remote badge, drag and drop, DOS mode, browser pane and themes). Screenshots are generated from the current build by <code>scripts/gen-screenshots.sh</code>.</em>
</p>

---

## What's New in Bilterm v3.7 and v3.6

**v3.7.0 (released 2026-12-06)**, session UX wave 1 (on by default; see the [Changelog](CHANGELOG.md)):
- **DW1 Drawer drag-to-session**: drag a window onto another session in the drawer (`[move to <session>]` chip).
- **QT1 Quick terminal**: per-session `:quake` terminal with size presets and a cwd selector.
- **TR1 Minimize tray**: minimize windows into a tray inside the session window (`:window minimize|restore|shade`, `:tray`).
- **BW1 Browser window**: the browser as its own PTY-less window (`:browser window`).
- **AV0 GROUPS window**: a tree of groups over sessions (`:groupview`).
- **Agent badges**: the agent CLI or foreground program shown in the drawer, tray and title bars.
- **Thin GUI (opt-in)**, live host upgrade, one-line installer. The chat bridge stays opt-in, the thin-GUI default flip is deferred, and Windows is unverified.
- Known gaps: GUI vector badge shapes are not rendered yet, no Windows foreground-process probe, badges toggle only through `[agents.badges] enabled`.

**v3.6.0 (released 2026-12-03)**
- **Tabbed layout**: a third layout next to Tiled and Stacked (`:layout tabbed`, `Alt+1..9` selects a tab).
- **Clickable URLs**: click a URL in a pane to open it; right click for a browser menu.
- **Thin client by default (Linux, macOS)**: bare `bilterm` attaches to a per-user host, so terminals survive the UI closing. `bilterm --remote [USER@]HOST` attaches over ssh.
- **Journal-backed crash recovery** for the session host, and auto-reattach of kept sessions.

---

## What's New in Bilterm v3.4

- **Drawer reorder and drag and drop**: sessions and windows reorder from the keyboard (`Alt+Up`/`Alt+Down`, `J`/`K` in the drawer), colon (`:window reorder`, `:session reorder`), RPC and MCP, or by dragging a drawer row (`Esc` cancels). Session and window order is now authoritative and saved. The last window of the only session no longer quits bilterm (`session_on_empty = keep-last`).
- **Window drag handle and drop zones**: every title bar has a grip; dragging it outlines each drop zone (swap, split edge, drawer session, float) and lowers to `:window place`. `:drag zones on|off`.
- **Session find (`Ctrl+X &`, `:find --pid/--pty/--cwd/--cmd/--text ...`)**: locate panes by OS attributes, then `:find-focus`, `-send`, `-beep`, `-flash` or `-select`. Linux `/proc` is first class, macOS uses `ps`/`lsof` (not yet verified on a Mac), Windows degrades to the attributes bilterm already holds.
- **Built-in editor and scratchpad (`:edit`, `Ctrl+X _`)** with a DOS EDIT style menu bar (`F10` or `Alt+F/E/S/V/H`, `:editor menu`). Plain text and markdown, atomic saves, scratchpad autosave.
- **Pane-mail envelope and `[R:host]` badge**: a closed (blinking) or open envelope on a pane title shows unread messages from other sessions, tools or agents (`:mail status|ack`); `[R:host]` marks windows that live on another machine (`:remote status`).
- **Live session handover (Linux)**: `:session transfer` / `bilterm daemon transfer` move running sessions between `--host-ptys` hosts with the shells' PIDs intact, and `bilterm daemon restart --live` swaps in a new binary without killing a terminal. Linux only for now.
- **DOS mode (opt-in)**: `:dos setup|run|status|doctor|snapshot|restore|reset|remove` runs FreeDOS in a pane (QEMU, pinned and checksummed downloads, persistent C: image). Built only with `--features dos`; not in the release binaries.
- **Browser pane**: follows the active theme, a nav bar that works with the prompt hidden, and `Ctrl+Alt+U` / `:web external` opens the URL in your system browser. It is a headless Chrome screencast drawn into the pane (Chromium-family browser required on Linux/macOS), not a full browser: downloads are denied and only `http(s)` and `about:blank` URLs load.
- **Also**: `bilterm daemon new`, `attach.kick`, `bilterm agents-md`, TRON light cycles, `Ctrl+Alt+X`/`Ctrl+Alt+Z` focus walk. See the [Changelog](CHANGELOG.md#340---2026-11-21).

---

## What's New in Bilterm v3.0

- **Agent-Aware Workspace Navigator (`:drawer style navigator`, `F7`)**: An always-available slide-out/push-out left sidebar displaying workspace hierarchy, active sessions, and live agent status dots (`● Working`, `● Idle`, `● Blocked`, `● Done`, `● Errored`). Features attention badges, jump-to-next-blocked navigation (`Alt+]`), real-time packet telemetry on the Agent Traffic Bus, and Snoop View (`:agent snoop <id>`). → *[User Guide Ch. 11](docs/user-guide/11-navigator-sidebar-and-agent-traffic.md)*
- **Agent-to-Agent Messaging & Coordination (`:agent`)**: Direct inter-agent communication across terminal panes without knowing terminal internals. Features stable per-pane agent addressing (`:agent name`), bounded mailboxes (`MAX_INBOX_DEPTH = 64`), and 3 delivery modes: `mailbox` (queued), `nudge` (injected only when idle/waiting; suppressed during password locks or `ALT_SCREEN`), and `file` (0600 payload files for large transfers). Includes hop-count loop guards (`MAX_HOPS = 8`) and rate limits. → *[User Guide Ch. 11](docs/user-guide/11-navigator-sidebar-and-agent-traffic.md)*
- **Unified Registry & Fuzzy Finder (`:find`, `Ctrl+Alt+F`)**: Instant fuzzy search across agents, active and saved sessions, and command history (`:find agent|session|history <query>`). Features zero-trust secret masking and redaction to protect tokens and passwords in history logs. → *[User Guide Ch. 12](docs/user-guide/12-find-registry-and-history.md)*
- **UI Modernization & 9 Design Profiles (`:appearance`, `:mode`)**: Switch between 9 built-in visual profiles (`Obsidian` dark slate default, `Legacy` Borland Blue, `Midnight`, `Arctic`, `Liquid`, `Amber`, `Synthwave`, `Solarized`, `Tron` — also `--tron`, `:tron on|off|toggle`, `:style tron`, and the last stop of the `F11` cycle) and 3 display modes (`:mode standard|minimal|zen`), with custom profile saving, export, and import. → *[User Guide Ch. 4](docs/user-guide/04-themes-glyphs-and-config.md)*
- **Persistent SSH + Remote tmux Fleet (`:ssh-tmux`)**: Launch remote sessions via `:ssh-tmux <host> [session]` backed by remote `tmux -CC`. Resilient state machine automatically reconnects with exponential backoff on network drop, sizes the remote window to the linked pane, hydrates scrollback, cursor and alternate-screen state via `capture-pane`, leaves the remote session running on every kind of disconnect, and prevents accidental closure with exit hold banners. → *[User Guide Ch. 5](docs/user-guide/05-tmux-integration.md)*
- **First-Class Utility Windows (`:fonts`, `:commands`, `:script` / `:studio`)**: Dedicated floating, pinnable (`*`), and dockable workbench windows. Live typography preview in `:fonts`, command palette execution history in `:commands`, and full Script Studio in `:script` / `:studio` featuring a multi-line `.bt` editor, live action recorder (`[● Rec]`), and single-step debugger (`[F10/n Step]`).
- **Session Reorganization & Packing Viewer (`:sessions map`, `:window move`)**: Treemap-style container packing visualizer in Braille/UTF-8 box-drawing or native GUI vector rendering with mouse drag-and-drop. Migrate live windows across sessions (`:window move <session>`), perform multi-select bulk operations (`:window bulk move|close|tile|pin`), and safely revert topology with single-step undo (`:window undo`). → *[User Guide Ch. 3](docs/user-guide/03-window-manager-and-z-stack.md)*
- **Daemon Supervisor & Multi-Daemon Architecture (`:daemon`)**: Auto-spawned singleton background daemon with stale-lock recovery. Manage named daemons (`--daemon --name <n>`) with cross-daemon discovery, RPC/MCP bridging, and headless HTTP+SSE transport (`--http 127.0.0.1:PORT`).
- **Full Command Parity & Public APIs (`docs/API.md`)**: Strict RFC 8259 JSON-RPC 2.0 API, 11+ MCP tools (`bilterm_agent_mail`, `bilterm_find`, `bilterm_run_action`), dynamic MCP resources (`bilterm://state`, `bilterm://agent/<name>/inbox`), and dotted config get/set (`:get`, `:set`, `:config list|save`). → *[API Specification](docs/API.md)*

---

## Core Capabilities

- **Composite Terminal Panes & Mainframe Paging**: Pin the command prompt to **Top** (`Alt+T`), **Bottom** (`Alt+B`), **Free-Float** (`Alt+Up`/`Down`), or **Fixed Split** (`Alt+S`) over a 60 FPS flood-immune PTY canvas with `DECSET 1049` auto-hide (`vim`, `htop`, `nmon`), 3-signal `!ECHO LOCK` password protection, and Mainframe Block/Page-Hold (`MORE...` / `HOLDING`) or Smooth Kinetic scrolling (`:scroll`). → *[User Guide Ch. 2](docs/user-guide/02-floating-command-prompt.md)*
- **2D Rectangular Block Selection & Copy**: Drag-select 2D rectangular columns with `Alt+LeftDrag` or persistent `:rect mode` across terminal output, log columns, or tables. Pastes cleanly to system and OSC 52 clipboards (`Alt+R` / `r` in Copy Mode). → *[User Guide Ch. 6](docs/user-guide/06-keyboard-mouse-and-command-reference.md)*
- **Full Session Persistence & Exit Guard**: Detach with `Ctrl+X D` or `:detach` to save split tree ratios, Z-order stack, prompt anchors, per-pane shell, CWD and visible screen text; `bilterm attach [session]` rebuilds the layout and restarts each pane's shell and recorded command. Programs do **not** keep running while detached (run them inside a tmux link if they must survive). The workspace is also checkpointed in the background, and after a crash or `kill -9` the next start restores the last checkpoint and says so. Protects root shell exits via interactive Borland Exit Guard modals. → *[User Guide Ch. 3](docs/user-guide/03-window-manager-and-z-stack.md)*
- **Native Desktop GUI (`--gui`) & Per-Pane Font Scaling**: Run standalone without a host terminal on Linux (X11), macOS (Cocoa), or Windows (GDI). Scale each pane's font independently (`50%..300%` via `Ctrl++`/`Ctrl+-`/`Ctrl+Wheel`), drag all borders to resize, and plot high-res Kitty/Sixel/Braille graphics (`bilterm plot`, `:canvas`). → *[User Guide Ch. 8](docs/user-guide/08-extended-cli-and-gui-examples.md)*
- **Zero-Trust Confinement**: All runtime sockets, session TOMLs, command history exports, and `.cast` recordings reside in `0700` directories with `0600` atomic file permissions. Unix sockets enforce `SO_PEERCRED` UID checks; HTTP transports require local loopback and bearer token authentication. → *[Security & Best Practices (Ch. 10)](docs/user-guide/10-security-and-best-practices.md)*

---

<!-- markframe:block:sec-quickstart:start -->
<a id="quick-start"></a>
<p align="center">
  <picture><source media="(prefers-color-scheme: dark)" srcset="./brand/readme/section-sec-quickstart.svg"/><source media="(prefers-color-scheme: light)" srcset="./brand/readme/section-sec-quickstart-light.svg"/><img src="./brand/readme/section-sec-quickstart.svg" width="100%" alt="03 -- Quick Start"/></picture>
</p>
<!-- markframe:block:sec-quickstart:end -->

```bash
# One-line installer (Linux / macOS) — downloads a prebuilt binary (no Rust needed), manpage & completions.
# It never builds from source unless you pass --from-source (needs Rust).
curl -fsSL https://raw.githubusercontent.com/bsommers/bilterm/main/scripts/install.sh | bash
# Pin a release or prerelease:  ... | bash -s -- --tag v3.7.0     Build instead: ... | bash -s -- --from-source

# Or build & install from source (Rust 1.88+, Edition 2024)
cargo build --release && install -m 0755 target/release/bilterm ~/.local/bin/bilterm

# Launch TUI multiplexer, detach (Ctrl+X D or :detach), and re-attach
bilterm
bilterm attach                  # or: bilterm -a [session]
bilterm new [session]           # start a new named session
bilterm blank [session]         # start a clean 1-pane blank session

# Launch standalone native desktop GUI window with custom font & modern profile
bilterm --gui --gui-font "JetBrains Mono" --gui-font-size 16 --appearance obsidian

# Connect to resilient remote SSH + tmux session
bilterm -- ssh-tmux devbox.lan main

# Run AI agent swarm or query via MCP / JSON-RPC
bilterm --mcp
bilterm ctl agent.send '{"to":"worker-1","body":"Run test suite","mode":"mailbox"}'
bilterm run starter-packs/01-multi-agent-swarm/playbook.toml
```

*(Full setup & CLI recipes: **[`docs/running.md`](docs/running.md)** and **[Chapter 8: Extended CLI & `--gui` Examples](docs/user-guide/08-extended-cli-and-gui-examples.md)**).*

---

<!-- markframe:block:sec-shortcuts:start -->
<a id="shortcuts"></a>
<p align="center">
  <picture><source media="(prefers-color-scheme: dark)" srcset="./brand/readme/section-sec-shortcuts.svg"/><source media="(prefers-color-scheme: light)" srcset="./brand/readme/section-sec-shortcuts-light.svg"/><img src="./brand/readme/section-sec-shortcuts.svg" width="100%" alt="04 -- Essential Shortcuts &amp; Commands"/></picture>
</p>
<!-- markframe:block:sec-shortcuts:end -->

> **Leader Prefix (`<L>` = `Ctrl+X` or `Ctrl+B`):** Press **`F1`** or run **`:help`** inside Bilterm to browse the complete interactive command reference. Every keybinding has a 1:1 `:colon` equivalent.

| Action / Capability | Keyboard Shortcut | `:colon` Command | Description |
|---------------------|-------------------|------------------|-------------|
| **Help / Palette / Inspector** | `F1` (`<L> ?`) / `Ctrl+P` / `F9` (`<L> i`) | `:help` / `:palette` / `:inspector` | Command catalog, search & 3270 state inspection |
| **Workspace Navigator Drawer** | `F7` (`<L> d`) / Click OIA | `:drawer [toggle \| navigator \| classic]` | Slide-out sidebar with agent state dots & hierarchy |
| **Global Fuzzy Finder** | `Ctrl+Alt+F` | `:find [agent \| session \| history] <q>` | Unified registry search with secret masking |
| **Session Find (OS attributes)** | `Ctrl+X &` | `:find --pid N --cwd P --text T` / `:find-flash` | Locate panes by pid, pty, cwd, command or screen text; focus, send, beep, flash |
| **Editor / Scratchpad** | `Ctrl+X _` / `F10` (menu) | `:edit <file>` / `:scratch` / `:editor menu` | Built-in text and markdown editor window with a DOS EDIT style menu bar |
| **Drag a Window** | Drag the title-bar grip | `:window place` / `:drag zones on\|off` | Swap, split, drawer or float drop zones; `Esc` cancels |
| **Pane Mail / Remote Badge** | — | `:mail status\|ack` / `:remote status` | Unread envelope on the title; `[R:host]` marks remote windows |
| **External Browser** | `Ctrl+Alt+U` | `:web external [url]` | Open the browser pane's URL in the system browser |
| **Agent Messaging & Swarms** | `Alt+]` (next blocked) | `:agent [name \| send \| inbox \| list \| snoop]` | Inter-agent messaging, mailboxes & packet telemetry |
| **Appearance & Display Modes** | `F11` / `F4` (`<L> e`) | `:appearance [obsidian \| legacy \| ...]` / `:mode [standard \| zen]` | 9 visual profiles (incl. TRON: `--tron` / `:tron`) & distraction-free Zen mode |
| **Detach & Re-Attach Workspace** | `Ctrl+X D` / Exit Guard `[d]` | `:detach [name]` / `:attach [name]` | Saves the layout; shells and commands are restarted on attach (not kept running) |
| **Split Horizontal / Split Vertical / Zoom** | `F2` (`<L> -`) / `Alt+V` (`<L> \|`) / `F5` (`<L> z`) | `:split h` / `:split v` / `:zoom` | Binary space partitioning tiling |
| **Tiled Splits vs. Z-Stack / Shuffle Deck** | `Cmd+L` / `Ctrl+Shift+L` (`<L> M`, Window mode `s`) / `F6` (`<L> o`) / `Alt+1..9` | `:layout tile\|stack` / `:deck next\|prev` | Overlapping Borland window cascade & switching |
| **Utility Windows (Fonts / Studio)** | `*` (pin) / `[` / `]` (scale) | `:fonts` / `:commands` / `:studio` | Workbench windows, live recorder & step debugger |
| **2D Rectangular Select & Copy** | `Alt+R` / `Alt+LeftDrag` | `:rect [mode \| copy \| cut \| clear]` | Drag-select & copy 2D block columns across canvas |
| **Persistent Remote SSH + tmux** | — | `:ssh-tmux <host> [session]` | Auto-reconnecting resilient remote sessions |
| **Session Map & Window Migration** | `m` (in Map) | `:sessions map` / `:window move <session>` | Treemap packing viewer, drag-and-drop & migration |
| **Undo Window Topology** | — | `:window undo` | Single-step session reorganization rollback |
| **Mainframe Page-Hold & Vi Copy** | `<L> PgDn` / `F8` (`Alt+C`) / `F3` (`<L> f`) | `:scroll [page\|smooth]` / `:copy` / `:hints` | `MORE...` page pauses, Vi copy & QuickSelect hints |

*(Exhaustive CLI, keyboard, mouse, and `:colon` tables: **[`docs/README.md`](docs/README.md)** and **[Chapter 6: Complete Reference](docs/user-guide/06-keyboard-mouse-and-command-reference.md)**).*

---

<!-- markframe:block:sec-docs:start -->
<a id="docs"></a>
<p align="center">
  <picture><source media="(prefers-color-scheme: dark)" srcset="./brand/readme/section-sec-docs.svg"/><source media="(prefers-color-scheme: light)" srcset="./brand/readme/section-sec-docs-light.svg"/><img src="./brand/readme/section-sec-docs.svg" width="100%" alt="05 -- Documentation &amp; Ecosystem"/></picture>
</p>
<!-- markframe:block:sec-docs:end -->

- **[GitHub Pages Live Site](https://bsommers.github.io/bilterm/)** — Interactive landing page, screenshots & quick start
- **[Documentation Hub (`docs/README.md`)](docs/README.md)** — Master index + complete CLI & `:colon` summary tables
  - **[12-Chapter User Guide (`docs/user-guide/README.md`)](docs/user-guide/README.md)** — End-to-end interactive manual (including Navigator, Agent Traffic & Unified Find)
  - **[API & JSON-RPC 2.0 Specification (`docs/API.md`)](docs/API.md)** — Methods, parameters, error codes, HTTP SSE streaming & MCP contracts
  - **[MCP Use Cases & Agent Scenarios (`docs/mcp-usecases/`)](docs/mcp-usecases/)** — Automated test harnesses, AI code reviewers & swarm orchestration
  - **[Visual Gallery (`docs/VISUAL_GALLERY.md`)](docs/VISUAL_GALLERY.md)** — Current screenshots, generated by `scripts/gen-screenshots.sh`
  - **[Starter Packs (`starter-packs/README.md`)](starter-packs/README.md)** — 5 ready-to-run configs & playbooks (Multi-Agent Swarm, Remote Fleet, Robot QA, Incident War Room, Retro CRT)
  - **[System Architecture (`docs/architecture.md`)](docs/architecture.md)** & **[Threat Model (`docs/purpose.md`)](docs/purpose.md)**
  - **[Developer & AI Agent Guide (`docs/DEVELOPER_AND_AGENT_GUIDE.md`)](docs/DEVELOPER_AND_AGENT_GUIDE.md)** & **[Compounded Lessons Learned (`docs/LESSONS_LEARNED_COMPOUNDED.md`)](docs/LESSONS_LEARNED_COMPOUNDED.md)**
  - **[Test Coverage Report (`docs/TEST_COVERAGE.md`)](docs/TEST_COVERAGE.md)** & **[Changelog (`CHANGELOG.md`)](CHANGELOG.md)**
- **License**: [Apache License 2.0 (`LICENSE`)](LICENSE)

---

<div align="center">

<sub>Visual modules rendered with [markframe](https://github.com/grassclaw/markframe)</sub>

</div>
