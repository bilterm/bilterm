# Bilterm User Guide & Operator Reference

## Background Daemon Supervisor & Multi-Daemon Operations (`DAEM-05..08`)

Bilterm includes an enterprise-grade background session supervisor and multi-daemon registry that decouples terminal multiplexer execution from any single host terminal or graphical window.

### Background Daemon Supervisor

By default, Bilterm operates with at most one background daemon (`"default"`). The singleton lifecycle is strictly protected by an exclusive advisory file lock (`daemon-singleton.lock`) inside the private, mode `0700` runtime directory (`$XDG_RUNTIME_DIR/bilterm/daemons/` or `/tmp/bilterm-$UID/daemons/`).

#### 1. Automatic Singleton Startup
When issuing control commands via `bilterm ctl` without an active daemon, Bilterm automatically auto-spawns the default background daemon, waits for Unix domain socket readiness, and executes the requested operation seamlessly without manual intervention.

#### 2. Multi-Daemon Isolation
For environments requiring isolated environments, multi-daemon mode is strictly opt-in via:
```bash
bilterm --daemon --name <name>
```
or configuring `[daemon] mode = "multi"` in `~/.config/bilterm/config.toml`. Every named daemon maintains:
- Dedicated Unix domain socket: `daemons/daemon-<name>.sock`
- Dedicated exclusive lockfile: `daemons/daemon-<name>.lock`
- Live metadata registry JSON: `daemons/<name>.json`

Daemon names are strictly validated against `^[A-Za-z0-9_-]{1,64}$`, rejecting path traversals, whitespace, dots, and NUL bytes.

Any number of named daemons run side by side. Without `-l/--listen`, each named daemon listens on its own `daemons/daemon-<name>.sock`; only the unnamed (`default`) daemon uses the legacy `bilterm.sock`. An explicit `-l unix:PATH` (or TCP address) always wins.

Manage them from the shell (works with no daemon running, and for daemons started by hand):
```bash
bilterm daemon list [--json]            # NAME / STATUS / PID / VERSION / SOCKET of every daemon
bilterm daemon start [NAME] [--host-ptys]  # start NAME in the background (no-op if already running) ; a bare NAME main starts as a session host (PTYs, attach)
bilterm daemon new [NAME] [--host-ptys] [--json]  # create a NEW daemon; no NAME = first free daemon-N (printed); existing NAME refused
bilterm daemon status [NAME] [--json]   # exit 0 when running, 3 when stopped or crashed
bilterm daemon stop [NAME] [--force]    # SIGTERM (SIGKILL with --force)
```
`NAME` defaults to `default`. `bilterm ls` lists the same live daemons next to the saved sessions.

Client commands talk to one named daemon with `--daemon-name NAME` or `BILTERM_DAEMON=NAME`:
```bash
bilterm ctl --daemon-name alpha daemon.status     # -> {"name":"alpha", ... "is_current":true}
BILTERM_DAEMON=beta bilterm pane list
```
This applies to `bilterm ctl`, `agent`, `pane`, `workspace`, `coords` and `daemon`. `--daemon-name` (and `-t/--token-file`) may come before or after the subcommand (`bilterm --daemon-name alpha pane read p1`); any other option placed before a client subcommand is rejected (exit 2) instead of launching the GUI/TUI. Order of precedence: an explicit `ctl` ENDPOINT, `--daemon-name`, `BILTERM_DAEMON`, `BILTERM_SOCKET`, then the default instance. A named target that is not running is an error (exit 1); it is never auto-started or replaced by another daemon. A daemon that listens on TCP only cannot be targeted by name; pass its `IP:PORT` as the `ctl` ENDPOINT.

#### 3. Stale Lock & Dead Process Recovery
If a daemon crashes or is killed abruptly (`kill -9`), the kernel immediately releases POSIX `flock` locks. On the subsequent startup or query, Bilterm verifies PID liveness using `kill(pid, 0)`. Dead PIDs (`ESRCH`) trigger automatic stale-socket and stale-lock recovery, reclaiming resources without requiring manual file deletion.

#### 4. Colon Commands (`:daemon`)
- `:daemon` or `:daemon list` — Lists all running daemons, process IDs, session counts, pane counts, and agent statuses.
- `:daemon status [name]` — Inspects detailed telemetry of the current or named daemon.
- `:daemon start [name]` — Auto-spawns a background daemon if not already running.
- `:daemon new [name] [--host-ptys] [--restart ...]` — Creates a NEW daemon. Without a name the first free `daemon-N` is used (returned in the command data); a name that already exists in any state (running, restarting, failed, crashed) is refused, never overwritten. `--host-ptys` makes the daemon own real PTYs (`start` takes it too). In the Daemon window press `n` (or click `[n] New`): type a name (default suggestion is the next free `daemon-N`; empty = auto), `Tab` or click the checkbox to toggle host PTYs, `Enter` creates, `Esc` cancels.
- `:daemon stop [name] [--force]` — Gracefully terminates daemon PTY child processes, checkpoints session journals, and cleans up sockets and lockfiles.
- `:daemon switch <name>` — Switches the active client connection context to a named peer daemon.
- `:daemon prune` — Cleans up dead daemon lock and metadata entries.

#### 5. Cross-Daemon Discovery (`:find`)
All live peer daemons are indexed by the Unified Registry (`:find`). Searching `:find session` or `:find daemon:<query>` discovers active sessions and daemons running across the entire machine.

#### 6. Surface Uniformity & Keybindings
Every daemon operation is fully accessible across:
- **Leader Key Chords**: `Ctrl+X D L` (List), `Ctrl+X D S` (Status), `Ctrl+X D N` (Start), `Ctrl+X D C` (New), `Ctrl+X D Q` (Stop), `Ctrl+X D W` (Switch)
- **Top Menubar**: `Tools > Daemons > [List | Status | Start | New | Stop | Switch | Prune]`
- **Command Palette**: `:daemon list`, `:daemon status`, `:daemon start`, `:daemon new`, `:daemon stop`
- **JSON-RPC 2.0**: `daemon.list`, `daemon.status`, `daemon.start`, `daemon.new`, `daemon.stop`, `daemon.switch`
- **MCP Tool**: `bilterm_daemon` with `action="list" | "status" | "start" | "new" | "stop" | "switch"`

## Host crash recovery (thin client, the default `bilterm` on Linux/macOS)

With the thin client, your terminals live in a supervised background host. If that host process dies (crash, `kill -9`, out-of-memory), the supervisor restarts it automatically and the host rebuilds your workspace from a journal it flushes every few seconds: window layout, working directories, titles, command history and the last screen of each window come back. The shells themselves are NOT the old ones. Anything that was running in them ended with the crash, and each window gets a fresh shell in the saved directory. The thin client stays open, reconnects and shows `host restarted - shells are fresh, scrollback restored` for about 20 seconds.

- The journal is `<runtime dir>/journals/host-main.journal.toml` (mode `0600`, directory `0700`), kept with a `.bak` of the previous version. It is size-bounded (at most 256 windows, 200 lines and 100 history entries per window, 4 MiB in total). A damaged or truncated journal falls back to the backup; if neither is usable the host starts fresh and says so.
- A deliberate end never restores: `:quit --end`, `bilterm daemon stop main` and a live host upgrade all delete the journal. Plain `:quit` only detaches the client and the host keeps running.
- Crash loop: five crashes within two minutes stop the automatic restarts. The client then exits with `the host crashed repeatedly and was NOT restarted`; check the host log, then run `bilterm daemon start main`.
- A journal that crashes the host while it is being restored is not retried: the next start is fresh.

## Sessions kept by the in-process UI come into `main` (thin client)

If you quit the classic in-process `bilterm` (or `bilterm --in-process`), its terminals keep running in a `kept-<pid>` background host. The next time the per-user host `main` starts (for example the first plain `bilterm` on Linux/macOS, or `bilterm --thin`), it adopts every such keeper: your sessions appear in `main` with the very same shells and background programs (same PIDs, nothing is signalled, no output is lost). A session whose name is already taken gets `-2`, `-3`, ... as with auto-reattach. If `main` is already running, launching the thin client again asks each keeper to move into it. A keeper that cannot be adopted is left running untouched (`bilterm attach kept-<pid>` still works). Set `auto_reattach = false` in `config.toml` to stop `main` from adopting at start.

Shells started by the old UI keep the `BILTERM_SOCKET` they were given; `main` answers on that path too, so `bilterm ctl` and agents inside those shells keep working. Shells started inside `main` receive the constant `<runtime dir>/stable/host-main.sock`, which survives host restarts. Starting an in-process `bilterm` while `main` is running gives you an independent classic workspace; it does not touch `main`'s terminals.

## A network mount that stops answering

When an NFS server or a FUSE filesystem hangs, any program that looks at a file on it waits until it returns. bilterm asks with a time limit (a quarter of a second without progress), so the rest of the UI keeps working.

- A new or restored window whose directory does not answer opens in your home directory and says `<path> is not responding; opened in ~`. While that shell stays there, a saved session keeps the directory you wanted, and the window's saved command is parked instead of run in the wrong place: `cd` to the directory once it answers, then `:restore now`.
- `:theme browse`, `:theme import`, `:open-path`, `:link-menu`, the editor and the quick terminal say that the path is not responding. `Tab` completion offers nothing from it, and paths on it are not shown as links.
- bilterm remembers the mount and answers about it at once until it responds again or is unmounted.
- Not covered: a shell or program that itself touches the mount still waits (the other windows do not); bilterm's own config, state and history directories are read without a time limit, so a home directory on a dead mount can still stall it; a mount that dies in the middle of an editor save or a `git` command can stall until it returns.
- If something does stall the UI for 2 s, the log (`bilterm.log`, or the host log) gets one `main loop stalled` line naming the operation and one `main loop recovered` line.

## Agent instructions: `bilterm agents-md` and `:agent guide` (`AGUIDE-01`)

Bilterm ships its own instructions for AI coding agents: how to inspect panes, run commands and wait for them, target a named daemon, prompt and message other agents, and which writes are refused. The text is one file, [`docs/agent-guide.md`](agent-guide.md), built into the binary, so every surface returns the same words.

| Where | How |
| :--- | :--- |
| Shell | `bilterm agents-md` prints the guide (no daemon needed). |
| Project file | `bilterm agents-md --install [PATH]` adds the guide to `./AGENTS.md` (or `PATH`, for example `CLAUDE.md`) between `<!-- BILTERM:AGENTS-MD:BEGIN ... -->` and `<!-- BILTERM:AGENTS-MD:END -->`. Run it again after an upgrade to refresh the block. Text outside the markers is never changed, a second run changes nothing, and a file with broken markers is left alone with an error. |
| MCP | `initialize` returns short `instructions`; the resource `bilterm://agents-md` returns the full guide; `bilterm_agent_control` with `action: "guide"`. |
| RPC / HTTP / `bilterm ctl` | `agent.guide` (`op`: `get`, `inject`, `print`). |
| Running agent pane | `:agent guide` (see below). |

### Handing the guide to an agent pane

```text
:agent guide            focused pane
:agent guide 3          pane #3
:agent guide all        every detected agent pane
:agent guide --print    only write the guide file and show its path
```

- Keys: `Ctrl+Alt+G`, or `Ctrl+X ^` on hosts that swallow `Ctrl+Alt` chords. `Ctrl+Alt+G` also works while an agent's full-screen program owns the pane.
- Menu: **Help > Inject Agent Guide**. Palette: `:agent guide`. Shell: `bilterm agent guide SELECTOR` or `bilterm agent guide all`.
- What reaches the pane is one line, not the guide. Bilterm writes the guide to `agent-guide.md` (mode `0600`) in its private runtime directory and sends `Read <path> for bilterm control instructions ...`. An agent program receives the line as a prompt (pasted, then Enter), the same way `bilterm agent prompt` delivers text. A pane at a shell prompt receives it as a `#` comment line, so nothing is executed.
- Refused, with a status message and nothing written to the pane: a read-only pane (`:lock on`), a password prompt (`!ECHO LOCK`), and a shell pane that is busy running a command. With `all`, refused panes are listed in the result and the others still get the line.


## Window frames: ids on every pane, the focused pane marked

When two or more windows are on screen, every window's title bar shows its identifiers, focused or not, after the drag grip:

```
┌⠿ #1 shell-1 ─ alpha (Z:1/2) ─[_][□][X]─┐╔⠿ #2 claude-2 ═ ● ACTIVE ═ beta (Z:2/2) ═[_][□][X]═╗
```

- `#N` is the window id. It is the number `:focus N`, `Alt+N`, RPC/MCP `pane_id` and `window_id`, and the `yN` level of `:coords` all use (bilterm windows hold one pane, so the pane id and window id are the same number).
- `%M` follows when the window is bridged to a tmux pane (`TMUX %M`).
- The agent-mail name (`:agent name`, `bilterm agent ...` selectors) follows when the pane has one.
- The focused window has a heavier outline (double on Legacy, heavy on modern looks), a bold border, its id chip filled in the border colour, and a `● ACTIVE` chip in the theme's accent colour. Other windows keep a single or rounded, dimmer frame. The marker follows the glyph pack (`♦` CP437, `*` ASCII).
- On a narrow window the title is cut first (ending in `…`), then the word `ACTIVE`, then the mail name; the `#N` id and the focus marker stay.
- `:chrome title focused` hides the title text on unfocused windows but keeps their ids. `:chrome title none` (and `--minimal`) hides the ids, the `ACTIVE` chip and the heavy outline as well. `:window outline` styles other than single, rounded and double are kept as chosen on the focused window too.

## Dragging windows: the grip and the drop zones

Every window title bar carries a drag handle at its left end, before the title: `⠿` (Unicode), `≡` (CP437), `=` (ASCII). It changes glyph and goes bold + reversed when the pointer rests on it. Press and drag it in the Tiled layout (Alt+drag floats the window instead).

While you drag, every valid drop zone is outlined (dashed or single lines; the zone under the pointer gets heavy lines, a reversed fill and a label). Zones: the centre of each other window (`SWAP #n`), its four edge bands (`SPLIT LEFT/RIGHT/TOP/BOTTOM`, with arrows), a drawer session row (`MOVE TO SESSION`), and the `FLOAT` tray in the bottom-right corner. The source window is marked `MOVING #n`. The bottom row always states what a release does, or `NO DROP HERE` when the pointer is over nothing valid. Nothing is rearranged until release; `Esc` cancels. A release on another session asks before it moves the window. Meaning is carried by line weight, glyphs and text, not colour alone.

Dragging a window over a drawer row (or a window box in the SESSION MAP) shows where the release lands, live: the row under the pointer is inverse and labelled `Drop to move into <session>`, the bottom banner repeats it, and a target that cannot take the drop (the window's own session, the quick terminal) is struck through and says why (`Already in <session>`, `No drop here`). Leaving the rows, releasing or pressing `Esc` clears the marks.

The move-window-to-session dialog (`:window move`, drawer menu) opens with no session picked, works for windows of parked sessions, and is sized to its content, centred and clamped to the terminal, with a drop shadow, the typed session highlighted in a list of existing sessions (`Up`/`Down` or click to pick; the list scrolls and is dropped before the frame is ever clipped), and `Enter`/`Esc` key hints.

`:drag zones on|off` (config `[appearance] drag_zones`) toggles the outlines; the drop itself is `:window place` / RPC `window.place`.


## Session find: locate a pane by what it runs (`Ctrl+X &`)

`Ctrl+X &` (alias `Ctrl+Alt+D`) prefills the prompt with `:find`. Filters combine with AND: `--pid`, `--pgid`, `--sid`, `--pty`, `--cwd`, `--cmd`, `--name`, `--user`, `--env`, `--title`, `--text` (searches the visible screen and returns only a hit count, never the text), `--all`.

```text
:find --cwd /srv/app --cmd cargo      panes running cargo in /srv/app
:find --text "connection refused"     which window printed it
:find-focus --pid 4242                jump to the pane that owns pid 4242
:find-flash --title build             highlight it without moving focus
```

Semantic addressing: `:sem resolve @build` ranks panes by meaning (typos, synonyms and spoken forms such as `@claud` work), `:sem explain @x` shows why, `:go @x` focuses the best match (an ambiguous phrase focuses the top hit and the status line says so). Also `bilterm sem resolve|explain|go PHRASE`, RPC `sem.resolve`, MCP `bilterm_sem_resolve`.

Aliases: `:alias build` names the active pane (`:alias ci --pane 3` names pane 3, `:alias clear` removes it); an alias beats every other match for `@build`. Letters, digits, `-` and `_`, up to 64. Aliases are saved with the layout and come back after a restore. Also `bilterm sem alias NAME|clear [--pane SELECTOR]`, RPC `sem.alias`, MCP `bilterm_sem_alias`.

Targets: wherever a pane is chosen (`bilterm pane send @build "..."`, `:find-send --pane @build --send ...`, RPC `selector`), `@phrase` works, but an action never guesses: if the phrase matches several panes or none, it is refused and the candidates are listed. Give one pane an alias to settle it.

Your own words: put synonym groups in `~/.config/bilterm/semantic/concepts.txt` (or under `$XDG_CONFIG_HOME/bilterm/`), one per line, for example `deploy~ship~release`. Lines starting with `#` are comments; bad lines are skipped. The file is re-read when it changes. It must be yours and not writable by others (`chmod 600`).

Actions: `:find-focus`, `:find-send <text>` (obeys the `pane.send` gates and a size cap), `:find-beep`, `:find-flash`, `:find-select`. Also `bilterm find`, RPC `find.*`, MCP `bilterm_session_find`. Platform support: Linux reads `/proc` (full), macOS uses `ps`/`lsof` (not yet verified on a Mac), Windows and others fall back to the attributes bilterm already tracks, and results say which probe ran (`platform`).

## Editor and scratchpad (`:edit`, `:scratch`, `Ctrl+X _`)

The editor is a normal window (tile, float, close, belongs to a session, saved with it) for plain UTF-8 text and markdown. `:edit <file>` opens a file, `:scratch [name]` (or `Ctrl+X _`) opens or focuses an autosaved scratchpad that survives a restart; `Save As` promotes it to a file. Saves are atomic and refuse to overwrite without confirmation; files over 4 MiB are refused.

The DOS EDIT style menu bar (File, Edit, Search, View, Help) is always visible. `F10` opens File, `Alt+F`/`Alt+E`/`Alt+S`/`Alt+V`/`Alt+H` open a given menu, arrows move, `Enter` runs, `Esc` closes; `Help > Keys` lists every editor key. `:editor menu open [name]` does the same from the prompt and `editor.*` over RPC/MCP.

## Popup prompt editor (`:compose`, `Ctrl+X End`, `Ctrl+Alt+Space`)

A floating editor for long prompts to AI coding agents. Open it over the pane you want to talk to; the title names that target. Type, then:

| Key | What happens |
|-----|--------------|
| `Ctrl+S` | Paste the draft into the target pane as one bracketed paste and close. `Enter` is **not** pressed |
| `Alt+Enter` | Paste, press `Enter` and close |
| `Ctrl+R` | Sent prompts, newest first: `Enter` loads one (`Ctrl+Z` restores your draft), `Del` forgets it |
| `Esc` or the hotkey | Hide. Nothing is lost |

One draft is kept, across hide and restart. It and the last 100 sent prompts are stored privately (`0600`) in `prompt/` next to the sessions directory (by default `~/.local/state/bilterm/prompt/`). Treat them as sensitive: they hold whatever you typed. `:compose clear-history` empties the history.

The target is fixed when the popup opens. If that pane has closed, nothing is sent and the draft stays: hide the popup and reopen it over another pane. A send is also refused, with the draft kept, when the pane is locked read-only, has exited, is asking for a password, or has not enabled bracketed paste and the draft has more than one line. In a pane showing bilterm's own command prompt, `Ctrl+S` places the text in that prompt for you to review.

Commands: `:compose [open|hide|send|submit|history|recall <n>|forget <n>|clear-history]`; also **View > Prompt Editor** in the menu bar, and the footer chips are clickable. Over RPC/MCP, sending and history need `[api] allow_config_write = true`. To change the hotkey, add `"Ctrl+Alt+I" = ":compose"` under `[keys.bind]` (and list `"Ctrl+Alt+Space"` in `[keys] unbind` to free the default). `Ctrl+Alt+Space` is not available on the `portable` key profile; use `Ctrl+X End` there.

## Focus window

Press `Ctrl+F5` to pop the window you are working in out of the layout. It opens centred at about 70% of the workspace, over the other windows, which keep running behind it. Drag it by its title bar, resize it by its border or with `Ctrl+Alt+arrows`, and press `Ctrl+F5` again to put it back exactly where it was, even if another window has the keyboard.

It works in the tiled, stacked and tabbed layouts and from a zoomed window. The key also reaches bilterm while a full-screen program or an AI agent is running. In a terminal that does not send `Ctrl+F5`, use `Ctrl+X w F`, or `:window popout`.

## Wall: one message to everyone (`Ctrl+F11`, `:wall`)

Tell every AI agent and terminal the same thing at once, in every session: "the machine reboots tonight, checkpoint now".

Press `Ctrl+F11`, type, press `Enter`. `Alt+Enter` starts a new line. From a command line:

```
:wall save your work, rebooting at 22:00
:wall --agents stop pushing to main
bilterm wall "rebooting at 22:00"
echo "rebooting at 22:00" | bilterm wall --session
```

Scopes: everyone (default), `--agents`, `--terminals` (panes with no agent), `--session` (the active session). The window shows how many panes the chosen scope reaches.

**What each pane gets.** There is one record per pane:

| Pane | Result |
|------|--------|
| Agent, idle, empty prompt | `submitted`: the message is typed in and sent, once, prefixed `[wall]` (or `[wall from <name>]` for automation) |
| Agent working | `waiting(working)` |
| Agent with something in its prompt, or a prompt bilterm cannot read | `waiting(draft)` |
| Agent asking for approval | `waiting(question)`; bilterm never answers it |
| Shell, any other program, read-only or password prompt | `noticed`: a status line and an unread envelope; nothing is typed |
| Editor, browser or exited window | `skipped` |

A waiting delivery is sent when the agent is idle with an empty prompt. It expires after `[wall] expire_minutes` (default 60), can be cancelled, and is never resumed after bilterm restarts.

**How an empty prompt is recognised.** bilterm reads the agent's screen: its input box must be visible with nothing in it but grey placeholder text. The layouts of claude and codex are modelled on those programs; grok, agy, opencode and pi are assumed and not verified. Other agents, and any screen bilterm does not recognise (vim-style normal mode, a scrolled-back pane), count as a draft and wait. An agent is recognised from the program in the foreground of the pane, never from its title.

**The window.** It is not modal: it moves, resizes, pins (`Alt+P`) and docks (`Alt+D`). The input box is at the top, the history below, newest first. `Tab` moves between input, history and search; `Alt+S` changes the scope.

| Key (history) | What happens |
|---------------|--------------|
| `j` `k`, arrows, `PgUp` `PgDn`, `g` `G` | Select (the wheel also) |
| `Enter`, or a second click | Show the full text and the state in each pane |
| `y` | Copy the text |
| `e` | Put it back in the input box |
| `r` | Send it again (asks first) |
| `c` / `R` | Cancel what waits / retry cancelled and failed deliveries |
| `x` | Delete it (what still waits is not sent) |
| `/` | Search |
| `Esc` | Close (a pinned or docked window only gives the keyboard back) |

A message sent by automation raises a pop-up notice that stays until you press `[Dismiss]` (or `:wall dismiss`). It never takes the keyboard.

Commands: `:wall [open|close|toggle|pin|unpin|dock|float|dismiss|history|clear]`, `:wall search <text>`, `:wall cancel|retry|resend|delete <n>`. A verb counts only when the line has exactly that shape; `:wall cancel the deploy` is a message. `:wall send <text>` sends any text.

**Automation.** RPC `wall.send` (`text`, `scope`, `from`, or `resend`), `wall.history` (`query`, `limit`), `wall.cancel` (`id`), MCP `bilterm_wall`, and `bilterm wall --history [text] | --cancel <n> | --resend <n>`. Everything that sends, cancels or deletes needs `[api] allow_config_write = true`, is rate-limited like agent mail, and records the sender as `api`, `api:<name>` or `pane #N`.

The last 500 messages are kept privately (`0600`) in `wall/` next to the sessions directory. Treat them as sensitive.

## Focus dimming

The window you are working in keeps full brightness and its accent border (`● ACTIVE` chip, heavy outline); every other pane, tiled or floating, is dimmed. While a side window or the quick terminal holds the keyboard, the panes are dimmed and that window is the bright one. With a single pane nothing is dimmed. In the drawer, the active session keeps its highlight and the rows of other sessions are dimmed slightly (the selected and hovered rows stay bright). Only colours change: text stays readable and nothing sent to a PTY or stored in scrollback is affected.

Floating side windows (agents, clipboard, traffic, GROUPS, fonts, command window) that do not hold the keyboard are dimmed only lightly (default 12%) and follow `dim_inactive_panes`. `:dim` toggles panes, `:dim sessions off` turns the drawer dimming off, `:dim side 15` sets the side-window strength (`:dim side off` = 0), `:dim panes 50` sets the strength (percent toward the background, capped at 90 when applied). Config (`[ui]`): `dim_inactive_panes = true`, `dim_strength = 38`, `dim_inactive_sessions = true`, `session_dim_strength = 20`, `side_window_dim_strength = 12`. Panels drawn at a non-100% GUI scale are not dimmed. Truecolor text is blended toward the background; on 16/256-colour terminals the terminal's dim attribute is used instead. Inline images are not dimmed.

## Pane-mail envelope and the `[R:host]` badge

An envelope on a pane title means something other than your own typing wrote to it (another session, an RPC/MCP/CLI caller, an attached client, agent mail). Closed and blinking is unread (with a count); open is read. It clears when you focus the pane for a moment, type in it, or run `:mail ack [pane|all]`. `:mail status` lists it. Config: `[ui] pane_mail_indicator`, `pane_mail_flash`.

`[R:host]` on a title, in the drawer and on the status line marks a window that lives on another machine (ssh, `:ssh-tmux`, an attach client, a remote daemon). `:remote status [pane]` gives the kind and host.

## Drawer reorder and moving sessions between hosts

In the drawer, `Alt+Up`/`Alt+Down` or `J`/`K` move the selected session or window; `:window reorder`, `:session reorder` and the RPC/MCP twins do the same, and dragging a row reorders or moves it. A press becomes a drag after 2 cells of movement, the drop goes to the row under the pointer at release, and `Esc` or a release outside the drawer cancels. A drop on another session asks first, naming the window and the session (`Enter`/`Esc` or click); `:window undo` brings the same running program back. Order is saved with the layout.

`:session transfer` / `bilterm daemon transfer [SESSION...|--all] --to DEST` move live sessions to another `--host-ptys` host with the shells' PIDs intact, and `bilterm daemon restart --live` replaces a host with a new binary without killing a terminal. Linux only. See user guide chapter 15.

## DOS mode (opt-in)

Build with `--features dos` (never part of the release binaries). `:dos setup` downloads a pinned, checksummed emulator and FreeDOS image on request; `:dos run` opens a DOS window (text mode only; a program that switches to graphics shows a notice). `:dos status|doctor|snapshot|restore|reset|remove` manage it. All verbs are also `bilterm dos ...`, RPC `dos.*` and MCP `bilterm_dos`.

## Browser pane

`:browser open <url>` draws a headless Chrome screencast into a window; it follows the active theme. `Ctrl+Alt+U` / `:web external` opens the same URL in your system browser. Only `http(s)` and `about:blank` load; downloads are denied. See chapter 14.
