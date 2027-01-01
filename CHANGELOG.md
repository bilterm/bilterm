# Changelog

All notable changes to **Bilterm** are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [3.13.0] - 2026-12-31

### Security
- Text an API caller types without submitting it now runs with API rights when you press `Enter`, until you empty it. This covers pane prompts, the palette, the `:commands` window, the `:compose` draft and Director Console replies.
- Keys sent over the API can no longer answer a password prompt through a Director Console reply. `director.unblock` with `force_echo_lock` still can.
- API callers without `allow_config_write` can no longer remove a pane's read-only lock. `pane.feed_output` and the playbook `feed_output` step now work only on a pane with no running program, because fed output could hide a password prompt from the checks.
- Dictated text that arrives when its pane is read-only, a browser window or at a password prompt is dropped, from your microphone too. A swarm retry is not typed into such a pane; the node fails instead.
- `session.transfer` with `retire` is refused unless every live session moves. Before, the sessions left out ended with the host.
- A live daemon restart and a session transfer now keep a pane's read-only lock. Before, every window arrived unlocked on the new host.
- Everything an API request types into a pane now passes the checks of `pane.send`: nothing is written to a read-only pane, a browser window or a pane at a password prompt. Before, `:fkeys send`, `:agent approve|deny`, paste, `pane.send_keys` chords, `web.input`, agent mail nudges and `voice.inject_wav` could. `pane.send_keys` gains `allow_echo_lock` (default `false`). Your own keys, paste and approvals are not affected.
- API callers can no longer write Bilterm's own config file through the editor, exports, history save, recordings or snapshots. A person at the keyboard is not affected.
- Keys typed over the API (`pane.send_keys`) now follow the file rules of the other API routes. In an editor window, Ctrl+S, Ctrl+O and the save-as prompt need `[api] allow_config_write = true` and stay under the window's working directory. A typed `:record start <name>` or `:canvas export <name>` takes a plain file name and writes it to the snapshot folder. Before, typed keys could write a file at any path, with the switch off too. The `send_keys` steps of a playbook follow the same rules; a `colon` step in a playbook you start yourself is not limited.
- Without `[api] allow_quick_terminal_write`, API callers can no longer type or paste into your open quick terminal. `pane.send_keys` chords are refused while it is open, as are paste, `:agent approve|deny`, `:fkeys send`, `:script run|step` and sending a compose draft to it. Your own keys are not affected.
- Without `[api] allow_quick_terminal_write`, API callers can no longer put text in your quick terminal's prompt either (prefill commands, history placement, dictation from `voice.inject_wav`), where your next Enter would have run it.
- The write switches now also apply to commands an API caller runs through a script, `:commands run` or typed keys, and `workspace.fontsize` needs `allow_config_write` to change `config.toml`. A script edited over the API runs with API rights, also when you start it, until you clear it; the scripts folder cannot be written through API file saves.
- Commands recorded into a script by any API request now mark the script as edited over the API, and a command containing a line break or control character is not recorded. Before, some API methods could leave unmarked lines, including a second line hidden in a parameter, that you would later run with your own rights.
- A live daemon restart and a session transfer now keep the Director's runtime auto-unblock pause: a host receiving sessions from a paused host becomes paused. Before, `daemon.restart` or `session.transfer` over the API could leave the sessions on a host that was auto-unblocking.
- Over the API, launching a parked pane by gesture (`:agents list jump`, Enter in the agents list or drawer) and `explorer.open` with `external` now need `allow_config_write`.
- The script recorder now keeps only commands. Before, input without a colon form (an attached client's typing, resizes, voice events) was stored as internal text and typed into the shell when the script ran; it could hold a typed password.
- Keys sent over the API no longer run a refused command through the command palette, the menu bar, the pane prompt or the Director Console's review keys. A `!` script line run with API rights is refused where `pane.send` is; your own `!` lines no longer type into a read-only pane or a browser window.
- By default API callers can change only appearance settings with `:set`; before, `allow_config_write` also opened commands, paths, speech settings and key bindings. `:config save` from the API writes only those settings.
- Changing the voice provider, and changing what a session saves or relaunches (`:session processes|cmd|shell|cwd|relaunch`), over the API needs `allow_config_write`. `voice.inject_wav` is refused on a daemon without host PTYs.
- Appearance import and export, changing clipboard or command history persistence, turning agent messaging on or off, saving history to a chosen path, loading fonts from a path, URL or Google Fonts name, and looking up theme files by path or name over the API need `allow_config_write`.
- Without `allow_config_write`, a plan file that fails to parse in `swarm.load` or `:swarm load` over the API is reported by line and column only, with no text from the file.

### Fixed
- macOS thin GUI client: hiding the app ("Hide", "Hide Others") no longer reads as closing the window and detaching.
- A network mount that stops answering (a dead NFS server, a stuck FUSE daemon) no longer freezes bilterm. Opening or restoring a pane there gives a shell in the home directory with `<path> is not responding; opened in ~`, and the saved session keeps the wanted directory. `:theme browse`, `:theme import`, completion, the quick terminal, link opening, the editor, font loading and `:swarm` say `not responding` or offer nothing instead of waiting. The main loop logs `main loop stalled` with the operation when one takes over 2 s, and `main loop recovered` afterwards.
- Restore keeps an agent's account: a pane run with its own configuration directory (`claude-pro`, `claude-ultra` and similar aliases) now records it, finds its conversation there, and resumes with it instead of a plain `claude` in the default account. `bilterm integration install grok` honours `GROK_HOME`.
- Restore ignores a stale typed line when the pane runs a different agent (typed `claude`, running `grok`) and resumes the running one instead of parking the pane.
- A codex subagent's rollout is no longer taken for the pane's conversation.
- Closing a pane or stopping bilterm no longer presses Enter in it. Every close sent a newline and end-of-file to the program in front, which could submit a half-typed command or prompt; the program is now only hung up.
- Loading a session over running windows (`:session restore`, `session.restore`) keeps the relaunches still queued for them instead of dropping the rest of the queue.
- Restore no longer types into a pane that is in use. A queued command waits for the shell to be at its prompt (no program in front, no password prompt, not read-only), is dropped if a person or API caller wrote to the pane first, and an agent you quit yourself is not restarted. `:restore now` refuses a busy pane. A window that opened elsewhere because its directory did not respond is parked, so its command never runs in the wrong directory.

### Added
- Focus window: `Ctrl+F5` pops the window you are working in out of the layout, centred at about 70% of the workspace, over the others. Drag it by its title or resize it by its border; the same key puts it back exactly where it was, in every layout, also after a restore. Also Window mode `F`, `:window popout [<id>] [on|off]`, the Window menu and the palette.
- Link menu: **Open with…** for files and URLs, also `:open-path <path> with`. On Linux it lists the installed applications for that type, on macOS and Windows it shows the system chooser (Windows: files only). A thin client on the same machine offers its browsers for a file.
- A right click on a URL or path highlights the whole link while its menu is open. Nothing is copied, and an earlier selection comes back.
- Wall: one message to every AI agent and terminal. `Ctrl+F11`, `:wall`, `:wall [--agents|--terminals|--session] <text>`, `bilterm wall <text>` (or from stdin), RPC `wall.send|history|cancel` and MCP `bilterm_wall`. Agents (claude, codex, grok, agy, opencode, pi) get it typed into their prompt once they are idle with an empty prompt; every other pane only gets a notice. The WALL window keeps a searchable, private history with the state of every pane, and can copy, reuse, re-send, cancel, retry or delete a message. Sending over the API needs `[api] allow_config_write`. Setting: `[wall] expire_minutes` (default 60).
- Session carousel: `Ctrl+F6` / `Ctrl+Shift+F6` and `:session next|prev [all]` walk the sessions in drawer order (running ones; `all` includes saved ones), also in the palette, completion, help, the menu bar, `wm.command` and MCP. `Shift+F6` is unchanged. Terminals that cannot send `Ctrl+F6` use the commands or a `[keys.bind]` entry.

### Changed
- API callers with `allow_config_write = true` can `:set` only the appearance list and the keys the owner names in the new `[api] settable_keys` list (exact key, `prefix.*` or `*`; never `[api]`, `[director]` or `[links]`). See `docs/API.md`. The local prompt is not affected.
- The link menu for a URL says **Open** and **Copy link** (was "Open in default browser" and "Copy URL").
- Dragging a window onto another session (drawer row or title-bar grip) now asks first, naming the window and the target: `Enter` or `[ Enter: Move ]` moves it, `Esc` or `Cancel` leaves it. Reordering inside a session, `:window move`, `:window undo` and `window.move` are not asked.
- The move-to-session picker opens with no session highlighted; `Enter` moves nothing until you pick or type one. It now moves a window of a parked session instead of refusing with "Active session changed".
- A press in the drawer becomes a drag only after the pointer has moved 2 cells, the drop goes to the row under the pointer at release, and a window that closes during the drag moves nothing.
- The navigator drawer keeps one fixed session order (the persisted, user-arranged one, changed with `:session move` or drag): activating, parking or restoring a session never moves its row, and there is no live/saved regrouping.
- An API caller (RPC, MCP, `pane.send_keys`, injected clicks) without `[api] allow_config_write` can no longer open or steer the link menu, so it cannot put a link under your next Enter. `:link-menu close` and `:link-menu copy` still work.
- Field hints (`F3`, `Alt+F`, leader `f`, `:hints`): a label on a URL or path now opens its link menu instead of inserting it (set `[links] hints_default = "insert"` for the old behaviour). `Shift`+label copies, `Tab` switches between open and insert, and `Up`/`Down` move the selection (`Tab` no longer does).
- The same API caller cannot put hints into open mode: `:hints open` is refused, and a hint list made for it stays in insert mode for everyone. On a list you made, its hint keys are refused; it can only leave hints or, by command, switch them to insert mode.
- While hints are up, `Ctrl` and `Alt` chords are no longer read as labels; `Ctrl+C`, `Ctrl+G` and the hints keys leave hints.

### Added
- Keyboard link opening in field hints (the screen scan is bounded), with `:hints open|insert` and `:link-menu copy <url|path>` in completion, the palette, help, `wm.command` and MCP. The status line names the mode and the selected hint.
- End a session from the drawer: key `X` on a session row, right-click "End session", or `:drawer end [session]`. Its windows close and its saved layout stays. Repeat to confirm; any other key cancels. The drawer does not end or delete the last running session (`:quit` leaves bilterm).
- API methods `session.end` and `session.delete` (both need `name`; a call without it changes nothing), and MCP tools `bilterm_session_end` and `bilterm_session_delete`. Both act in one step. `session.delete` removes the saved layout and cannot be undone. From a shell: `bilterm ctl session.end '{"name":"work"}'`.
- `:drawer expand all` (and `Right`/`E` on a saved session) lists the windows of saved-only sessions, read from their saved layouts; `:drawer collapse all` folds them again. Activating one restores its session.
- Fonts persist: `:font <name>`, `:font cycle`, `:fontsize`, `Cmd`/`Ctrl` `=`/`-`/`0` and the wheel zoom now write `font_family`, `font_size_pt` and `font_scale_pct` to `config.toml` (comments kept, atomic private write; API/MCP callers need `[api] allow_config_write`). `:font` writes at once; zoom steps are debounced to one write about 1 s after the last step (flushed on exit). A saved session records its font (`[font]` table) only after a runtime font change (or a restore that had one), and restores it on restore or switch, so a hand-edited `config.toml` font is not overridden by sessions that never changed it. Older session files without it load unchanged.
- A missing font is announced: `font 'X' not installed, using Menlo` shows in the status line after `:font X` and at startup (macOS CoreText, Linux Xft, Windows GDI); the untouched default family stays silent.
- Restore: `pi` and `opencode` resume by `--session <id>` (id read from argv); `codex` conversations are found by scraping `~/.codex/sessions`; `agy` panes are matched to their conversation through `~/.gemini/antigravity-cli/history.jsonl` (directory per conversation), so several agy panes restore, and its `--resume` alias and newer value flags are understood.
- `session_history_limit` (default `1000`): shell history kept per window in a saved session, enforced on save and load; secret-looking lines are dropped. Checkpoints also record the foreground `process` and shell `pid` (informational).

### Added
- The Director console can float: `:director float` (key `f` in the console, RPC/MCP `director` op `float`) turns it into a non-modal side window that stays above the panes and across session switches; `Esc` hands the keyboard back, `q` or `:director close` closes it, `:director unfloat` returns to the modal, and `:focus director` takes the keyboard. The window can be dragged by its top border and resized by its right/bottom edge or corner (clamped to the workspace, never smaller than 48x10), or set with `:director move <col> <row>` and `:director size <cols> <rows>` (`default` restores the built-in placement; RPC/MCP `director` ops `move`/`size`). Open state and geometry are saved in `<session_dir>/ui/director_window.toml` (0600) and restored at startup without taking the keyboard.
- Cross-host control (swarm of swarms phase 3, #362): `--on NAME|@tag` for `bilterm ctl`, `agent`, `pane` and `say`, an `on` param on every RPC method and MCP tool, and host-prefixed selectors (`monster:w1:p2`, `@gpu:p1`). `hosts.call` with `async: true` returns a ticket for `hosts.result` and `:hosts result`. A `@tag` call returns one result per host, and a failing host is a result with `"ok": false`; a tag that no link carries is an error (`no host links tagged @x`). API and MCP callers need `[api] allow_config_write = true`. See user guide chapter 20 (Linked Hosts).

## [3.12.0] - 2026-12-23

### Added
- `pane.list` and `workspace.status` list the panes of sessions that are not active under `parked_panes`, and `pane.read` (RPC, MCP `bilterm_inspect_pane`) and `bilterm pane read` take a session (`--session NAME`). A read that misses in the active session names the sessions that have that pane (#350).
- Panic reports are appended to `crash.log` in the log directory, so a window started from a desktop leaves a trace when it crashes (#350).

### Changed
- `file://` links are checked before they reach a system app, on every surface (click, URL menu, `:open-url`, `:web external`, RPC, MCP, thin clients). Programs, scripts, installers, shortcuts and special files are refused, by name and by content. File links from remote panes are refused, and only a thin client on the host's own machine (not `--remote` or `--socket`) may open files.
- `daemon stop` fails, and names the socket, when a daemon that `daemon list` shows as running cannot be proven to be the process it would signal; `--force` clears the record of one that no longer answers. `daemon list` shows the PID from the socket's peer credentials, or `unknown`.
- `window.move` returns the number the window has in the target session as `window_id`, and the old one as `previous_window_id`.

### Fixed
- `:session kill`, `:session delete`, `:drawer end` and `:drawer delete` refuse a name without a letter or digit, such as `///`. It used to be read as `default`.
- An exited program in a session that is not active no longer stays as a zombie process until that session is opened again (#350).
- Renaming a session to the name of another running session is refused. It replaced that session and ended its programs.
- `daemon stop` stops a daemon that holds no lock record, instead of reporting that it "was not running" (#289).
- Moving a window between sessions: queued prompts, mail, agent state and a pending relaunch follow the window; floated windows stay floated and custom positions are kept; moving the only tiled window leaves no empty slot; the source session's layout is saved.
- Undoing a window move brings back the same running program instead of ending it and starting a new shell; one undo reverts a whole bulk move, and a running window the old layout has no place for is kept in `<session>-kept`.
- Saving under the name of a session running in the background is refused. It let that session be replaced later, which ended its programs.
- Closing the only tiled window while others float leaves no empty slot.
- Creating a session keeps the prompts queued in the session you leave.
- A background restore no longer rebuilds the live session over its running windows after it was saved under the name of a session still waiting to be restored.
- The navigator drawer keeps its scroll position when you click a row, resize, or a row above goes away.
- Quitting names the sessions whose programs cannot be kept because the session has an exited or remote window. They were closed without a word (#211).
- The takeover socket's readiness check is no longer logged as a refused offer.

### Known limitations
- Windows: `file://` links to files on network or mapped drives are always refused. Known Windows test failures: #189, #202, #207, #208.
- The macOS and Windows code of this release is compiled and type-checked, not tested on those systems.

## [3.11.0] - 2026-12-23

### Added
- Director (`:director`, `Modal::DirectorConsole`, RPC/MCP `director.*`, `bilterm director`): finds agent panes that are blocked on a prompt, across active, parked and linked sessions, using a registry of known tools (`[tools.*]`, `[agents.*]`). The console shows the prompt tail (secrets masked) and lets you answer, interrupt, snooze or escalate.
- Director advisor: proposes an answer for a blocked prompt, validated against the tool's risk class; you review and accept it in the console. Proposals for destructive, secret-input or unknown-risk prompts are never accepted automatically. The advisor now also sees up to 5 learned precedents for the same tool.
- Director learning: an append-only decision journal and learned rules. Auto-unblocking is off by default (`[director] auto_approve = "off" | "allowlist" | "rule_match"`, `auto_min_confidence`, `[[director.allowlist]]`, `[[director.rules]]`) and never answers destructive, secret-input or unknown-risk prompts.
- Batch dispatch (`dispatch.batch|status|list|cancel`, parameterised `pane.spawn`, `bilterm dispatch watch`): run a TOML or JSON batch of agent jobs in panes and follow them to completion, with notifications when they finish.
- Scoped attach: `bilterm attach --session NAME`, `--window`, `--pane` attach to part of a host; a scoped client cannot act outside its scope. `bilterm --thin-gui` now honours `--socket`, `--session`, `--window`, `--pane` and `--ro`.
- Cross-session search: the Find window and `find.*` search every session's history with `key:value` filters and fuzzy, stemmed and phonetic fallbacks.
- Linked machines (SOS phase 2): `[hosts] autoconnect`, an `SOS n/m` segment on the status line, a `HOST LINKS` section in the F9 inspector, linked machines with their sessions and panes in the drawer, and a `host` field on `workspace.status` and `agents.list`.
- Quick terminal: per-session presets and tray surfaces (QT3), and a directory picker for its working directory (QT2). Minimised windows show badges in the tray and drawer, with Minimise others / Restore all (TR2). Windows can float above the tiles (`[windows] float_mode`, BW2) and be dragged to parked sessions (DW2).
- `explorer.graph` and `explorer.focus` (RPC, MCP `bilterm_window_manage` actions `explorer` and `explorer_focus`, `bilterm ctl`) and `:explorer list | focus`: every session with its windows, parked sessions included, and a one-call, checked switch-and-focus across sessions. Groundwork for the 3D explorer (plan `docs/plans/milestone-3d-explorer.md`, phase 3X1).
- `explorer.open` / `:explorer open [--external]` / MCP `explorer_open`: opens a text view of the sessions and windows in a browser window, served by an on-demand loopback-only server with a one-time nonce, a scoped token (only `explorer.graph` and `explorer.focus`), a strict CSP and no CORS (phase 3X2). The explorer window is locked to its own origin: the nav bar, `:browser open` and `browser.control` refuse other URLs, and the browser session sends the page back to `about:blank` if the main frame leaves it. The lock follows the window's URL, so it also holds after a session restore. The 3D viewer is not in yet.
- Homebrew packaging: a formula template, `scripts/homebrew-formula.sh` and `scripts/homebrew-publish.sh`, and `docs/homebrew.md`. The tap `bilterm/homebrew-tap` is published with 3.10.0 (`brew install bilterm/tap/bilterm`); only Linux x86_64 is tested.

### Changed
- `:session list`, `:sessions`, bare `:session` and bare `:session switch` open a selectable popup listing every session, unsaved and parked ones included, instead of a status-line message.
- `scripts/verify.sh` has an `arch` stage (`scripts/arch-check.py`): file-size budgets and module dependency rules, with the map in `docs/CODEBASE_MAP.md`.

### Fixed
- Agents (Claude, agy and others started through a wrapper) are restarted after a session restore again, and the restored pane keeps its scrollback across clear-scrollback, reset, alternate-screen and resize sequences. Multi-line private keys are masked in captured scrollback and restore banners.
- `scripts/install.sh` downloads the musl archive on ARM64 Linux (it asked for a `gnu` archive that is not released, so the install failed).
- `scripts/install.sh --uninstall` removes every installed icon size and the SVG, not only the 256px icon.

## [3.10.0] - 2026-12-16

### Added
- Popup prompt editor for long prompts to AI coding agents (`:compose`, `Ctrl+X End`, `Ctrl+Alt+Space`): a floating editor with one private draft that survives hide and restart and a history of sent prompts. `Ctrl+S` pastes into the pane it was opened from as one bracketed paste without pressing Enter; `Alt+Enter` also submits. Multi-line text is never sent to a pane without bracketed paste.

### Changed
- The repository moved to `github.com/bilterm/bilterm` and the website to `bilterm.github.io/bilterm`. Old repository links redirect; the old website address does not.
- New windows start at the shell's own prompt instead of the floating command box (`default_prompt_mode`; `F4` still switches).
- The drawer is open at start-up (`[drawer] open`).
- Quitting and detaching from the keyboard, a menu, the window's close button or the Dock ask "are you sure?", default No (`confirm_quit`). RPC, `ctl`, signals and system shutdown do not ask.
- Session, window and pane are told apart everywhere: the drawer is an indented tree (`◈` session, `▣` window, `#id` pane; ASCII `S`/`W`), the Navigator drawer gained a window row, the tab bar, pill bar and menubar show `◈ session › ▣ layout`, and the current tab or pill is bracketed.
- Classic drawer rows are shorter: the Z-rank, spinner, sparkline and idle `✓ 0` are no longer shown on one-line rows.

### Fixed
- Quitting the in-process UI or GUI no longer ends `:ssh` panes, or the other terminals in their session: they move to the keeper like local shells.
- A host with an `:ssh` pane can be live-restarted or upgraded (`daemon restart --live`), which was refused before.
- The in-process GUI turns SIGHUP, SIGTERM and SIGINT into a quit, so its terminals are kept instead of hung up.
- Choosing Quit with the mouse in the terminal or in-process GUI now quits.

## [3.9.1] - 2026-12-15

### Fixed
- Windows: 3.9.0 did not compile for Windows (host links used a relay that lived in a Unix-only module), so it shipped without Windows archives. 3.9.1 has them.

## [3.9.0] - 2026-12-14

### Added
- `bilterm --remote NAME` resolves a `[remotes.NAME]` profile (`destination`, `port`, `identity_file`, new `bilterm_path`).
- `bilterm remote list|add|check`: manage named machines and verify ssh, the remote `bilterm` and its version, with a fix for each failure.

### Changed
- The default `--remote` command also searches `~/.cargo/bin`, `~/.local/bin`, `/usr/local/bin` and `/opt/homebrew/bin` on the remote, so `bilterm` no longer has to be on a non-interactive ssh `PATH`.
- API and MCP callers need `[api] allow_config_write = true` for `hosts.*` (all but `list`).

### Fixed
- `:hosts call NAME METHOD {json}` sends the parameters as typed; runs of spaces inside JSON strings are no longer collapsed.
- `bilterm --remote NAME` reports a config file that does not load instead of passing the profile name to ssh.
- `bilterm remote list|add|check` honour `-c FILE` / `--config FILE`, also when given before `remote`.
- `bilterm remote check` on a saved profile without `bilterm` says to set `bilterm_path` in the config file instead of suggesting an `add` that is refused.
- GUI: a panel at its own font scale (drawer, agents window and list, session map, clipboard window, traffic monitor) no longer paints over a window drawn above it, and the agents graph and Navigator icon textures stay under those windows too (#317).

## [3.8.1] - 2026-12-13

### Fixed
- Windows: 3.8.0 did not compile for Windows (a Unix-only kept-host lookup was called from session restore), so it shipped without Windows archives. 3.8.1 has them.

### Changed
- `scripts/ci-local.sh` type-checks the Windows build (stage `windows`; `SKIP` when the `x86_64-pc-windows-msvc` target is not installed).

## [3.8.0] - 2026-12-13

### Added
- The move-to-session picker (single and bulk) ends with a `+ New session...` row: it prompts for a name (prefilled with the typed filter), then creates the session holding the moved window(s). Invalid or existing names keep the prompt open, and `Esc` at either step creates nothing. An unmatched typed name highlights this row.
- Drag-to-session feedback: the drawer row under a dragged window is inverse with a `Drop to move into <session>` label, invalid targets are struck through with the reason, and the SESSION MAP highlights only the session under the pointer; all clear on release or `Esc`.
- Move-window dialog lists existing sessions (`Up`/`Down`/click to pick, scrolls). Typing filters the list (case-insensitive substring) and `Enter` acts on the highlighted match; The drawer `m` key opens this dialog directly instead of pre-filling `:window move`, and a window row of another session is refused with a hint instead of moving the active session's window of the same id.

### Fixed
- Move-window dialog: `:window move` from the palette, colon prompt or RPC no longer moves the active session's same-id window when a drawer row of another session is selected; typing the current session's exact name reports "already in session" instead of picking a longer match; a dialog left open across a session switch moves nothing.
- Dragging a drawer window row of a non-active session no longer moves (or reorders) the active session's window of the same id: the drop is refused with a hint. A drop of the active session's window is no longer lost when an earlier-listed session has a window with the same id.
- The move-window-to-session dialog is no longer clipped or flat: it sizes to its content, stays inside the terminal at any size (list shrinks first, never the frame), always casts a drop shadow and shows key hints.
- GUI: dragging a tiled window by its title bar onto a drawer at its own font scale now drops on the row drawn under the pointer, and the drag outline matches the drawer.
- GUI: a session map at its own font scale is drawn (it took input but was not painted).
- Input containment (`INPUT-C1`): an open overlay captures mouse, paste and keys, and nothing aimed at it reaches a pane drawn below. Root cause: pointer routing was a chain of per-window handlers that each hit-tested their own rect, so anything a handler did not claim (the part of Help, Palette, the menubar dropdown, the rename dialog, MCP and the side windows that no row or chip owned), and the drag/release after a press that closed an overlay, fell through to the panes; paste ignored overlays entirely (and the quick terminal pasted into the editor or browser under it); side windows that held the keyboard let unhandled keys, Ctrl chords and paste chords through to the pane; broadcast Enter in the quick terminal fanned out to every pane.
  - Everything drawn above the panes is listed once, in draw order, in the overlay registry (`src/wm/overlays.rs`). Pointer containment, window mouse dispatch (now top-most first where windows overlap) and the GUI's pane-pixel occlusion (which now also covers the session map, Mission Control HUD, tray strip, which-key popup, context and URL menus) read it; a new side window or modal does not compile, and a new renderer fails a test, until it joins.
  - Unclaimed pointer events on an overlay, and the drag/release of a consumed press, are swallowed; wheel and pointer motion afterwards work normally, a pane selection released over an overlay still ends, and any drag or release that starts in the focused quick terminal stays in it.
  - While a window holds the keyboard, no key reaches the pane except F-keys and Alt chords (so pane-scoped Ctrl/Shift chords such as copy and paste are held too), paste follows the keyboard, and the quick terminal is not part of broadcast.
  - RPC/MCP `pane.send_keys` chords that a window keeps from the pane now return an error (`key not delivered: ...`) instead of `"status": "dispatched"`; chords before it stay delivered and the rest are not sent. `pane.send`, `pane.exec`, raw `bytes`/`hex` and web input address a pane directly and are unaffected.
  - A restore chip, pane frame button or link banner hidden under an overlay (the quick terminal included) no longer acts on a click.
  - Panels at their own font scale (GUI) are hit-tested where they are drawn.
  - The GUI renderer takes the registry too, so a pane or panel at its own font scale no longer paints over the session map, HUD, which-key popup, menus or the rename dialog.
  - Leader paste (`p`, `v`, `]`) is refused while a window holds the keyboard.
  - Tests: `input::containment_tests`, `wm::overlays::tests`, `tests/api_error_paths.rs`.

### Added (focus dimming)
- Focus dimming: every pane except the focused one (tiled, stacked and floating) is drawn dimmed, and the drawer dims the rows of sessions other than the active one. Render-time only; terminal state, scrollback and PTY traffic are untouched. Config `[ui] dim_inactive_panes` (default true), `dim_strength` (0-100, default 38), `dim_inactive_sessions` (default true), `session_dim_strength` (default 20), `side_window_dim_strength` (default 12, unfocused floating side windows, follows `dim_inactive_panes`); runtime `:dim [panes|sessions|side] [on|off|toggle|<0-100>]` (`Action::Dim`). A lone pane is never dimmed. Truecolor text blends toward the background; 16/256-colour text uses the terminal's dim attribute. Inline images (sixel/kitty/pixel canvas) are not dimmed.

### Fixed (second restore trial)
- A live transfer (a quit's hand-off to a `kept-*` host, reattaching from it, `daemon restart --live`) now carries each pane's typed command and agent conversation id. Before, the next quit after a reattach wrote no commands and a later reboot resumed nothing.
- `bilterm ctl wm.command ":quit"` (and the other RPC colon commands) now ends the foreground UI when the command answers `quit`; it used to report quit and stay open.
- A session host that took sessions over (a keeper reattach, `daemon restart --live`) keeps their layout. It used to apply `default_layout_mode` on top, so a Stacked workspace came back Tiled.
- `bilterm daemon start main` with no flags starts the per-user session host with real PTYs, the attach socket and crash-journal recovery, the same as a plain `bilterm` does. It used to start a model-only host that showed one empty pane.
- codex is resumed: `codex resume <id>` in the typed line gives the pane its conversation id, so the restore relaunches it instead of parking it.
- Regression tests for a crash relaunch (with and without `layout_autosave`); both already hold on this branch.
- A shell that runs a command (`bash -c`, `zsh -lic`, `bash script.sh`, a pipeline) is parked on restore, as is `watch`. Load and memory gates, including the boot guard, apply to shells too.
- An agent restore slot stays occupied until a foreground program has produced output, or until any output when the foreground cannot be probed. Shell echo does not count as ready; the 25 s timeout still releases the slot. Back-pressure matches `429` only as its own number, and only in output written after the launch.
- Resume lines drop `env` / `exec` and other wrappers. A wrapper argument that is not the agent (`sudo -u user claude`) parks the original command.
- Safe mode after a death mid-restore queues bare shells and parks agents, ssh and other commands. The notice points at `:restore status` and `:restore now`, not `:restore all`.
- A scraped conversation is used only when it is the single file created after that pane's agent started in that pane's directory. An id a pane already holds is never overwritten. agy files record no directory, so they are not taken from a global pool.
- A pidfile is accepted only when its process start matches the foreground process. A file with no start time is ignored.
- `agent.session.report` uses the RPC connection's peer pid, not a pid in the JSON. ctl, MCP, and any report whose ancestry cannot be shown are refused.
- The running marker stays until the final snapshot, and any held-pid record, has been written. A failed snapshot or a checkpoint writer that does not finish within 2 s leaves the marker. An empty held-pid list does not relaunch while a kept session host is alive.
- `bilterm integration install` follows a settings symlink only when the target is a regular file named `settings.json`, `hooks.json` or `bilterm.json` and owned by this user. New directories are created mode `0700`.
- Load, memory, uptime and conversation-directory walks no longer run on the UI tick. The tick reads the last sample. A starting agent's resident size feeds the memory gate.
- Restoring the autosaved layout on startup no longer drops the conversation a clean quit recorded. The quit's snapshot replaces that layout and relaunches the agent.
- A session host's crash journal is `<state>/bilterm/journals/host-<name>.journal.toml` (`$XDG_STATE_HOME` or `~/.local/state`), so a logout does not delete it. A journal still in the runtime directory is adopted once.
- A session host announces `BILTERM_SOCKET` before it spawns any pane, including shells started before the listener serves.

### Added (restore every session, R6)
- Every session that was live at a quit, crash or host stop is recorded and comes back with its windows, panes, working directories and commands/agents, not only the one bilterm is started in. The session in front at quit is reopened (unless one is named); the others are restored when first focused (`background = "trickle"`: one at a time in the background). Ended sessions do not return; waiting ones are shown by `:session list` and `:restore status` / RPC / MCP.
- Switching sessions during a restore could type a queued command into the same pane id of the other session; restore jobs now belong to their session.
- Resuming after a clean quit kept the freshly started shell of a window instead of restoring it, so its command was not relaunched.

### Added (restore hardening, R5)
- A clean end writes a final snapshot before any program is signalled, tagged `quit_reason = "clean-quit"` (TUI, GUI, SIGTERM). The next plain start of the same session resumes it when nothing else was restored or reattached; it does not while the terminals still run in a quit's background host, with `[restore] mode = "off"`, or when every terminal had already ended by itself.
- A session host stopped by a signal (`bilterm daemon stop`, logout, reboot) keeps a final journal and restores it on its next start. `:quit --end` still leaves nothing.
- Boot guard: with uptime under 90 s or load per core above 0.5, the first launch waits for the load to settle (10 s quiet after a fresh boot, at most 60 s).
- Safe mode: if bilterm or its host died while a restore was still launching, the next start queues bare shells and parks agents, ssh and other commands (`:restore status`, then `:restore now <pane>`).
- Calibration replay test (46 panes, 27 agents, invented inventory).
- An agent started by a pane's own agent (for example `claude -p`) could replace the pane's session id through the hook. A hook report must come from the pane's foreground agent (process ancestry of the RPC connection's peer). A report with no peer, or whose ancestry cannot be shown, is refused.
- A parked pane restored a second time kept its pre-typed command after it was launched.

### Added (agent hooks and scrape fallbacks, R4)
- `bilterm integration install|uninstall|status [claude|codex|grok|agy|antigravity-cli]`: adds a session-start hook to that agent's own configuration so it reports its conversation id. Only ever run on request; merges with existing hooks (herdr's included), keeps file modes and key order, leaves `<file>.bilterm-bak` before the first change, and uninstall removes only bilterm's entries. The hook does nothing outside bilterm and never fails the agent. No opencode integration yet.
- RPC `agent.session.report {pane, agent, id, state?}`, `bilterm ctl agent.session --pane N --agent A --id ID`, MCP `bilterm_agent_control` action `session_report`. A reported id (`id_source = hook`) outranks every other source.
- Fallback for `cursor-agent` panes with no better source: the single conversation created after the agent started in that pane's directory. Two files, or two panes, assign nothing. agy files record no directory and are not scraped.

### Added (restore surfaces, R3)
- Restore state is visible and one gesture away. Every pane in the restore shows a chip on its top border (`⏳ #3 queued`, `▶ starting`, `⏸ parked`, `↻ retrying`, `✖ failed (n/3)`, `✔ resumed` for 20 s after a launch), in the TUI and the GUI (same cell grid). Clicking the chip launches that pane (`:restore now <pane>`). The chip is also in the drawer rows and the AGENTS list rows; parked and queued panes pass the AGENTS list `agents` filter, and `Enter` / click on such a row (or `Enter` / double click on a drawer row) launches the pane and focuses it. A launched pane never runs twice.
- Chord `Ctrl+X Insert` = `:restore all`: queues every parked pane for the paced launch. Bare `Ctrl+R` is not used: it is the prompt's fuzzy history search and the pane program's readline/agent chord. `:restore all` with nothing parked now answers "restore: nothing is parked".
- Restore summary toasts: "restoring 27 agents, 2 at a time (+N other panes); N parked: ..." when a wave starts and "restore done: 25 resumed, 2 parked" when its queue drains (`:restore all` also starts one).
- MCP tool `bilterm_restore` (`action` = `status` | `now` | `all` | `pause` | `resume`, `pane`): the mirror of `:restore` and `session.restore.*`, with the same `[api] allow_config_write` gate for `now` / `all`.

### Changed
- Session restore is paced instead of a burst (R1 of `docs/plans/session-restore-resume.md`). Restoring a session, recovering after an unclean shutdown and `:session relaunch` no longer write every pane's saved command into its PTY at once; they enqueue it in a new pure, clock-injected `RestoreScheduler` (`src/wm/restore_sched.rs`) that the WindowManager tick drives next to `resilience_tick`. Commands are classified (agent from the agent registry, ssh/mosh/`tmux attach`, watchers such as `htop`/`vim`/`tail -f`, gui, other, plain shell) and each class has a cap on commands starting at once and a minimum spacing (agents: 2 at a time, 2 s plus 0-1 s deterministic jitter; ssh: 4 total and 2 per host; watchers/other: 4; gui: 1). Order is focused session, focused pane, visible panes, then most recently used; panes of unfocused sessions wait until the session is focused (`background = "on-focus"`) or the focused one drained (`"trickle"`). "Ready" is PTY output quiet for 1.5 s after the first output (for an agent, only after a foreground program is seen; shell echo does not count), or a 25 s timeout. Launches are deferred (never dropped) while load per core is at or above `load_ceiling` or available memory is under twice the class estimate (`/proc/loadavg` and `/proc/meminfo` on Linux, `sysctl` and `vm_stat` on macOS). Provider back-pressure (429, rate limit, overloaded in an agent's output within 10 s of its launch) pauses the agent class for 30 s, doubling to 5 min, and halves agent concurrency until an agent later starts cleanly. A command that exits unclean within 10 s is retried with the `daemon::restart_policy` backoff (2 s doubling to 60 s) and given up after 3 failures in 5 minutes.
- Typed commands that are not a known agent, ssh session or watcher are now parked on restore: tracked, shown as a `parked` status banner with the command pre-typed in the prompt editor, and never run until you press Enter or use `:restore now` / `:restore all`. `session_restore_processes = true` keeps its meaning of also auto-running those. Agents, ssh sessions and watchers now relaunch by default (paced) because `[restore] mode = "resume"` is the default; `layout-only` parks everything and `off` neither queues nor parks. Agents without a known session id are parked (see Added); a fresh start could open the wrong conversation.

### Added
- Agent conversation identity and exact resume (R2 of `docs/plans/session-restore-resume.md`). Session files move to format v2: `SavedPaneState` gains an optional `agent` table (`agent`, `session_id`, `id_source` = hook|pidfile|argv|scrape|none, `resume_flags`, `fg_pid_start`, `observed_at`; every field optional, empty ones are not written). v1 files load unchanged and an older build refuses v2 with its normal "newer format" message. The foreground probe (`src/wm/fg_probe.rs`) now also returns the foreground pid, its start time (Linux `/proc/<pid>/stat` starttime, macOS `proc_pidinfo`), whether the shell is in front, and up to 16 capped arguments. `src/wm/agent_ident.rs` finds the id: claude `~/.claude/sessions/<pid>.json`, grok `~/.grok/active_sessions.json` (matched by foreground pid and process start, so a reused pid or a file with no start is ignored), then `--conversation`/`-r` (agy) and `--resume` (cursor-agent, grok, claude) in argv; files are capped at 64 KiB, must be regular files, and ids must be 8-64 characters of `[A-Za-z0-9_-]`. The read happens on the existing 1 s activity probe at most once per 5 s per agent pane, and the checkpoint reads the cached value. `src/wm/agent_resume.rs` rebuilds the command: claude/cursor-agent/grok `--resume <id>`, agy `--conversation <id>`, codex `resume <id>`; continue/resume flags and prompt arguments are dropped, other flags (`--model X`, `--mode accept-edits`) are kept and shell-quoted, and one-shot (`-p`), other-subcommand or shell-metacharacter lines are not resumed. On restore an agent with an id is enqueued with its resume line; an agent without one, or without an adapter (`gemini`), is parked with the typed command pre-typed. `:restore status` (and the RPC rows) show a per-pane `note` (`resume claude dc065859... (pidfile)`). An agent whose foreground returns to the shell within 10 s of its launch now counts as a failed launch (backoff, give up after 3).
- `:restore status | now [pane] | all | pause | resume` (`Action::RestoreStatus|RestoreNow|RestoreAll|RestorePause|RestoreResume`), RPC `session.restore.status|now|pause|resume` (`now` needs `[api] allow_config_write`), a palette entry per verb and Tab completion.
- `[restore]` config table: `mode` (`resume`|`layout-only`|`off`, default `resume`), `background` (`on-focus` default | `trickle`), `agent_concurrency` (2), `agent_spacing_ms` (2000), `load_ceiling` (0.75).

- Semantic addressing S2 (`docs/plans/semantic-addressing.md`): `:sem resolve|explain @phrase`, `:go @phrase`, `bilterm sem resolve|explain|go PHRASE [--json]`, RPC `sem.resolve` and MCP `bilterm_sem_resolve` (36 tools) all lower to `Action::Semantic` and return the same ranked, explainable result. Facts come from pane titles, cwd segments, program names and agent kind (never screen text; secret-looking command lines are dropped). `go` focuses the top hit and says so when the result is ambiguous.

- Semantic addressing S3: per-pane aliases (`:alias NAME|clear [--pane ID]`, `bilterm sem alias`, RPC `sem.alias`, MCP `bilterm_sem_alias`, 37 tools), saved with the layout (`alias` in the session file; older files load unchanged); an optional user concepts file `<config dir>/semantic/concepts.txt` (synonym groups such as `deploy~ship~release`, read through private-file rules, size and line capped, bad lines skipped, reloaded when its mtime changes); and `@phrase` accepted by pane targets (RPC `selector` and `pane_id`, `bilterm find --pane`, `:find --pane`, `bilterm coords format --pane`) through one `resolve_target` seam that refuses an ambiguous or unmatched phrase with the candidate list instead of guessing. Behaviour change: an `@name` selector that is not a state word or an exact agent name now needs a unique semantic match (it used to take the lowest-id substring match).

## [3.7.0] - 2026-12-06

Session UX wave 1 plus the thin GUI, live host upgrade and agent badges. Decisions for this release: the wave-1 features are on by default (the tray and GROUPS window stay inert until used); the chat bridge stays opt-in (`chat-bridge` feature, not in release binaries); the thin-GUI default flip is deferred until an opt-in soak (`gui_ui_mode` stays empty = in-process GUI); Windows archives ship with the new windows marked unverified on a real display.

### Known gaps
- GUI vector badge shapes for agent badges are not rendered yet: the GUI draws the badge glyph through the cell grid.
- No Windows foreground-process probe: badges on Windows fall back to the running command and window title.
- No runtime toggle for badges beyond the config key `[agents.badges] enabled`.
- Tray and GROUPS GUI vector layers are tested headlessly; macOS and Windows display QA is pending (`docs/plans/release-3.7.0.md`). Windows is unverified.
- The macOS thin GUI window does not repaint during a live resize; Windows thin GUI waits for the named-pipe transport.
- Chat bridge: `agent.interrupt` is the only call that records the bridge source label.

### Added
- Pane scrollbars: terminal windows show a vertical scrollbar on the right frame border (rows between the resize corners), or on the canvas's last column when windows have no frame (`--minimal`, Zen). Thumb height is `rows / (scrollback rows + rows)` of the track and its position follows the scroll offset (bottom = live). Click the track above or below the thumb to page up or down by one screen; drag the thumb to scroll proportionally (the drag keeps going when the pointer leaves the column); the wheel is unchanged; `Alt`/`Ctrl`/`Shift` + click on the border still resizes. New config key `scrollbar = "auto"|"on"|"off"` (`:set scrollbar ...`, lowers to `Action::ConfigSet`): `auto` (default) shows it only while the pane has history and not on the alternate screen, `on` always draws it (a dim track with no history), `off` hides it. Glyphs come from the glyph pack (`GlyphSet::scroll_track|scroll_thumb`, ASCII `|`/`#`). Drawn after the cached canvas layer, so the canvas cache key is unchanged; the GUI gets it through the cell grid. Tests: `ui::pane_scrollbar::tests` (geometry, config, render, click/drag).
- Send Alt+key and literal bytes to a pane without the physical Alt key (for Claude Code's Meta+M "send a follow-up message" when macOS or the terminal eats Alt/Option+M): leader `Enter` (also leader `Ctrl+M`) sends Meta+M to the focused pane, leader `Backspace` arms a meta prefix (the next key goes as Alt+key, `Esc` cancels; `key_mode: "meta"` in `keys.*` results). Both lower to the new `Action::Send` (`:send --alt <key>`, `:send --meta`) and encode the key like a real keypress (kitty keyboard protocol honoured). `:send <bytes>` / `:send --hex <hex>` write literal bytes with a strict escape grammar (`\e \r \n \t \\ \xHH \u{H..}`, max 4096 bytes, unknown escapes rejected). RPC `pane.send_keys` gains a raw form `{bytes|hex, pane_id|selector|pane_key, allow_echo_lock, from_pane}` with the `pane.send` guards (PROT, browser window, `!ECHO LOCK`); MCP `bilterm_send_keys` and `bilterm ctl pane.send_keys '{"hex":"1b6d"}'` reach it. Leader `Ctrl+M` used to open the menu on kitty/GUI keyboards; `<L> m` still does. Tests: `src/wm/send_bytes_tests.rs`, `tests/send_raw_bytes.rs`.
- Session UX wave 1 (plans in `docs/plans/milestones-index.md`), all on by default:
  - Quick terminal (QT1): per-session `:quake` (RPC `quick.toggle|size|state`, MCP via `bilterm_window_manage`); Window-mode size keys `D F H V Y U B N O`; cwd selector over the session's pane directories; per-session or global scope.
  - Drag window to session (DW1): drag a window onto another session in the drawer (`[move to <session>]` chip); the quick terminal refuses a drag.
  - Minimize tray (TR1): a tray strip inside the session window (`:window minimize|restore|shade`, `:min`, `:tray`, RPC `tray.*`, Window-mode `_` `+` `T`, `[tray]` config). See user guide chapter 03 (section 4a).
  - Browser window (BW1): the browser as its own PTY-less window (`:browser window`, Window-mode `W`, RPC `browser.window`).
  - GROUPS window (AV0): a tree over sessions with a status rollup per session (`:groupview`, Window-mode `G`, RPC `groupview.tree`, MCP `bilterm_agents_list` with `view:"tree"`).
  - GUI tray and GROUPS vector layers (#285): a tinted chip backdrop under the tray strip's `[n title]` chips and one rollup bar per session row in the GROUPS window, drawn in the in-process and the thin GUI with the same pixels, clipped under windows drawn above them; both panels are always drawn at 100 percent. Tests: `tests/tray_surfaces.rs`, `tests/group_view_surfaces.rs`, `thin::gui_paint_tests::host_rendered_tray_and_groups_textures_match_the_in_process_ones`.
- One-line installer: `curl -fsSL .../scripts/install.sh | bash` installs the latest release for Linux and macOS (x86_64, arm64), verified against `SHA256SUMS`; `--tag`, `--prefix` and `--from-source` are available (README).
- Agent and program badges: the drawer window rows, the minimize tray chips and the pane title bar show `<glyph> <label>` for the agent CLI running in a window (claude, codex, gemini, agy, cursor, grok, pi, opencode, aider, goose, amp, qwen, crush, copilot, ollama), or the foreground program (`$ bash`, `✎ vim`, `⇄ ssh`) when it is not an agent. Each pane keeps a private `PaneActivity { agent, process }`, refreshed once a second for every pane (not only automatically named ones) from the foreground process group: `/proc` on Linux, libproc `proc_name` plus a bounds-checked `KERN_PROCARGS2` parse on macOS; Windows falls back to the running command and window title. One registry (`src/wm/agent_registry.rs`) holds id, label, exact program names, single-cell glyph with an ASCII fallback for the ASCII/CP437 glyph packs, accent colour and a GUI badge spec (letter + shape); glyphs are generic symbols, not vendor logos. Short names (`pi`, `amp`, `crush`) match only as exact program names, never in titles. `[agents.<name>]` profiles may set `label`, `icon` (one cell) and `color` (`#rrggbb`); `[agents.badges] enabled = false` hides the badges. RPC `workspace.status` and `pane.list` (MCP via the same payloads) gain an additive `activity` object (`agent`, `process`, `label`, `icon`, `color`, `badge`). macOS code is cross-checked but not run on a Mac. Tests: `src/wm/pane_activity_tests.rs`, `src/wm/fg_probe.rs`, `src/wm/agent_registry.rs`.
- Chat bridge skeleton (opt-in `chat-bridge` feature, off by default and not in release binaries, no new dependencies): `bilterm bridge init|check|run --mock`; RPC `agent.interrupt`, `agent.events`, `pane_key`.
- Thin GUI (thin-client plan PR 11, opt-in): `bilterm --thin-gui` opens a native window (Linux/X11 and macOS) that is a thin client of the per-user host `main`, so closing or killing the window leaves every terminal running and the next launch shows the same screen. New config `gui_ui_mode` makes it persistent: `gui_ui_mode = "thin"` opens the thin GUI for a bare GUI launch (`-G`/`--gui` alone or with `-c FILE`, `BILTERM_GUI=1`, a desktop launcher, `Bilterm.app`); `"in-process"`, empty (default) or unknown values keep the in-process GUI. `--in-process` always wins (also over `--thin-gui`) and is the fallback; session flags and `--remote`/`--socket` with `-G` keep the in-process GUI; `ui_mode` and `gui_ui_mode` are independent. The default for GUI launches stays in-process until an opt-in soak and the maintainer's approval (`thin::DEFAULT_GUI_UI`). Font zoom is client-local (`Ctrl+=`/`Ctrl+-`/`Ctrl+0`/`Ctrl+wheel` on X11, `Cmd+=`/`Cmd+-`/`Cmd+0`/`Cmd`/`Ctrl`+wheel on macOS); the host's `:font` / `:fontsize` reach the window as a font notice; canvas, Tektronix and agents scenes arrive as pixel surfaces at the window's cell size, clipped under overlays and offset while smooth-scrolling, with larger per-surface caps for GUI clients (32 MiB and 4096 px per surface, 48 MiB frames, 64 MiB/s). No per-pane font scale. See `docs/user-guide/19-thin-gui.md`. Tests: `thin::tests` (`gui_ui_mode` parse and default, bare GUI launch, CLI precedence, config file), `tests/thin_gui_x11_e2e.rs`.
- Live host upgrade from the thin client (thin-client PR 12): when the client attaches to an older (or different-build) local host, the skew notice asks whether to upgrade it live to the client's build; `y` then `Enter` accepts (anything else, or the 25 s timeout, keeps the host; the other key still reaches the shell). `bilterm --upgrade-host` accepts without asking, also for a host too old to serve the thin client. The upgrade is `daemon restart --live` with the client's binary: stage/commit/rollback hand-over, every shell keeps its PID, attached clients reconnect, and a failure rolls back with the old host serving every pane. Never offered for a newer host or a `--remote`/`--socket` host; nothing happens without an explicit yes. `daemon restart --live` of a supervised host now starts the new host under a fresh supervisor (`bilterm supervisor ... --takeover`, same restart policy and limits, same host log) that stays silent until the hand-over commits and never restarts a takeover host that failed before it, so crash restarts keep working after an upgrade. Tests: `tests/thin_live_upgrade_e2e.rs` (accept, decline, `--upgrade-host`, commit fault rollback, remote refusal, opt-in real N-1 release via `scripts/handover-n1.sh`); debug-build-only seams `BILTERM_FAKE_HOST_VERSION` and `BILTERM_FAULT_TAKEOVER_COMMIT`.
- Agent traffic window: a legend row under the graph (node colour per agent state, "brighter edge = more recent"; shown when the graph pane is at least 16x8) and empty states (the graph says `no agent traffic yet - try :agents demo`, the conversation lists ways to produce traffic or says that the filters hide every line). Graph nodes and conversation lines show a pane's agent-mail mailbox name (`AgentMailRegistry::name_for_pane`) when it has one, else `#<id>`; `:agents filter agent` takes the name or `#<id>`. Closed panes that spoke keep a muted node (`SceneNode::closed`). RPC `pane.send_keys` accepts `from_pane` like `pane.exec` and `pane.send`. Tests: `tests/agents_traffic_audit.rs` (attribution end to end through the automation dispatcher, label fallback, label collisions at 6 sizes with 2/5/12 agents, hit-testing, legend, empty states, fade, HUD arcs, 6 insta snapshots, a load test with 64 KiB of output per pane per frame and 300 bus events per frame).

- Default pane names for agent coordination: every pane gets a unique mailbox name when it opens (`<kind>-<serial>`: `shell-1`, `claude-2`, `ssh-buildbox-3`, `editor-4`), so agents can address each other without `:agent name`. The kind comes from what runs in the pane (known agent CLIs and `[agents.<name>]` profiles via the running command, the window title and, on Linux, the foreground process; `ssh-<host>` / `tmux-<host>` / `remote-<host>`; `editor`; else `shell`). A default `shell-<n>` name is upgraded once to `<agent>-<n>` when an agent starts in the pane (inbox moved along), then never changes; `:agent name` overrides it and is never replaced (claiming another pane's explicit name is refused). Names are kept in saved layouts, the host crash journal and live session transfer, survive session switches, and are freed when the pane closes. Exposed as `agent_name` in `workspace.status` and `pane.list`, an `auto` flag in `:agent list`, `@<name>` selectors (exact match first) and `:focus <name>` / `:focus @<name>` (`Action::FocusPaneNamed`). Tests: `src/wm/pane_names_tests.rs`.

### Changed
- The agent mailbox (`:agent send|inbox|ack|list|broadcast`, RPC `agent.*`, MCP `bilterm_agent_mail`) is on by default. New config key `[agents.mail] enabled` (default `true`) turns it off at start-up; `:agent enable on|off` still switches it at runtime. `[api] allow_agent_messaging` is no longer read (it was never applied at start-up). Safety limits are unchanged (8 KiB bodies, 32 messages per sender per minute, 64-deep inboxes, 8-hop loop guard, no injection into password prompts or full-screen programs) and no new transport is opened. Editor artifact broadcasts skip editor windows.
- Window frames show ids on every pane and make the focused pane unmistakable. Each title bar now starts with an id chip (`#N`, plus the tmux `%M` pane and the agent-mail name when there are any) on focused and unfocused windows alike, also under `:chrome title focused` (title text stays hidden there). The focused window gets a heavy outline (double on Legacy, heavy `┏━┓` on modern looks instead of the rounded frame both used to share), a bold border, a filled id chip and a `● ACTIVE` chip in the accent colour. Narrow windows cut the title first (with `…`), then `ACTIVE`, then the mail name, so the id and focus marker stay; the title no longer runs under the `[_][□][X]` controls. The ` [#N]` suffix embedded in pane titles is no longer repeated in the frame. `:chrome title none` / `--minimal` hide the chips and the heavy outline as before. New `src/ui/pane_frame.rs`; tests `tests/pane_frame_ids_focus.rs` and unit tests in `pane_frame`.
- `scripts/ci-local.sh` now runs the N-1 -> N live hand-over test (stage `n1`, `scripts/handover-n1.sh`): by default it builds the newest release tag older than HEAD (`vX.Y.Z`, suffixed tags like `-dos1` excluded) once, caches it under `$CARGO_TARGET_DIR/n1/<tag>`, and runs `a_real_previous_release_host_hands_over_to_this_build` against it. It reports `SKIP` (not a failure) on Windows, when there is no older tag, or when the tag does not build (`handover-n1.sh` exit 3). `--quick` leaves it out, and `scripts/verify.sh` is unchanged.
- Thin client is the default TUI on Linux and macOS (thin-client PR 10): a bare `bilterm` (no arguments, or only `-c FILE`) now starts or finds the per-user supervised host `main` and attaches to it, so terminals survive the UI being killed or its terminal closing; `:quit` detaches, `:quit --end` ends the host. To get the old in-process UI back, set `ui_mode = "in-process"` in `config.toml` or run `bilterm --in-process` (kept for at least two releases). `ui_mode` now defaults to empty (= platform default); `"thin"` / `"in-process"` pin it, unknown values fall back to the default without a warning. Unchanged: Windows stays in-process by default (the thin client needs the Unix attach socket; named pipes come later), session subcommands and flags (`new`, `-n`, `-B`, `-a`, `--fresh`, `-s`) still start the in-process UI, `--remote`/`--socket` are always thin, and `-G`/`--gui` and desktop launches still open the GUI. Terminals kept by an earlier in-process quit are adopted into `main` on its first start.
- `bilterm --tui` counts as a bare launch (thin-client PR 10 follow-up): alone or with only `-c FILE` it gets the same UI as plain `bilterm` (thin client on Linux/macOS, in-process on Windows, honouring `ui_mode` and `--in-process`) instead of always the in-process UI. This includes the terminal UI started after a failed GUI start (`launcher::fall_back_to_tui` runs `bilterm --tui ...`), so a bare GUI launch that falls back now attaches to `main`. `--tui` together with a session flag (`new`, `-n`, `-B`, `-a`, `--fresh`, `-s`) still starts the in-process UI. Tests: `thin::tests::tui_alone_counts_as_a_bare_launch`, `tests/thin_client_e2e.rs` (`tui_launch_is_the_thin_client_by_default`, `tui_launch_honours_ui_mode_in_process`, `failed_gui_start_falls_back_to_the_thin_client`).

### Fixed
- Daemon and host start race: a new daemon's JSON-RPC and attach sockets are now bound under a temporary name, made `0600`, and renamed into place, so a socket file always accepts. Before, a launcher's readiness poll (or any stale-socket sweep) connecting between `bind` and `listen` got `ECONNREFUSED`, deleted the fresh socket, and the host died on `ENOENT`; the supervisor's restart then outlasted the fixed 3 s start wait (`timed out waiting for daemon 'main' socket to become ready`). The start wait is now 20 s and ends early when the supervisor exits.
- `bilterm --upgrade-host --remote HOST` (or `--thin`/`--remote`/`--socket`) run without a terminal on macOS counted as a desktop launch and opened the in-process GUI, which ignored the flags and never exited. Terminal-client flags now rule out the GUI default, and an impossible thin command line (`--upgrade-host` with a remote, a malformed `--remote`/`--socket`) exits 2 before any GUI or terminal relaunch. `tests/thin_live_upgrade_e2e.rs` now reaps its processes on macOS (`tests/common/procs.rs`) and bounds every helper command.
- Agent traffic attribution of mailbox messages: `:agent broadcast` drew every recipient edge from the active pane instead of the real sender (the `from` pane, or the operator), and an operator `:agent send` with no named pane was drawn as `api` instead of `you`. Both now use the sender's pane when the name belongs to one, `api` for API-originated calls and `you` otherwise. Test: `wm::pane_names::tests::mail_traffic_is_drawn_from_the_real_sender`.
- Traffic Monitor (`:traffic`, bytes) audit: changing one `[traffic]` config key no longer overwrites runtime toggles (`:traffic oia on` re-enabled metering after `:traffic disable`); `traffic.snapshot` / `:traffic show` report the live `enabled` state and the title shows ` OFF`; bytes counted across a clock gap are spread over the missed seconds instead of spiking RX/s and PEAK; the Direction group counted EV/s, message and escape rates in both rx and tx rows; ESC% is now the last-10-s share (lifetime fallback, capped at 100) instead of a lifetime ratio that read ~0% for long-lived panes; overflow channels (past 256) get their own `overflow` origin instead of being credited to `local`; local `tmux -CC` pane payload is attributed to `tmux-local`; `:traffic up` after a Locality drill restores the locality filter; the `[o][□][×]` title badges were misaligned with the frame controls (stray brackets) and hit-test the same cells now; at small sizes the footer sat on the border and a window too small to draw still swallowed clicks (new 20x9 render minimum shared by renderer and hit-test); `:traffic dock` / filter focus on a closed window now open it fully (focus, classification); wheel scrolling keeps the selection visible; the VT worker counted PTY tx bytes for failed writes. Tests: `tests/phase64_traffic_audit.rs` (3 snapshots at 40x12, 200x60, empty 80x24, 300-channel overflow conservation) and unit tests in `src/traffic/{meter,fixture}.rs`.
- Agent traffic graph labels overlapped in dense graphs (5+ agents, small windows) and could hide other nodes' dots; placement is now collision-free and shared by the terminal, GUI and mouse hit-test (`graph_raster::label_cells`), so a click on a label always hits the node it names.
- RPC/MCP `pane.send_keys` ignored `from_pane` and always drew the chords from `api`.
- A fading edge could freeze up to one redraw interval brighter than its floor (the last redraw happened before the fade window ended); the window now redraws once more after the fade window.
- Mission Control HUD traffic arcs kept the oldest 16 pairs of the last 30 s instead of the newest, and drew arcs for a pane talking to itself or to a closed pane.
- The agent traffic window's disabled compose line pointed at "Phase 51" instead of the working `:agent send <to> <text>`.
- The conversation pane collected its lines twice per frame and searched them linearly per visible row; it now collects once and binary-searches by sequence number.
- Doubled command after a host crash ("ccecho"): the host crash journal is flushed every 3 s, so a host killed right after `cc` + Enter still had the draft `cc` journaled; recovery restored it into the prompt and the next typing ran `ccecho ...`. Every command submission now bumps a process-wide counter (`pane::submit_sequence`), and the host tick (`HostJournalStore::tick`) writes the journal at once when it changed, so the submitted draft never outlives the submit. Restore behaviour is unchanged. Test: `wm::host_journal::tests::submit_flushes_the_journal_at_once_so_no_stale_draft_survives`.
- `scripts/build-windows-vm.sh --dos` was ignored: the argument loop shifted every argument away before `release_dos_init "$@"` ran, so the "DOS" run rebuilt the normal archive. The script now passes the saved argument list; `scripts/tests/release_dos_names_test.sh` checks it. (Workaround for older checkouts: `BILTERM_FEATURES=dos`.)

## [3.6.0] - 2026-12-03

### Changed
- Tabbed layout follow-ups: the Window menu gains `Tabbed` (`:layout tabbed`) and "Toggle Stack/Tile" is renamed `Cycle Layout` (`:layout cycle`, mnemonic `L`). `Alt+1..9` selects tab N (`Action::TabSelect`) while the tabbed layout is active, also over raw passthrough like before; in Tiled and Stacked it still focuses window id N. The Navigator pill bar (non-Legacy appearance profiles) is hidden while the tabbed layout is active, so only the tab bar lists windows, and returns when you leave it (`WindowManager::shell_layout` / `shows_pill_bar`, `ShellLayout::compute_with`). Tests in `src/wm/tabbed_tests.rs`.

### Fixed
- Flaky test `vt_worker_handle_tracks_block_page_hold_and_advances_across_thread_seam` (`tests/smooth_and_mainframe_page_scrolling.rs`): it waited a fixed 4 s for the real shell's output and its child exited after `sleep 0.2`, which ends the VT worker loop (PTY EOF) so `page_back`/`page_advance` could go unprocessed under a loaded `scripts/verify.sh` run. It now polls each condition with a 30 s deadline and a named timeout message, and the child stays alive (`sleep 60`, killed when the handle drops). The sibling live-shell wait in `tests/vt_worker_and_snapshot_seam.rs` goes from 5 s to 30 s. Assertions unchanged.
- Thin client (`bilterm --thin`) no longer shows a false "host is a different build" notice when client and host are the same dev build. The attach host advertised `CARGO_PKG_VERSION` (`3.5.0`) in `HelloOk.host_version` while the client compared its `git describe` version (`3.5.0-4-gabc-dirty`), so every untagged build mismatched itself. The host now advertises `version_info::VERSION` (`attach::host::advertised_version`). Tests in `src/thin/skew.rs` cover the identical-build and real-skew cases.
- Tests are hermetic under plain `cargo test`: about 30 test binaries wrote sessions (including `sessions/default.toml`, overwriting the developer's saved session), history and logs into the real `~/.local/state/bilterm`. `.cargo/config.toml` now runs every test binary (unix) through `scripts/test-sandbox-runner.sh`, which points HOME, USERPROFILE, XDG_{CONFIG,STATE,DATA,CACHE}_HOME and APPDATA/LOCALAPPDATA at a throwaway temp tree (spawned bilterm and shell processes inherit it); `cargo run` is untouched and `scripts/verify.sh` (already sandboxed) is not nested. Guard: `tests/test_sandbox_guard.rs` fails if a test binary runs outside the sandbox.
- Copying a mouse or copy-mode stream selection that crosses a soft-wrapped row no longer inserts a newline at the wrap point (`RowSnapshot.wrapped` is now filled from the VT engine).
- Issue #93 (remaining paths): in-place reloads no longer end running programs. Restoring the active session (`:session restore` / its own name, RPC `session.restore`), `:window undo` / `:session undo` and unclean-run checkpoint recovery now rebind each live window into the restored layout by id (no new shell is spawned for it) and park live windows the layout does not name as a background session `<session>-kept[-N]`, with a status-line note. `:session new <active name>` (in-place reset) moves the running windows to `<session>-kept` too. Only windows without a running program are rebuilt. Multi-keeper recheck: several adopted `kept-*` hosts survive every kind of session switch (`tests/multi_keeper_session_switch.rs`).
- Issue #93 (sibling paths): `:session restore <other>`, RPC `session.restore` and `:profile switch|next|prev <saved>` replaced the live panes with the saved layout, dropping them and killing their programs (`claude`, `ssh`/`herdr`, ...). A restore of any session other than the active one, and a switch to a saved layout profile, now park the outgoing session live in the background (`SES-01`) exactly like `:session switch`; switch back to find the same processes. Restoring the active session by its own name still reloads it in place (explicit reset). `switch_or_create_session` itself was already fixed in a6a51ef; regression tests added (`tests/session_switch_keeps_programs.rs`).

### Added
- Tabbed layout: a third workspace layout mode next to Tiled and Stacked. One window at a time fills the workspace under a one-row tab bar (position number, title, active tab highlighted, `!` attention / `*` busy markers, `…` truncation, scrolling with `<` / `>` markers when tabs overflow). Select with `:layout tabbed` (`tabs`, `tab`), Window mode `b`, the layout cycle (now Tiled -> Stacked -> Tabbed), `default_layout_mode = "tabbed"` in `config.toml`, or `wm.command` / MCP `bilterm_command`. Tabs follow the session window order; `:tab next|prev` / `:deck` / `Ctrl+Tab` / Window-mode arrows walk them, new `:tab <n>` / `:tab select <n>` (`Action::TabSelect`) jumps to one, click selects, wheel steps, middle-click closes (via `remove_pane`). Hidden tabs keep running at the content size. Saved and restored with sessions (`layout_mode = "Tabbed"`); `layout_mode` now deserializes leniently, so old files load unchanged and an unknown value loads as Tiled. RPC/MCP state reports `"tabbed"`. Works in the thin client (host-composed). New `src/wm/tabbed.rs`, `src/ui/tab_bar.rs`, `src/input/tab_bar_mouse.rs`; tests `src/wm/tabbed_tests.rs`. User guide chapter 3, section 3a.
- Clickable URLs (`URL-01`, user guide chapter 18): a left click on an `http`/`https`/`file`/`mailto` URL in a pane selects the URL's whole extent (also when it wraps across rows; trailing punctuation and unbalanced brackets trimmed) and opens it in the default browser; a drag that starts on a URL stays a drag selection, and programs with mouse reporting keep plain clicks (`Shift`+click selects/opens, as for drag selection). A right click on a URL opens a menu: default browser, each installed browser (PATH programs on Linux, `.app` bundles on macOS, known install paths on Windows) and "Copy URL". New `:open-url [browser] [url]` and `:url-menu [url|next|prev|pick N|close]` (`Action::OpenUrl` / `Action::UrlMenu`, palette, help, completion, `wm.command`/MCP; API opens need `[api] allow_config_write = true` like `:web external`). Config `[browser] url_click = "open"|"select"|"off"`, `url_click_modifier = "none"|"shift"`, `url_browser = "<id>"`. Openers get the URL as one argv element (never a shell); only those four schemes, no control characters, quotes, spaces or leading `-`. Thin/remote clients: the host sends a new v2 `OpenUrl` message (type `0x90`, capability `open_url`, client browser ids in `ClientInfo.browsers`) to the client that clicked, which re-validates it and opens it on its own machine only within 10 s of a local click or key; a client without the capability gets a status message and nothing opens on the host. Tests inject an opener (`WindowManager::set_url_opener`), so no test launches a browser.
- Thin client over ssh and named sockets: `bilterm --remote [USER@]HOST` (thin client on this machine, host `main` on HOST) spawns `ssh -T -o ServerAliveInterval=15 -o ServerAliveCountMax=3 -- HOST bilterm attach-proxy` and speaks the attach protocol over its stdin/stdout; `bilterm --socket PATH` attaches to the given attach socket (for example an `ssh -L` forward) without starting or checking a local host. Both select the thin client without `--thin` and are mutually exclusive. The destination is validated (no leading `-`, whitespace or control characters) and passed after `--`, never through a shell; `BILTERM_REMOTE_COMMAND` overrides the command as a whitespace-split argv template with a `{dest}` token. The first remote connection happens before raw mode so ssh can prompt; reconnects use `BatchMode=yes` and `attach-proxy --no-start`, respawn the command with the local client's backoff and 60 s budget, and show `connection to HOST lost (...)` with the command's last stderr lines. Status says `attached to host main on HOST`. The thin client now runs over a boxed stream (`src/thin/{transport,connect}.rs`, `Link::connect_with_timeout`). Tests: flag parsing, destination validation, template expansion, stderr capture, and real-binary e2e (`tests/thin_remote_e2e.rs`: `--socket` attach and detach, `--remote` through the real `bilterm attach-proxy`, `:quit --end`, the remote command's stderr on failure). User guide chapter 15: "Thin client on another machine".
- attach-proxy: `bilterm attach-proxy [--host NAME] [--no-start]` relays a host's attach socket over its stdin/stdout (finds or starts the host like `--thin`; `--no-start` exits 1 if it is not serving attach) so a thin client on another machine can attach over `ssh -T DEST bilterm attach-proxy`. stdout carries only protocol bytes, no TTY needed, exit 0 when either side closes, the host is never signalled. Help lists it and the client flags `--thin --remote [USER@]HOST` (`BILTERM_REMOTE_COMMAND` overrides ssh) and `--thin --socket PATH`. Unix only. Tests: `tests/attach_proxy_e2e.rs`.
- Keeper adoption into `main` (thin-client PR 7): the supervised per-user host `main` adopts every live `kept-<pid>` keeper (left by an in-process quit hand-off) on start, so sessions kept by the old UI appear in `main` with the same shells and background processes (PIDs unchanged, nothing signalled; collisions get `-2`, `-3`; `auto_reattach = false` opts out). When `main` is already running, `bilterm --thin` asks each keeper to push its sessions into it (`session.transfer` to the host's accept socket, done under the ensure lock); a keeper that fails is left untouched; a session host now suffixes (rather than refuses) a colliding session offered by a retiring sender. Stable socket: hosted, the alias lineage degenerates to a constant: shells created in a session host get `<runtime>/stable/host-<name>.sock` (a symlink to the host control socket, so it survives host restarts) and every control-socket path an adopted keeper's old UI handed out is re-pointed at the host. New `daemon::host_adopt`, `stable_socket::{announce_hosted, hosted_primary, link_keeper_aliases}`, `reattach_to_kept_host_opts`; tests `tests/auto_reattach_host_e2e.rs`.
- Thin-client image/clipboard sideband (thin-client PR 9): attach protocol v2 gains two negotiated capabilities. `surfaces`: the host sends `Surfaces` frames (type `0x8f`) with the Kitty-graphics/Sixel placements a pane's program drew and the visible `:browser`/`:video` canvases, as RGBA keyed by placement id, sent once per change (moves resend no pixels), at most 16 per frame, 1 MiB each (media downscaled to fit), 2 MiB per frame, 8 MiB/s per client, media at most every 100 ms, and none while an overlay is open. `bilterm --thin` with `BILTERM_BROWSER_GFX=kitty|auto` paints them with the Kitty graphics protocol over the half-block cells (which every client still gets) and deletes them on exit; malformed frames are ignored. `image_upload`: on `Ctrl+V` with an image on the client's desktop clipboard the thin client reads it locally and uploads it in 32 KiB `ImageChunk`s (type `0x0d`); the host checks the declared size against `[clipboard.images]` (10 MiB default) before buffering, reserves it from a 32 MiB upload budget, rate-limits to 4 MiB/s, drops out-of-order/oversize/stale uploads, then stores it privately (`0600`, LRU 256 MiB, no persistence) and pastes the path into the focused window like `:paste image`. OSC 52 writes keep reaching the client's terminal; reads stay refused. `bilterm attach` (v1) is unchanged. Tests: wire round trips and caps, per-client diff and budgets, upload assembly, plane routing, and real-binary e2e (kitty sample painted only when opted in, Ctrl+V upload with a fake `xclip`, oversize refusal, OSC 52).
- Host lifecycle (thin-client PR 6): a supervised session host now logs to `<runtime>/logs/host-<name>.log` (0600, rotated at 4 MiB x 3, `RUST_LOG` honored, supervisor start/exit lines included) instead of `/dev/null`; read it with `bilterm daemon logs [NAME] [-n N] [-f]` (default `main`). `bilterm --thin` shows a version-skew notice (host older/newer/different build, with `daemon restart --live` / `daemon stop main` options, nothing is done automatically) and a bell after the host restarted from a crash. New hosts from `--thin` get a soft 8 GiB memory limit (`MemoryHigh` under systemd, else a log warning; never kills; `BILTERM_HOST_MEMORY_SOFT=<size>|off`). `bilterm ctl`/`agent`/`pane`/... with no target prefer a running `main` host. `ensure_host` lock timeout names its recovery, and a launch that races `daemon stop main` starts a fresh host instead of failing. Tests: lock mutual exclusion, 6-way concurrent launch, stop/end, skew matrix, log tests.
- Journal-backed host crash recovery (thin-client PR 8): the supervised session host flushes a bounded journal (`<runtime>/journals/host-<name>.journal.toml`, `0600`, atomic durable write with `.bak`, 4 MiB cap, at most 256 windows / 200 tail lines / 100 history entries per window) every 3 s when the workspace changed. After a crash (`kill -9`, OOM) the supervisor restarts the host and it rebuilds layout, cwd, titles and the last screen of each window from the journal with FRESH shells (the old processes are gone); a truncated or corrupt journal falls back to the `.bak`, an unusable one starts fresh with a notice, and a journal that crashed the host mid-restore is never retried. The thin client shows `host restarted - shells are fresh, scrollback restored` after reconnecting to a new host process, and says `the host crashed repeatedly and was NOT restarted` when the crash-loop breaker (5 crashes in 120 s) tripped. `:quit --end`, SIGTERM and live hand-offs delete the journal, so a clean end never restores. User guide: "Host crash recovery".
- Thin TUI client (thin-client PR 5, opt-in): `bilterm --thin` (or `ui_mode = "thin"` in `config.toml`; `--in-process` forces the default in-process UI) finds or starts the per-user supervised, `setsid`-detached host `main` (concurrent launches serialize on a lock and share one host), attaches over protocol v2 to `@screen` (rw), sends `ClientInfo` (KeyEnv, cell px, colour depth) and the allowlisted environment, paints the composed frames, and forwards key/mouse/paste (chunked)/resize events. It owns no terminals: `kill -9` of the client, a closed terminal or a crash change nothing, and relaunching shows the same screen with the same child PIDs. `:quit`/Ctrl-Q detach only (nothing is signalled); `:quit --end` ends the host. The client reconnects with jittered backoff when the host restarts, applies title/bell/OSC 52 clipboard on the real terminal, and raises its own `oom_score_adj` on Linux so the kernel kills the UI before the host. An old-protocol host or one running without attach gives a clear error and a non-zero exit, never a competing in-process UI. Host side: the supervisor and `ensure_started` can pass `--attach`, session hosts start in their own session, the compose request queue holds 2048 events (a burst of keys inside one host tick is no longer dropped), `Bye{client_quit}` (new `ByeReason`) detaches one client, and bell and OSC 52 writes are forwarded to `@screen` clients. Unix only. In-process UI unchanged and still the default.
- Remote tmux manager (`docs/plans/remote-tmux-manager.md`, user guide chapter 17): several `:ssh-tmux` links run at once (one per `dest/session`, each with its own reconnect state, queue and panes; the old "one link at a time" refusal now only applies to the same `dest/session`). New `:tmux` command family creates windows, splits and sessions on a linked remote (they appear as panes) and lists / attaches / detaches / kills / renames sessions and windows. Surfaces, all lowering to `Action::RemoteTmux`: `:tmux ...`, `Ctrl+Alt+Q` (manager window) and `Ctrl+Alt+C` (new window), Tmux menu entries, `bilterm tmux ...`, RPC `tmux.list` / `tmux.op`, MCP tool `bilterm_tmux` (MCP lists 35 tools), and a "Remote tmux manager" window (remotes > sessions > windows, mouse and keys, terminal UI and `--gui`). Names are validated before reaching a tmux command line.
- Host input routing (thin-client PR 3): the production session host (`--headless --host-ptys --attach`) now advertises `compose`. A v2 client attached to `@screen` receives the host compositor's frame (published when any cell, size or title changes; hardware cursor hidden) and its `Event`s run through the real `handle_wm_key_event` / mouse / paste paths of the host workspace (all via `Action`/`apply`), with the `KeyEnv` the client reported in `ClientInfo`. Chunked pastes are reassembled and delivered as one paste (over-limit pastes are dropped whole). `ro` clients cannot send events or `Env`. Only the size owner's `Resize` event resizes the host (another `rw` client's size is recorded and applies when it starts typing). Allowlisted `Env` vars reach only panes spawned by that client's own input. In-process UI is untouched and remains the default; Parity tests drive one event stream in-process and over a loopback connection and assert identical frames and Actions.
- Thin-client PR 4 (host feature parity, `docs/plans/thin-client-host-parity.md`): a PTY-owning session host now loads the user's config at start, runs a real quake terminal, a real memory probe, cursor blink, live SSH-profile panes, the real tmux `-CC` link, and the per-tick UI housekeeping (STT events, find flash, pane mail, attention, origin badges); `:daemon`/`:dos` long jobs no longer block the host. Host-only; in-process UI and model-only daemons are unchanged. Gaps tracked as #222-#227.
- Attach protocol v2 core (thin-client PR 2, wire layer only; no behaviour change for existing `bilterm attach` users or hosts): `ATTACH_PROTO_VERSION` is 2, the host negotiates `min(client_max, host_max)` and a v1 client or host keeps working unchanged (every v1 message type is still stamped with header version 1). New capability `compose` (negotiated in `Hello.caps`/`HelloOk.caps`, off until the host compositor is wired): `Attach{session:"@screen"}` streams one virtual pane (id 0) on the existing `WireGrid`/row-hash diff/`seq`/`Ack`/lag-resync/`OutQueue` machinery with the window title in the grid body, plus v2-only client messages `Event` (key, mouse, paste with chunking, focus, resize), `ClientInfo` (KeyEnv facts, cell px, color depth, graphics) and `Env` (allowlisted `DISPLAY`/`WAYLAND_DISPLAY`/`SSH_AUTH_SOCK`/`TERM_PROGRAM`/`COLORTERM`/`XDG_*`). Every length/count is capped (`src/attach/limits.rs`), `Event`/`Env`/`ClientInfo` need a negotiated `compose`, `Event` needs an `rw` attach, and events, paste bytes and control messages are rate limited. Wire details: `docs/plans/thin-client-ui.md` section 2.3.1.
- Thin-client PR 1 (host compositor): `HostView::compose(cols, rows) -> ComposedFrame` and `WindowManager::compose_frame` render the whole workspace to cells with the existing `ui::renderer` on a headless host (cell-for-cell identical to the in-process TUI; tiled, floating, modal, drawer, HUD, zoom snapshot-pinned). Session hosts now pin cell-grid geometry. About 0.3 ms per 200x60, 8-pane frame (release). Additive: no behaviour change to the in-process UI.
- Auto-reattach: starting `bilterm` (terminal UI and native GUI) now pulls the live terminals of a background `kept-<pid>` host (left by quitting) back into the new UI instead of opening a fresh workspace. Same sessions, window ids, shells and PIDs; nothing is signalled and no byte is lost (PTY master fds move over `SCM_RIGHTS`, as for `daemon transfer`). The newest keeper is adopted and retires, so at most one keeper exists after any quit/start cycle; any other live keepers are named in the status line (`bilterm attach <name>`). Registry entries of dead hosts are ignored and pruned, and a control socket that is not a private same-uid socket is never trusted. Unix only (issue #211).
- Auto-reattach now adopts EVERY live `kept-*` host, newest first (the newest keeper's active session stays active). Each keeper names its session `default`, so a colliding session gets the first free `-2`, `-3`, ... suffix (window ids are per session and cannot collide); the status line lists the renames. PIDs are unchanged, nothing is signalled, and every consumed keeper retires. A keeper whose pull fails is left exactly as it was and reported in the status line while the others are still adopted (issue #211).
- Stable `BILTERM_SOCKET`: new shells receive `<runtime>/stable/<id>.sock`, a symlink the UI points at its live `instances/<pid>.sock` and removes on exit, instead of the per-process path. Quit records the lineage (`stable/<keeper>.aliases`, 0600) before handing terminals to the keeper; the next UI re-points the same path, and the previous UI's `instances/<pid>.sock` (also for pre-upgrade UIs), at itself, so `bilterm ctl` inside a surviving shell keeps reaching the live UI. No shell is signalled and no environment is rewritten. `BILTERM_INSTANCE_PID` is informational and is not refreshed.
- Opt-outs: `bilterm --fresh` (once) and `auto_reattach = false` (config). `-n`/`-B`/`-a` starts never reattach.
- `:quit --end` (`Action::QuitEnd`, also through RPC `wm.command` and MCP): quit the UI AND end every terminal. Plain quit still keeps everything running.

## [3.5.2] - 2026-11-29

### Added
- `--minimal` CLI UI mode configured with Obsidian + Focus + faint hairline borders + rounded outlines + no titlebars, menubar, F-key bar, shadows, or CRT scanlines; widened `Ctrl+X` (`which_key`) panel; added `Rename Session...` and `Rename Window...` menu items (#213).
- Slide-out drawer session coloring (`DrawerConfig::color_by_session`, `session_colors` overrides) with left-rail accent and colorblind-friendly active session/window highlights (`hg.current` glyph, `BOLD`, luminance lift) (#214).

### Fixed
- `quit` now stops only the UI while handing terminals to the background host, and restore no longer replays captured argv (#210).
- Route `Event::Paste` (and `Ctrl+V` in `rename_dialog`) into open WM modals (`rename_dialog`, `Palette`, `Find`, prompt `fuzzy_search`) before falling through to the active pane (#212).
- Keep `src/pane/mod.rs` under the 1200-line ceiling, guard `ingest_pty_events` title lock, and update Windows/drawer test portability (#206, #209).

## [3.5.1] - 2026-11-28

### Added
- Loopback Artifact Studio preview server (`:board [name]`, `:editor preview`) with 256-bit OS CSPRNG path token, strict network-blocking CSP, redacted URLs in replies, and atomic `ContextBus::set_if_revision` persistence (#180).
- Left-side pulsing attention indicator (drawer rows/left rail + left-edge beacon when closed) and synthesized 1970s TRON 3-note arpeggio chime on rising-edge attention events (#196).
- `:pane list` / `:window list` (`ls` aliases) across colon commands, Palette, Help, JSON-RPC (`window.list`), MCP (`bilterm_window_manage(list)`, `bilterm_agent_control(window_list)`), and CLI (`bilterm window list`) (#197).
- Image paste (path delivery): with an image on the host clipboard, smart `Ctrl+V` now saves it to a private file (`0600`, in `<runtime dir>/clipboard-images/`, content-hash name, deduped) and bracket-pastes its path, so Claude Code, herdr/nested multiplexers and other TUIs can attach it. Also `:paste image` (`:clipboard paste-image`), leader `Ctrl+X (`, palette, View menu item, and `clipboard.paste {"image": true}` / MCP `bilterm_clipboard` (`action=paste`, `image=true`). The clipboard is read by shelling out (`wl-paste`, `xclip`, `pngpaste` then `osascript`, PowerShell) under a timeout, never buffering more than the cap; PNG/JPEG/GIF/WebP/BMP are accepted by magic bytes with header dimension caps. Budgets (`[clipboard.images]`): 10 MiB per image, 32 MiB read-buffer memory, 256 MiB on disk (LRU), nothing persisted across runs (orphans are swept at start). `delivery = "passthrough"` restores the previous raw `Ctrl+V` forwarding; `enabled = false` turns the feature off. If no image or tool is available, `Ctrl+V` falls back to raw forwarding as before.
- `[api] allow_clipboard_image` (default off, never settable over the API): required for image paste over RPC, MCP and `wm.command`; local surfaces are never gated.
- Retro text-to-speech: `:say <text>` (aliases `:speak`, `:tts`; `stop`, `status`, `voices`; `--voice robot|tron|votrax|sam|dectalk`, `--speed`, `--pitch`, `--wav`), `speech.say|stop|status|voices` RPC, `bilterm_speech` MCP tool and `bilterm say [--wav FILE] TEXT` CLI. A pure-Rust 1980s-style formant synthesizer (letter-to-sound rules, Klatt-style source-filter synthesis, deterministic 16 kHz PCM): no models, no network, no new dependencies. Playback shells out to the platform player on a background worker; input is bounded (2000 characters, 30 s of audio, 4 queued utterances). See `docs/user-guide/16-retro-speech.md`.
- `[api] allow_artifact_write` (default off, never settable over the API): lets API callers use only `editor.artifact` and `editor.broadcast` without the broad `allow_config_write` (which still allows them).
- Release scripts (`build-release-assets.sh`, `build-release-mac-win.sh`, `build-windows-vm.sh`) gain `--dos` (or `BILTERM_FEATURES=dos`) to build the DOS-mode variant: `dos` cargo feature, `bilterm-<tag>-dos-<triple>` archives, and no unversioned `latest` aliases. Also `--dry-run` and `scripts/tests/release_dos_names_test.sh`.
- DOS D5/D6 (Windows `FSCTL_SET_SPARSE`, `bilterm dos --help`), P4 C4 Windows Job Object memory limits & RSS sampler, and P2 T-A8 macOS `attach_smoke.py` PTY drain (#184, #185, #186).

### Fixed
- Custom pane/window titles (`:pane rename`, `:pane renname`, `:window rename`) now lock against shell OSC 0/2 overwrites and target the active pane unless the drawer holds focus; Classic side-drawer right-click now selects the clicked row and keeps the rename dialog open (#197).
- DOS panes keep a uniform canvas background across `dir` / `curses` cells (`Default`, `Indexed(0)`, `Rgb(0,0,0)`) without triggering the highlight tint, while preserving intentional non-black CGA colors; added VGA/AdLib/SB16/DOOM launch guide in `docs/plans/dos-mode.md` (#203).

### Security
- Editor file verbs over the API (`editor.open` with a path, `save`, `save_as`) are now confined to the editor window's working directory: `..`, absolute paths outside it, symlink escapes, dangling symlinks, and Windows device/UNC names are refused. Local callers are unchanged.

## [3.5.0] - 2026-11-25

### Added
- MCP resources: shared `artifact:*` `ContextBus` entries are listed and readable as `bilterm://context/artifact:<name>` (`text/markdown`, read-only, scoped to the `artifact:` prefix, capped at the 64 KiB bus value limit). `resources/list` uses a metadata-only bus listing (no value clones) with `cursor`/`nextCursor` pagination (100 entries per page), keys are percent-encoded in URIs, artifact content is labelled untrusted data, and unknown resources return `-32002`. See `docs/API.md` section 5.
- Opt-in TUI pixel rendering (images/media in the terminal UI) with theme mapping; placements are bounded, throttled and cleared safely.
- Shared ContextBus artifacts in the built-in editor, with live checklists, compare-and-set sync, and gated, restricted broadcast. Editor artifact and broadcast operations over the API are gated by `allow_config_write`.
- Security gate: `scripts/verify.sh --tier security` adds semgrep rules, `cargo audit` and `cargo deny` stages (each skips gracefully when the tool is missing), with a baseline count gate.

### Fixed
- Bare `ESC[s` / `ESC[u` (SCOSC/SCORC) are now mapped to save/restore cursor; the VT engine ignored them, which made spinner redraws scroll the screen (seen with agy).
- GUI: redundant per-frame resizes are guarded (also keyed on layout), and framed multi-pane browser textures align to the inner canvas.
- Command palette ranks command-name matches above fuzzy hits in longer commands.
- `validate_safe_name` rejects Windows reserved device names.
- MCP: the `bilterm_editor` error lists the artifact, render, check and broadcast actions.

## [3.4.4] - 2026-11-22

### Fixed
- Linux GUI (`--gui`, X11): un-maximizing the window (double-clicking the title bar) could shrink it to an unseeable size. The window never published `WM_NORMAL_HINTS`, so the window manager had no minimum, and the resize handler only floored at 64 px. It now sets a minimum size (at least 20x6 cells, 320x200 px), and a `ConfigureNotify` below that minimum forces the window back to the last sane size. The limits are pure functions with unit tests.
- Daemon/terminal spawns no longer fail with "No such file or process" after the installed binary is replaced while running: `running_exe()` strips Linux's ` (deleted)` suffix from `current_exe()` when the reinstalled binary exists.

## [3.4.3] - 2026-11-22

### Added
- **Force repaint (`:repaint` / `:redraw`, `Ctrl+X )`).** Invalidates the host-terminal diff so the next frame rewrites every cell, the same fix a window resize gives for stale or garbled cells (wide characters and emoji whose width the host terminal disagrees on). One `Action::Repaint` on every surface: colon command, leader key (bare `Ctrl+L` stays with the focused program), command palette, `ui.repaint` RPC, `bilterm repaint` CLI and the `bilterm_repaint` MCP tool.

### Fixed
- Render regression tests for wide/CJK output: VT chunking invariance and incremental-vs-full repaint equivalence, guarding against stale or garbled cells.
- DOS mode tests and docs are now portable to macOS (arm64 and Intel under Rosetta verified, #166).

## [3.4.2] - 2026-11-21

### Fixed
- Windows build (x64 and ARM64): the attach host imported the Unix-only `bind_attach_socket` and `PtySession::drop` touched the Unix-only `watch` field (E0432, E0609). Both are now cfg-gated; `--attach` reports a clear Unix-only error on Windows. Verified with `cargo check --all-targets` for `x86_64-pc-windows-msvc` and `aarch64-pc-windows-msvc`. v3.4.1 Windows binaries were never built because of this.

## [3.4.1] - 2026-11-21

### Fixed
- macOS build: `peer_uid()` in the session-transfer code used Linux-only `libc::ucred` outside its cfg block (E0422). macOS and BSD now use `getpeereid`; other targets refuse safely. v3.4.0 was tagged but never published because of this.

## [3.4.0] - 2026-11-21

Rolls up everything since 3.3.0 (the `v3.3.1-rc1` to `rc10` pre-releases and PRs #130 to #162). Highlights: drawer reorder and drag and drop, a window drag handle with drop zones, session find, a built-in editor and scratchpad, the pane-mail envelope and `[R:host]` badge, live session transfer, and the opt-in DOS mode. Known gaps are listed under each entry.

### Added
- **Drawer reorder and drag and drop (M1 to M4).** Session order and per-session window order are now authoritative, saved with the layout and stable across selection and switching. `:window reorder` / `window.reorder` (RPC, MCP `reorder`) and `:session reorder` / `session.reorder` (also `session.move`) are the same action the drawer keys use (`Alt+Up`/`Alt+Down`, `J`/`K`). Dragging a drawer row (TUI and GUI) shows a drop indicator and applies on release as a reorder or a move to another session; `Esc` (`:drawer drag-cancel`) or a release outside cancels and nothing rearranges while dragging.
- **Window drag handle and drop zones.** Every window title bar has a grip (`⠿` Unicode, `≡` CP437, `=` ASCII). Dragging a tiled window by it outlines every drop zone (swap onto a window, split edge left/right/top/bottom, drawer session row, float) with line weight, arrows and labels rather than colour alone, shows a `NO DROP HERE` state, and applies on release through `:window place` (RPC `window.place`, MCP `place`). `Esc` cancels. `:drag zones on|off` / `[appearance] drag_zones`.
- **Session find.** `:find --pid/--pgid/--sid/--pty/--cwd/--cmd/--name/--user/--env/--title/--text` locates panes by OS attributes (filters AND together; screen text is searched but never returned), and `:find-focus|send|beep|flash|select` act on the matches. Also `bilterm find`, RPC `find.locate|focus|send|beep|flash|select`, MCP `bilterm_session_find`, palette and help entries. `Ctrl+X &` prefills the prompt (`Ctrl+Alt+D` remains an alias; GNOME/KDE swallow it as "show desktop"). `send` reuses the `pane.send` gates (`PROT`, `!ECHO`) and is capped. Linux (`/proc`) is first class; macOS uses `ps`/`lsof` and is unverified on a real Mac; Windows and other platforms degrade to the attributes bilterm already holds.
- **Built-in editor and scratchpad.** `:edit <file>`, `:scratch [name]` and `:editor ...` open plain UTF-8 text and markdown in an ordinary window (tile, float, close, session membership, persisted in saved sessions): open, save, save-as with safe file IO (regular files only, no clobber without confirmation, atomic replace keeping the mode, 4 MiB cap), selection, copy/paste, undo/redo, search, goto, soft wrap, markdown highlighting, dirty indicator and a close guard. The scratchpad autosaves privately (`0700`/`0600`) and survives a restart. RPC `editor.*`, MCP `bilterm_editor`, `bilterm editor`. `Ctrl+X _` opens the scratchpad (`Ctrl+Alt+E` remains an alias).
  - **DOS EDIT style menu bar** (File, Edit, Search, View, Help): always visible; `F10` opens the first menu, `Alt+F/E/S/V/H` a given one, arrows navigate, `Esc` closes. `Help > Keys` lists the editor keys. `:editor menu` is the colon twin.
- **Pane-mail envelope.** A closed envelope (blinking while unread, `[ui] pane_mail_flash`) on a pane title means another session, an RPC/MCP/CLI caller, attach input or agent mail wrote to it; an open envelope means read. Your own typing never marks. Cleared by focus dwell, a local key, `:mail ack [pane|all]`, RPC `pane.mail_ack` (state: `pane.mail_state`), MCP `bilterm_agent_control`, `bilterm pane mail|mail-ack`. `[ui] pane_mail_indicator` turns it off.
- **Remote `[R:host]` badge.** Windows that live on another machine (`:ssh`, `:ssh-tmux`, attach client, remote daemon) carry `[R:host]` on the title, in the drawer and on the status line. `:remote status [pane]`, RPC `remote.status` (also on every `pane.list` / `workspace.status` row), `bilterm pane remote`, MCP `remote_status`.
- **Live session transfer and `daemon restart --live`.** Sessions move between session hosts over a `0600` unix socket: PTY master fds travel by `SCM_RIGHTS`, VT history and screen are replayed, a commit/ack protocol rolls back fully on failure, and the shells keep their PIDs. `bilterm daemon transfer [SESSION...|--all] --to DEST`, `:daemon transfer` / `:session transfer`, RPC `session.transfer`, MCP `bilterm_daemon`. `bilterm daemon restart --live` (RPC `daemon.restart {live:true}`) starts a `--takeover` host, transfers every session and retires the old process without killing a terminal. **Linux only** for now; both hosts must run with PTYs (`--host-ptys`). Prerequisites: pollable PTY reader, `ReleasedPty::reclaim` rollback, ordered requeue, child exit status and zombie handling.
- **DOS mode (opt-in, feature `dos`, never bundled).** `:dos setup|run|status|doctor|snapshot|restore|reset|remove` (also `bilterm dos ...`, RPC `dos.*`, MCP `bilterm_dos`) runs FreeDOS in a pane: pinned, SHA256-verified downloads, a persistent C: image (128 MiB default) with snapshots, a QEMU backend (pure argv, QMP) and a text-buffer bridge that draws the guest's CP437/CGA text screen into the pane, with host key mapping and graceful guest stop. Text mode only; graphics-mode programs show a notice. Setup downloads happen only on request. Not part of the release binaries: build with `--features dos`.
- **`:daemon new` and `bilterm daemon new`** create a new named daemon from every surface (menu `New Daemon`, RPC `daemon.new`, MCP `new`); `--host-ptys` gives it PTYs. A daemon without PTYs now says so instead of silently succeeding.
- **`attach.kick`** (colon, RPC, MCP) removes an attached client (`Bye{kicked}`); the attach client UI (`bilterm attach`) with rate limits and read-only enforcement is documented in user guide chapter 15.
- **External browser.** `Ctrl+Alt+U` / `:web external [url]` / RPC `web.open_external` offer to open the browser pane's URL in the system browser (`[browser] offer_external`).
- **Keys.** `Ctrl+X &` (session find) and `Ctrl+X _` (scratchpad) are leader chords that work where `Ctrl+Alt+D` / `Ctrl+Alt+E` are swallowed or not delivered; the `Ctrl+Alt` forms stay as aliases.

### Changed
- **Browser pane follows the active theme** (no glaring white page; Chrome gets a dark colour scheme). The nav bar works with the prompt hidden, page frames are area-averaged, and closing a browser pane no longer affects other panes. The browser remains a headless Chrome screencast, not a full browser.
- **`session_on_empty = keep-last` is the default** (see below): the last window exiting no longer quits bilterm.
- Drawer rows highlight hovered and selected rows from palette roles; `:drawer hover` is the colon twin.

### Fixed
- A saved-only session is hydrated before a window is moved into it; session order follows tree creation order for first placement.
- Native GUI windows bind and serve `instances/<pid>.sock`.
- The classic F1 help title puts the version last so long describe strings cannot truncate it.
- On macOS the memory-limit watchdog's `proc_pid_rusage` buffer argument is corrected.


### Fixed
- **Exiting the last shell no longer quits bilterm.** `session_on_empty` gains `keep-last`, the new default for the TUI and GUI: it ends a session and moves on while others exist, but the only session is kept open and empty instead of quitting (`:new` / `:split` refill it; `:quit` and `:session kill` on it still leave). `end` and `keep` behave as before, headless daemons stay on `end`, and `:session on-empty [end|keep-last|keep]` / `:set session_on_empty` accept it. The four duplicated quit checks (TUI, X11, Windows, macOS loops) are now one `WindowManager::should_quit()`.
- **Memory growth from unbounded queues and histories.** The VT worker command queue is capped at 8 MiB of `WritePty`/`FeedOutput` payload (excess is dropped with a warning, the sender never blocks) and its droppable event queue at 1024; tmux control lines now back-pressure the `tmux -CC` / ssh pipe at a 16 MiB backlog instead of queueing without limit. The clipboard registry has a 16 MiB total-byte cap (oldest unpinned entries evicted first, in addition to the 200-entry cap), the prompt yank history a 4 MiB cap, each pane's pending clipboard and media records a 256-entry cap, each terminal's image placements a 16 MiB decoded-byte cap, and PTY input now has a 32 MiB process-wide budget on top of the 4 MiB per-pane limit (an over-budget write is refused whole, as before). See `docs/DEVELOPER_AND_AGENT_GUIDE.md` section 3.3b.

### Added
- **Keep a session open when its last window goes.** New setting `session_on_empty` (`end` or `keep`, default `end`, so nothing changes unless you opt in) and command `:session on-empty [end|keep]` (no argument shows the current value; `:set session_on_empty keep` and `:config save` work too). With `keep`, the last window exiting or being closed (`:close`) leaves the session open with zero windows instead of ending it: an empty canvas says `Session empty - :new / :split to open a window`, bilterm does not quit, and the session stays in the drawer and can be switched to, saved and restored. `:new` (new alias for `:split`), `:split`, `:vsplit` and the launch paths put a window back; `:session kill|end|close [name]` still ends it explicitly. The empty session is not counted as a window in `pane_count`, `workspace.status` (which also reports `session_empty` and `session_on_empty`), `pane.list`, MCP pane resources or the drawer. Stacked on the session-end change above.
- **`Ctrl+Alt+X` / `Ctrl+Alt+Z` walk everything open; `Ctrl+Tab` / `Ctrl+Shift+Tab` move between windows.** `Ctrl+Tab` is `:deck next` / `:deck prev` (pane deck order, tiled and floating, wraps); `Ctrl+Alt+X` (next) / `Ctrl+Alt+Z` (previous) is the new `:focus all [prev]` in every terminal, with `Ctrl+Alt+Tab` / `Ctrl+Alt+Shift+Tab` as kitty-protocol and GUI aliases: each pane by number, then each open side window (drawer, MCP console, traffic, docked panels; closed ones skipped), then the first pane, with the `KBD:<WINDOW>` badge showing the owner. Terminals without the kitty keyboard protocol send a bare `Tab` for `Ctrl+Tab`; `Ctrl+X Tab` / `Ctrl+X BackTab` (windows) and `Ctrl+Alt+X` / `Ctrl+Alt+Z` (everything, panes included) work in every terminal. `Ctrl+Alt+X/Z` were chosen after an audit: no other binding in any profile, no control-byte alias (unlike `Ctrl+Alt+I/J/M/H`), no readline, zsh, tmux or emacs default, and they reach the pane owner even during raw passthrough. Bare `Tab` still reaches the shell. Rebind through `[keys]`.
- **TRON light cycles.** In the TRON look the active window's border now has a bright cyan head with a fading trail racing clockwise around it, through all four corners, and (in windows with 20 or more border cells) an orange one running the other way; inactive windows keep their static border. Before this the "light-cycle borders" were only a colour scheme. `:cycles [on|off|1..60]` sets the speed in cells per second (default 12, `off` or `0` keeps the border static) and `[appearance] lightcycle_speed` saves it (`:config save`, `:set appearance.lightcycle_speed 20`). It uses the existing 16 ms loop tick, asks for a redraw only when a cell is crossed (at most 12 per second at the default speed, never faster than about 30 per second), and does nothing when TRON or the animation is off. Works in the terminal and in `--gui`.
- **Starting from the desktop opens the GUI, with a terminal fallback.** A bare `bilterm` launched from an app launcher (Linux: no TTY and `DISPLAY` set), Win+R / Explorer (Windows: sole owner of its console) or `Bilterm.app` opens the native GUI window; from a shell it stays the TUI. `--tui` or `BILTERM_GUI=0` opts out. The `.desktop` entry runs `--gui` (`Terminal=false`) and gains an "Open in a Terminal (TUI)" action.
  - If the GUI cannot start (no libX11, unreachable display, window creation fails) bilterm no longer exits silently: it runs `bilterm --tui` in the same terminal, or opens a native one. Windows: Windows Terminal, `pwsh`, `powershell`, `cmd`. macOS: iTerm2 if installed, else Terminal.app. Linux: `$BILTERM_TERMINAL`, `$TERMINAL`, `xdg-terminal-exec`, `x-terminal-emulator`, then gnome-terminal, kgx, ptyxis, konsole, xfce4-terminal, alacritty, kitty, foot, wezterm and others. A Wayland-only session (no `DISPLAY`) has no native GUI and uses a terminal. The choice is the pure, unit-tested `launcher_terminal::terminal_candidates`. See `docs/running.md`.
- **Bilterm hands agents its own instructions.** The guide for AI coding agents (inspect before acting, run and wait without sleeps, named-daemon targeting, prompting and messaging other agents, refused writes) is now one file, `docs/agent-guide.md`, built into the binary and refreshed for the multi-daemon commands.
  - `bilterm agents-md` prints it (no daemon needed). `bilterm agents-md --install [PATH]` adds it to `./AGENTS.md` (or `PATH`) between marker comments; rerunning refreshes only that block and never changes text outside it.
  - MCP: `initialize` now returns `instructions`, and the resource `bilterm://agents-md` returns the full guide. RPC: `agent.guide` (`op` `get|inject|print`); MCP tool `bilterm_agent_control` `action: "guide"`; CLI `bilterm agent guide [SELECTOR|all] [--print]`.
  - `:agent guide [<pane-id>|all|--print]` hands the guide to an agent pane: the guide is written `0600` to the private runtime directory and one line pointing at it is sent as a prompt (a shell pane gets a `#` comment instead). Keys `Ctrl+Alt+G` (works while an agent owns the pane) and `Ctrl+X ^`; menu Help > Inject Agent Guide. Read-only panes and password prompts are refused.
  - `docs/mcp-usecases/AGENTS_MD_SNIPPET.md` now points at the generated guide instead of carrying its own copy.
- **Several daemons at once.** `bilterm --headless --name alpha` and `--name beta` now run side by side: a named daemon listens on its own `daemons/daemon-<name>.sock` when no `-l` is given (before, both tried the default socket and the second one failed). The unnamed `default` daemon keeps `bilterm.sock`, and `-l` still wins. New `bilterm daemon list|start [NAME]|stop [NAME] [--force]|status [NAME]` manages them from the shell, and `--daemon-name NAME` / `BILTERM_DAEMON` points `bilterm ctl`, `agent`, `pane`, `workspace` and `coords` at one of them. `daemon.status` without `name` now reports the daemon that answers.
- **TRON look.** Black canvas, neon cyan light-cycle borders (rounded, single line), orange accent, pale cyan text, dim teal inactive borders. Reach it with `--tron`, `:tron [on|off|toggle]`, `:style tron`, `:appearance tron`, `[appearance] profile = "tron"`, or `F11`, whose cycle is now `Classic -> Snazzy -> Glass -> Snazzy+Glass -> Modern -> Liquid Glass -> TRON -> Classic`. `:tron off` restores the look that was active when TRON was switched on (Classic when TRON came from `--tron`, the config file or `:appearance tron`).

### Fixed
- **Bounded memory for scrollback, recordings and OSC 52.** `[scrollback] max_lines = "auto"` now means a hard default of 100000 lines per pane (still bounded by `memory_budget`; set a number to change it). `min_lines` yields to the memory budget when many panes are open: each pane keeps at least 200 rows instead of `min_lines` each. Recordings (`:record`, workspace and pane) are capped at `[recording] max_bytes` (default `64MiB`; integer bytes or `"128M"`); on reaching it the recording is stopped and saved and a status notice says so, and the `.cast` format is unchanged. Pending OSC 52 clipboard sequences are capped at 64 entries / 4 MiB per queue, dropping the oldest. All config keys remain backward compatible.
- **Killing a session no longer quits bilterm.** The Exit Guard's `(K)ill session` button quit the whole app, taking every session running in the background with it. Now it ends only the active session and moves to another one: the most recently left session still running in the background, otherwise a saved one. bilterm quits only when no other session exists. New `:session kill [name]` (aliases `end`, `close`) ends the active or a named session and keeps its saved layout. `:session delete <name>` also deletes the saved layout and now works on the active session too. Ending a background session stops only its programs. When the last window of the active session exits or is closed (`:close`), the session ends and bilterm moves on in the same way; before, it moved only to a live background session, and `:close` on the last window did nothing. To keep a session open with no windows instead, see `:session on-empty keep` under Added. See [user guide chapter 3](docs/user-guide/03-window-manager-and-z-stack.md).

### Internal
- One "modern look" predicate (`ThemePalette::is_modern_look`) replaces six palette-name matches in the status bar, mouse strip, exit guard, pane chrome and OIA. No visual change.

### Fixed
- **`Enter` on a session row unfolds it; double-tap switches.** In the navigator drawer `Enter` (`:drawer enter`) on a session row now folds/unfolds it instead of switching; a second `Enter` on the same row within 400 ms switches to the session. `Enter` on a window row is unchanged. A click or double-click on a row still switches at once (`:drawer activate`, new).
- **Drawer arrows now reach the windows of a session.** A folded session lists no window rows, and nothing but `e` opened it: `Right` handed the keyboard back to the pane and `Enter` switched session and left the drawer, so the arrows could only step between session rows. In the navigator drawer `Right` on a session row now unfolds it (on an open one it steps onto its first window) and `Left` folds it or climbs from a window to its session; `:drawer unfold` and `:drawer fold-up` are the colon twins. `Enter` on a window of a background session switches to it without ending any program.

### Changed
- **Keyboard focus of the side windows (`FOCUS-01`).** Exactly one thing has the keyboard: the active pane or one side window (AGENTS list, Agent Traffic, session map, clipboard, traffic monitor, command window, script studio, drawer, pinned MCP console). Focusing one blurs the others; nothing is closed.
  - **One click jumps.** A click on an AGENTS-list row (or `Enter` on it) raises that pane and gives it the keyboard at once; the list stays open. Before, the list needed a second click and closed itself. `Ctrl` + click selects without jumping. The drawer works the same way: one click on a pane, window or session row (or `Enter` on the selected row, `:drawer enter`) switches to it and gives that pane the keyboard, and the drawer stays open (fixed, pinned or opened on demand). Arrow keys still browse without jumping; `Space` (`:drawer raise`, new) raises the selected pane and keeps the keyboard in the drawer. Rows that are not a jump target (the classic layout-group header, fold markers, `Ctrl` + click) leave the keyboard in the drawer; rename and move still open their dialog.
  - **`Esc` releases, it does not close.** In the AGENTS list, Agent Traffic, session map, clipboard, traffic monitor, script studio and the command window (with no query typed) `Esc` hands the keyboard back to the pane and leaves the window open. Close with `q` (new in the AGENTS list), the close badge or `:<window> close`. The fonts picker and the HUD still close on `Esc`.
  - **`Ctrl+Alt+O` / `:focus cycle`** walks the keyboard pane -> each open side window from left to right -> pane; `:focus cycle prev`, `:focus pane` and `:focus <window>` are the direct forms. The chord works while a full-screen program owns the pane.
  - **Drawer: press to take, `Esc` or a pane click to release.** A click on the drawer's title or an empty part of it (in the Classic style also its header chips and footer) gives the drawer the keyboard; the Navigator footer buttons act without moving the keyboard; a click on a pane, `Esc`, `Tab` or `Ctrl+Alt+O` gives it back. `Esc` leaves the drawer on screen in every visibility mode (`q` / `F7` hide it).
  - **Visible owner.** While a side window has the keyboard the pane is drawn with an inactive frame and cursor and its status row shows `KBD:<WINDOW>` (`KBD:DRAWER` for the drawer). One exception: the Classic drawer style in the Legacy, `:modern` and `:liquid` looks shows its focus on its own frame only (double-line / highlighted when focused), because that rendering is pinned by goldens. The Navigator drawer style and every `[appearance]` profile look show the badge.
  - `:focus <id>`, `:focus left|right|up|down` and `:deck next|prev` now also take the keyboard from a focused drawer.
- **Browser canvas is now a real browser (`WEB-01..02`).** `:browser open <url>` drives headless Chrome over the DevTools pipe (`--remote-debugging-pipe`, no TCP debugging port) instead of painting a placeholder. Frames come from the screencast and are decoded off the UI thread; the window-manager tick redraws only when a frame or the page state changed. URL, title, loading state and back/forward follow the page, including navigations the page starts itself. See [user guide chapter 14](docs/user-guide/14-browser-canvas.md).
- **Keyboard and mouse reach the page.** With the viewport focused (click the page, `Ctrl+]`, or `:browser focus on`) keys, bracketed paste, clicks, drags and the wheel are forwarded. `Ctrl+]` always returns the keyboard to bilterm. `Ctrl+L` edits the URL only while the page has focus; it is no longer taken from the shell otherwise. Mouse positions are derived from the frame and pane size, so clicks land correctly in the terminal and in `--gui`.
- **Resize and zoom work.** The page follows the pane size, and `:browser zoom` reflows the page (25% to 500%).
- **Honest status.** The status line and `browser.state` report `cdp` only after the DevTools handshake, `cdp (starting)` before it, `cdp (crashed)` with "press r to reload" after a crash, and `synthetic (Chrome not found)` or `synthetic (launch failed: …)` when the placeholder engine is used. The lock icon is shown only for `https://`. `browser.open` returns `ok: false` with an `error` when the URL is refused.
- Nav-bar buttons are hit-tested by display column, so every click lands on the button drawn there.

### Security
- Browser URLs are validated before they reach Chrome: only `http://`, `https://` and `about:blank`; `file://` needs `BILTERM_BROWSER_ALLOW_FILE=1`; `javascript:`, `data:`, `chrome:` and anything starting with `-` are refused. The URL is never passed on Chrome's command line.
- Each browser gets its own profile directory (pid, pane and random suffix) inside the private runtime dir (`0700`); a failure to create it aborts the launch. Closing the canvas kills Chrome's whole process group and removes the profile. Downloads are denied and the sandbox stays on.

### Dependencies
- Added `serde_json` (DevTools messages) and `zune-jpeg` (screencast frame decoding, pure Rust).

### Requirements
- A Chromium-family browser on Linux or macOS for the real engine (`BILTERM_CHROME_PATH` overrides discovery). Without one the placeholder engine is used and the status line says so.

### Fixed
- **Switching sessions no longer ends the programs in the session you leave.** `:session switch <name>` (and the drawer, the find palette and `:session new` / `:session blank`) rebuilt the target over the live panes whenever the target was not already live, for example a session saved by an earlier run. That closed every pane of the outgoing session, so its shells, agents and ssh links were killed. The outgoing session is now always kept running in the background, and switching back returns the same panes.
  - Programs in background sessions keep running: their output is read every tick instead of piling up until the session is shown again.
  - Returning to a background session restores its tiled/stacked mode and per-window themes; a new pane there no longer takes the id of a live one (which closed that pane).
  - Moving a window into a session that already has a window with the same id keeps both (the moved window gets the next free id) instead of closing the one that was there.
  - When the last pane of the active session exits while other sessions are still running, bilterm switches to one of them instead of quitting.
  - `:session switch` to the session you are already in does nothing (it used to reload it from disk). A session file that cannot be read leaves you in the current session. `:session new <name>` is refused when `<name>` is running in the background; `:session delete <name>` ends a background session.
  - `bilterm workspace select <name>` (RPC `workspace.select`, MCP `workspace_select`) switches the same way: it used to restore the saved layout over the active panes, which ended their programs. A name that is neither saved nor running is an error; selecting never creates a session. `workspace.list` marks sessions running in the background as `live` and includes ones that have no saved layout yet.
  - Not changed: `:session restore <name>` still rebuilds the saved layout in place of the active panes.
- **Control sequences split across PTY reads**: the side scanner that handles what the VT engine does not (OSC 0/7/8/9/52/133/777/1337, DECSET flags, Kitty keyboard, DECRQSS/XTGETTCAP, Sixel, Kitty graphics, DEC line size, Tektronix entry) is now a stateful framer (`src/vt/framer.rs`). A sequence cut by a read boundary is handled exactly as if it arrived whole; previously only OSC 52 survived a split, and a split Sixel or Kitty image printed its payload on the grid.
- **Scanner cost**: each output byte is consumed once. A long unterminated OSC 52 fed in small reads, and many unterminated OSCs in one read, were quadratic.
- **Sequence boundaries**: a title or notification now ends at its own terminator instead of at a later `BEL`; `CSI 6n` and image placements use the cursor position at the sequence, not at the end of the read; `CSI ?38h` no longer swallows earlier sequences that shared its read.
- **Bounded carry**: an unterminated `CSI` (256 bytes), `OSC` (1 MiB + 64), `APC` (Kitty payload limit + 4 KiB) or `DCS` (4 MiB) is dropped whole at its limit and the rest is skipped without being stored.
- **Remote tmux link (`:ssh-tmux`) rendering**: the remote tmux client is now as large as the linked pane instead of the whole Bilterm window (full-screen programs and wrapped lines drew in the wrong place); a hydrate restores alternate screen, cursor position and visibility, application cursor keys and mouse modes (re-attaching while `vim` ran left the cursor in the wrong place and stale rows on the primary screen); a UTF-8 character split across two `%output` lines is no longer turned into replacement characters; `%extended-output` is understood.
- **Remote tmux link flooding**: Bilterm asks tmux for `pause-after` flow control and re-captures a paused pane, so a flooding remote pane no longer starves input (Ctrl-C typed in Bilterm now arrives).
- **Remote tmux link input**: a paste larger than 4096 bytes was silently truncated; pastes are now delivered complete and in order.
- **Remote tmux link reconnect**: a stalled connection is noticed in about 15 to 20 seconds instead of about 55 (link keepalive 5 s); backoff has jitter; the UI thread no longer sleeps while collecting the transport's exit code; a missing or too-old remote tmux is named in the failure text.
- `tmux_link_state()` / `:ssh-tmux info` no longer report `idle` while a removed link's transport is still attached.

### Added
- `:ssh-tmux -- <host> [session]` reaches hosts named `info`, `reconnect`, `disconnect` or `prefill`.
- The link sets `destroy-unattached off` on the session it attaches to, so a remote `tmux.conf` cannot make a disconnect destroy the session.
- `tests/tmux_link_transcripts.rs` (recorded control-mode transcripts through the real parser into a pane) and `tests/tmux_link_live.rs` (real tmux on a private socket, `BILTERM_TMUX_LIVE=1`).

## [3.3.0] - 2026-11-09

Milestone v3.3.0 "Beyond Herdr": always-on foreground RPC, first-class agent/pane/workspace CLI, semantic agent introspection, worktree swarm DAG runner, Mission Control HUD, and hierarchical `D:(W,S,Y,P)` coordinates (Phases 65–71, 71 phases total).

### Added
- **Phase 65 — Architectural Guardrails (`GUARD-01..03`):** `SignalablePid` newtype for all signaling, `PaneTransport` enum (`Local`/`Remote`/`None`), and focus-and-raise mouse isolation.
- **Phase 66 — Always-On Foreground RPC & Instance Discovery (`LIVE-01..04`):** `0600` RPC socket in TUI and GUI, child PTY env injection (`BILTERM_SOCKET`, `BILTERM_INSTANCE_PID`, `BILTERM_WORKSPACE_ID`, `BILTERM_PANE_ID`) with `from_pane` attribution, multi-instance registry with `--instance <pid|all>`, OIA `[RPC:LIVE]` and `:rpc`.
- **Phase 67 — Agent/Pane/Workspace CLI (`HERDR-01..04`):** `w<N>:p<M>` and semantic selectors (`@claude`, `@idle`, `@blocked`, ...), `bilterm agent|pane|workspace` subcommands, smart prompt injection (bracketed paste aware), zero-polling server-side `agent wait`.
- **Phase 68 — Semantic Introspection & Context Bus (`BEYOND-01..04`):** `agent.last_turn`, permission-gate interceptor with approve/deny, per-pane FIFO prompt queue, cross-agent `bilterm context` bus.
- **Phase 69 — Worktree Swarm & DAG Runner (`SWARM-01..04`):** atomic worktree agent spawner, `:swarm run <plan.toml>` DAG waves, diff/merge/clean, self-healing `verify_cmd` retry loop.
- **Phase 70 — Mission Control HUD & Time-Travel (`HUD-01..04`):** `:agents hud`, per-turn replay scrubber, stall/loop watchdog, full `UNI-R01` parity.
- **Phase 71 — Hierarchical Coordinates (`COORD-01..04`):** 5-level `D:(W,S,Y,P)` addressing, universal parser/resolver, title-bar coordinate badge, `:coords`, `coords.resolve`/`coords.format` RPC, `bilterm_coords_resolve` MCP tool, `[coords]` config, tmux pane ids.

## [3.2.0] - 2026-11-09

Feature and hardening release delivering Classic Drawer 2-line rows and focus-derived zoom (Phase 61), Nested TUI Shift/Alt local selection override and Vi copy-mode motions (Phase 62), Cross-platform `Primary` modifier, OS key profiles, Sticky Window mode, which-key overlay, keyboard-operable menu bar, and key conflict engine (Phase 63), Real-time byte-boundary traffic telemetry and `TRAFFIC MONITOR` window (Phase 64), Floating `DAEMON SUPERVISOR` management window and real PID tracking, and a top-to-bottom TDD overhaul of `:ssh-tmux` remote panes.

### Added
- **Phase 61 — Drawer Rows, Zoom Logic & Window State Preservation (`DRW-ROWS-01..02`, `ZOOM-01..02`, `WST-01`):**
  - Classic drawer two-line compact rows (`classic_row_lines`) with `[R:n]` header chips and `:drawer rows` toggle.
  - Effective zoom strictly derived from `z_stack.top()`, ensuring `toggle_zoom` is an idempotent toggle and preventing mouse hit-testing fall-through while zoomed.
  - Inactive window focus clicks now preserve OIA and prompt chrome (`was_active` gate); prompt mode, raw mode (`SavedPaneState`), copy mode, and scrollback offsets survive stack switches and column reflows.
- **Phase 62 — Nested TUI Selection Override & Vi Copy Mode Ergonomics (`NTUI-01..03`, `COPY-01..03`):**
  - `Shift` / `Alt` mouse drag local selection override when inner TUIs (`vim`, `htop`, `tmux`) capture mouse events.
  - Reassembled split-read inbound OSC 52 sequences across buffer boundaries; added OIA `MOUSE->APP` and `[COPY]` badges.
  - Scrollback-absolute selections with Vi/Emacs motions (`w`, `b`, `e`, `0`, `^`, `$`, `gg`, `G`, `H`, `M`, `L`, `/`, `?`, `n`, `N`), double/triple-click word/line selection, and dynamic copy mode hotkey hint bar (`src/ui/copy_hints.rs`).
- **Phase 63 — Keyboard-First Navigation, Sticky Window Mode & Key Conflicts (`KEYS-01..03`):**
  - Cross-platform `Primary` modifier (`Cmd` on macOS GUI, `Ctrl+Shift` on Linux/Windows) and per-OS key profiles (`mac`, `windows`, `linux`, `portable`, `legacy`).
  - Fixed macOS `Option` dead-key navigation and Windows `AltGr` compose handling; replaced conflicting `Alt+M` global chords.
  - Sticky Window mode (leader `w` / `Primary+O`) with which-key visual overlay (`src/ui/which_key_ui.rs`).
  - Keyboard-operable top menu bar across all 9 categories with mnemonics, hotkeys, and computed accelerators.
  - Key collision detection engine (`src/input/keyconflict.rs`), `:keys check|list|explain|profile` commands, `keys.*` JSON-RPC methods, and `bilterm_keys` MCP tool.
- **Phase 64 — Real-Time Traffic Telemetry & Traffic Monitor (`TMON-01..05`):**
  - Leaf module `src/traffic/` providing lock-free zero-allocation ring-buffer metrics across all 33 byte boundaries (`H01..H33`).
  - Live classification of escape sequences, control bytes, and printable text payloads.
  - Floating `TRAFFIC MONITOR` window in TUI and GUI (`src/ui/traffic_monitor_ui.rs`).
  - `:traffic` colon commands, `traffic.*` JSON-RPC methods, and `bilterm_traffic` MCP tool.
- **Daemon Supervisor & Real Process Tracking:**
  - Floating `DAEMON SUPERVISOR` management window in both TUI & GUI (`src/wm/daemon_window.rs`, `src/ui/daemon_window_ui.rs`).
  - Wired `:daemon list|status|start|stop|switch` and the top menu `Daemon` items to open and refresh the supervisor dialog.

### Fixed
- **Daemon PID 0 Bug:** Fixed `spawn_daemon` / `ensure_started` returning `PID 0`; now tracks real child OS process IDs, acquires lockfile, and registers in `DaemonRegistry` under `-d` / `--headless` flags.
- **`:ssh-tmux` Remote Pane Overhaul:**
  - Remote panes now run PTY-less, eliminating local shell double-echo and unintended local command execution.
  - Added `link_raw_input` to mask SSH passwords and credentials from echoing on screen or recording into shell history.
  - Implemented immediate fallback binding (`primary_pane <-> %0`) with background `list-panes` reconciliation on idle `tmux -CC` attach, eliminating `"Link down"` errors.
  - Fixed `:ssh-tmux prefill` to close active modals, exit raw/copy modes, and force open the prompt populated with `:ssh-tmux ` and cursor at the end.

Feature release delivering Drawer Window Peek & Live Preview (Phase 56), Smart MIME-Aware Clipboard Paste & Filterable Clipboard Viewer Window (Phase 57), Local AI Speech-to-Text (`STT`) Dictation (Phase 58), Embedded Chrome CDP Browser & 60fps Video Player Canvases (Phase 59), and the Multi-Surface Web Frontend Backend & `@agent-manager/protocol` v1 Bridge (Phase 60).

### Added
- **Phase 56 — Drawer Window Peek & Live Preview Pane (`DRW-PEEK-01..03`, #31):** Highlighting any live window or saved session in the Classic or Navigator drawer renders a zero-copy, zero-`SIGWINCH` floating preview pane (`:drawer preview [on|off|toggle|focus|dismiss]` / `:peek`, `P` in Classic drawer, `v` in Navigator drawer, JSON-RPC `drawer.preview`, MCP `bilterm_drawer_preview`) with `Enter`/click-to-focus and `Esc`/outside-click dismissal.
- **Phase 57 — Smart MIME-Aware Clipboard Paste & Filterable `CLIPBOARD` Viewer Window (`CLIP-01..04`, #31):** Pressing `Ctrl+V` in `RawPtyPassthrough` / `ALT_SCREEN` mode probes OS clipboard MIME types and wraps text in `DECSET 2004` bracketed paste (`\x1b[200~...\x1b[201~`), fixing `"No image or video found in clipboard"` in Herdr and Claude Code while passing `0x16` through for image/video clipboards. Added `Shift+RightClick` / `Shift+MiddleClick` SGR mouse bypass, inbound `OSC 52` decoding, a 200-entry multi-session `ClipboardRegistry` with `pane::redact` secret masking, and a floating, pinnable, dockable `CLIPBOARD` viewer window (`Ctrl+Alt+V`, Leader `;`, `:clipboard` / `:clips`, JSON-RPC `clipboard.*`, MCP `bilterm_clipboard`).
- **Phase 58 — Local AI Speech-to-Text (`STT`) Optional Module (`STT-01..03`, #33):** Independent zero-bloat voice dictation subsystem (`src/stt/`) supporting OpenAI-compatible Whisper endpoints (`whisper.cpp`, `speaches`, `LocalAI`, `vLLM`, `LM Studio`), Ollama audio models, and local CLI pipes (`whisper-cli`, `mlx_whisper`) with two-tier audio capture, push-to-talk/VAD, OIA `[🎙 REC]` telemetry, and safe staging into `FloatingCommandPrompt` (`Ctrl+Alt+S`, Leader `,`, `:voice`, JSON-RPC `voice.*`, MCP `bilterm_voice`).
- **Phase 59 — GUI Chrome Engine Web Browser Canvas & 60fps Video Player Canvas (`WEB-01..02`, `VID-01..02`, #33):** Embedded Chromium engine web browser canvas via CDP Screencast (`CdpBrowserEngine` under private `0700` profile sandboxing) with interactive mouse/keyboard/URL/history/zoom navigation (`Ctrl+Alt+B`, Leader `.`, `:browser`, JSON-RPC `browser.*`, MCP `bilterm_browser`), plus a 60fps RGBA hardware-accelerated video player canvas (`VideoCanvasEngine` via `ffmpeg` pipe with OSD transport controls and audio sync: `Ctrl+Alt+Y`, Leader `'`, `:video`, JSON-RPC `video.*`, MCP `bilterm_video`) across GUI (`GuiTextureQuad`) and TUI (`Kitty`/`Sixel`/`HalfBlock`).
- **Phase 60 — Multi-Surface Web Frontend Backend & `@agent-manager/protocol` Bridge (`WEB-FE-01..04`, #33):** RFC 6455 WebSocket `GET /ws` server implementing `@agent-manager/protocol` v1 (`hello`/`hello_ack`, `agent:init_list`, `agent:output` delta streaming with `seq`/`resumeFrom`, `agent:input`/`resize`/`create`/`kill`/`update`/`broadcast`/`history`/`approve`), atomic `workspace.view_model` RPC & REST routes (`GET /agents`, `GET /agents/:id`, `GET /logs/:id`, `POST /search`, `GET /tokens.css`), multi-client `ClientViewRegistry` decoupling browser viewports from local TUI/GUI state, and `SEC-R01`-confined `--web-dir` static SPA serving with opt-in `--cors-origin` (`Ctrl+Alt+W`, Leader `@`, `:web`, JSON-RPC `web.*`, MCP `bilterm_web_surface`).

## [3.0.5] - 2026-11-07

Bug-fix release. Thanks to @kitsumiko for the key-repeat fix.

### Fixed
- **Holding a WM toggle key no longer flickers it (supersedes #20, thanks @kitsumiko).** Key auto-repeat (`KeyEventKind::Repeat`) of a chord the window manager consumes as a toggle (F7 drawer, Ctrl+P palette, the leader key, user `[keybindings]` toggles, ...) is now ignored, so a held key fires once. The filter only applies to keys the WM actually handles: keys forwarded to the pane, including `Alt+h/t/c/l/x`, `Ctrl+Space`, `F2` and `F5` in alt-screen apps, keep their auto-repeat.

## [3.0.4] - 2026-11-07

Bug-fix and tooling release. Thanks to @kitsumiko for the `agent.wait`, macOS `verify.sh` and docs fixes.

### Fixed
- **`agent.wait` no longer blocks the JSON-RPC server (#26).** Previously, a client waiting for an agent message stopped every other client's requests until the wait ended, which took up to 10 s. Waits that have no message yet are now parked and checked every 50 ms while the serve loop keeps handling other requests. This applies to the Unix-socket, TCP and HTTP endpoints. The 10 s timeout cap is unchanged, and at most 64 waits can be parked at once.
- **`scripts/verify.sh` runs under macOS `/bin/bash` 3.2 (#25).** It no longer uses `mapfile`, empty arrays no longer trip `set -u`, an unknown `--only` group or `--tier` exits 2, and the summary line no longer picks up the extra spaces BSD `wc -l` adds. The macOS CI job is green again and is now a required check.

### Changed
- **`scripts/build-release-assets.sh` builds only the Linux targets, and builds the tag (#24).** It used to try to cross-link the macOS targets, which fails without the Apple SDK, so it aborted before packaging anything. It also copied its windows-gnu zip over the `bilterm-x86_64-pc-windows-msvc.zip` alias, which an upload would have used to replace the native Windows installer. macOS and Windows archives come from the `release-binaries` workflow. The script now builds the tag in a clean worktree, and adds `--upload`, which merges its checksums into the release's `SHA256SUMS`, and `--no-build`.

### Documentation
- Current-version references are back in sync with `Cargo.toml`: README badge, docs hub, user guide, man page, `flake.nix` and API examples (#27).
- Fixed the `secure_fs` path in `CLAUDE.md`, `AGENTS.md` and the docs. It is `src/secure_fs.rs`, not `src/util/secure_fs.rs` (#27).

## [3.0.3] - 2026-11-07

Security and hardening release. Thanks to @kitsumiko for reporting and fixing all of the issues below.

### ⚠️ Breaking: TCP listeners now require `--token-file`
`bilterm --headless --listen 127.0.0.1:PORT` (also `[::1]:PORT` and `localhost:PORT`) **no longer starts without a bearer token**. Loopback TCP can be reached by every local user and, cross-protocol, by any web page you visit, so it now needs a token just like remote listeners.

To migrate, create a `0600` token file and pass it with `-t/--token-file` (or `BILTERM_TOKEN_FILE`):

```sh
umask 077; mkdir -p ~/.config/bilterm
head -c 32 /dev/urandom | base64 > ~/.config/bilterm/token   # >= 16 chars, mode 0600
bilterm --headless --listen 127.0.0.1:7370 --token-file ~/.config/bilterm/token
bilterm ctl --token-file ~/.config/bilterm/token 127.0.0.1:7370 workspace.status
```

Custom clients must send `auth.login` with the token before any other request. Alternatively, use the default private Unix socket, which checks the peer UID and stays tokenless.

### Security
- **[GHSA-637v-r3qr-rm5x](https://github.com/bilterm/bilterm/security/advisories/GHSA-637v-r3qr-rm5x) (high): a tokenless loopback TCP control listener could be driven cross-protocol from a web page or by any local user (#22).**
  - TCP listeners now require a token (see above).
  - The JSON-RPC line reader now replies once and **closes the connection** on any non-JSON or HTTP-shaped line, so an HTTP body is never dispatched. This applies to both TCP and Unix sockets.
- **[GHSA-6269-rw3f-9hr4](https://github.com/bilterm/bilterm/security/advisories/GHSA-6269-rw3f-9hr4) (high): `:record pane <path>` wrote to any path and followed symlinks, so a file could be overwritten via RPC/MCP (#23).**
  - Under automation confinement, `:record pane` only accepts a plain file name inside the confine directory, the same as `:record` and `:record workspace`.
  - User-chosen recording paths are written atomically with mode `0600`. A symlink at the final path is replaced, not followed.
- **OSC 52 clipboard passthrough is sanitized (#16).**
  - Each sequence ends at its own terminator, and only well-formed set-clipboard payloads are forwarded.
  - Clipboard read queries are dropped.
- **Kitty graphics and VT side-channel state are bounded (#17).**
  - Images are limited to 512 px per side, size arithmetic is checked, and the payload size is capped.
  - Retained notification and image lists drop their oldest entries once full.
- **Session and layout state files are written privately: `0600` files in `0700` directories (#18).**
- **The daemon stop command only signals a PID that still holds the daemon lock (#19).**
  - PIDs ≤ 1 and PIDs that don't fit in a `pid_t` are rejected.
  - A stale lock is cleaned up without sending any signal.

### Fixed
- Ctrl/Alt/Shift with arrows, Home/End, Insert/Delete, PageUp/PageDown and F1–F12 now send standard xterm modifier sequences (`CSI 1;m X` / `CSI n;m ~`), so word-jump and selection work in shells and editors. Unmodified Insert now sends `CSI 2~` (#21).
- Fixed 21 broken or invalid rustdoc intra-doc links.

### CI
- Added a PR/push CI workflow that runs clippy, a quick verify and `cargo-deny`. Actions are pinned to commit SHAs and run with least-privilege permissions (#13).
- Hardened the `release-binaries` workflow (#14).

## [3.0.2] - 2026-11-07

### Added
- **Multi-Mode Window/Session/Drawer Rename Dialog (`src/wm/rename_dialog.rs`, `src/ui/rename_dialog_ui.rs`)**:
  - Interactive `RenameDialog` modal supporting in-place renaming of windows, sessions, and drawer entries with input validation, `Esc` cancellation, and `Enter` submission.
  - Surface parity across `:rename-window [name]`, `:rename-session [name]`, context menus, and JSON-RPC dispatch.
- **Right-Click Context Menus Across All UI Modes (`src/input/mouse.rs`, `src/input/mouse_wm.rs`, `src/wm/drawer/menu.rs`)**:
  - Interactive right-click context menu handling across Classic, Modern Minimal, and Liquid Glass UI modes.
  - Quick-action menus for Window Rename, Split, Close, Zoom, Pin, and Theme/Profile switching.
- **100% Colon Command & Command Palette Parity**:
  - Full parity across canonical `Action` enum, `:colon` parser, fuzzy Command Palette (`PALETTE_CATALOG`), tab completion, and JSON-RPC dispatch.
  - Refactored large modules into focused submodules (`src/api/rpc_dispatch.rs`, `src/input/keymap_tables.rs`, `src/input/modal_palette.rs`, `src/ui/help_catalog_data.rs`, `src/wm/window_manage_bulk.rs`).
- **Phase 45 8-Profile Design System (`src/ui/design/{config,profiles,tokens}.rs`)**:
  - Complete token engine and persistent configuration for all 8 design profiles: `ClassicIBM`, `BorlandTurbo`, `ModernMinimal`, `LiquidGlass`, `CyberpunkNeon`, `SolarizedDark`, `NordFrost`, and `MonochromePhosphor`.
  - Verified by `tests/design_system_coverage.rs`.
- **Cross-Platform `BiltermLiveDriver` Test Suite (`tests/bilterm_live_driver_suite.rs`, `tests/live_driver_support/`)**:
  - 4-mode automated live driver architecture for testing end-to-end PTY interaction, window management, and UI rendering across platforms.

### Fixed
- **11 Phase 51 Follow-ups Resolved (`51-FOLLOWUPS.md`)**:
  - Effective area calculation for docked traffic windows (`src/wm/agents_geometry.rs`, `tests/panel_dock.rs`).
  - Preserved dock notices during `:arrange` (`src/wm/layout_profile.rs`).
  - Accurate runtime transport attribution for `:ssh-tmux` panes (`src/pane/capture.rs`).
  - Palette Enter prefill for fill-in command entries (`src/input/modal_palette.rs`).
  - Dedicated key chords and `Action` lowerings for `:arrange <pattern>`.
  - Data-only split for `:agents status` / RPC query vs. window presentation.
  - Module line ceiling splits: `src/wm/drawer.rs` + `src/wm/drawer/ops.rs`, `src/wm/agents_window.rs` + `src/wm/agents_window_ops.rs`.
  - Test line ceiling split: `tests/phase51_uniformity.rs` + `tests/phase51_uniformity_support/`.
  - 100% hermetic test execution with isolated RAII temporary state directories across drawer and state suites.
  - Source tree map documentation updates in `AGENTS.md` and `CLAUDE.md`.
  - Accurate persistent SSH+tmux bridge descriptions in `docs/architecture.md`.

## [3.0.1] - 2026-11-06

### Fixed
- **Linux `<F7>` & Function/Special Key Routing (`src/input/{keymap,modal,mouse}.rs`, `src/wm/{drawer,session}.rs`, `src/ui/gui_font/linux_x11.rs`, `src/app.rs`)**:
  - Allowed plain `<F7>` in `ALT_SCREEN` / `RawPtyPassthrough` to both open and close the slide-out drawer under default `RawFkeyMode::Auto` and `Bilterm`, and ensured `Alt+F7` always toggles the drawer even during `BlockPage` hold.
  - Updated `WindowManager::toggle_drawer()` and `apply_config()` so `<F7>` closes `DrawerVisibilityMode::Fixed` and `AutoHide` hovered drawers on the first press.
  - Bypassed focused utility windows (`Fonts`, `Commands`, `ScriptStudio`, `AgentsList`, `SessionMap`, `Agents`, `McpConsole`) on `<F7>` / `Alt+F7` and blurred utility windows when focusing/opening the drawer.
  - Allowed unhandled `F1..F12` (`F1` Help, `F2` Split, `F3` Hints, `F4` Mode, `F6` Deck, `F8` Copy, `F9` Inspector, `F10` Quake, `F12` Raw) and global `Ctrl+` / `Alt+` chords (`Ctrl+P` Palette, `Alt+M` Layout, `Alt+1..9`, etc.) to pass through while the drawer (`Classic` or `Navigator`) is focused.
  - Added Modern bottom F-key bar mouse click hit-testing (`F1 Help`, `F2 Split`, `F5 Zoom`, `F7 Drawer`, `F11 Style`, `F12 Raw`) and blurred drawer focus when clicking top-bar pane pills.
  - Preserved uppercase on `Alt+Shift+<letter>` (`Alt+Shift+H/J/K/L` pane resize), added X11 keypad navigation keysyms (`0xFF80`, `0xFF89`, `0xFF95..=0xFF9F`), ignored `CapsLock`/`NumLock` state bits on `F1..F12`, accepted `KeyEventKind::Repeat`, and deduplicated X11 `MOTION_NOTIFY` events per cell when not dragging.
- **Script Studio (`:script` / `:studio`) Window Controls (`src/ui/script_studio_ui.rs`, `src/input/{script_studio,script_studio_keys}.rs`, `src/wm/script_studio.rs`)**:
  - Fixed title-bar badge layout (`[•]` at `r_edge - 11..-8`, `[□]` at `r_edge - 8..-5`, `[X]` at `r_edge - 5..-1`) so `[•]` no longer overwrites `[□]` and clicking `[X]` closes the window instead of docking it.
  - Compacted `TOOLBAR_TEXT` (`63` cols, 1-cell glyphs) so all 6 buttons (`Run`, `Step`, `Reset`, `Rec`, `Edit`, `Save`) fit inside the default 66-col window and match exact click hitboxes and `[● Rec]` / `[✎ Edit]` highlight offsets.
  - Updated `FOOTER_TEXT` (`"F5:Run F10/n:Step r:Reset R:Rec i:Edit x:Del o:New s:Save *:Pin"`), made footer hotkeys clickable, enabled clicking an editor line to position `cursor_col` and enter `[EDIT]` mode on second click, cleared `docked = false` on `ScriptStudioOp::SetRect` when dragging/resizing a docked window, and stripped `KeyModifiers::SHIFT` on `KeyCode::Char(_)` in nav mode.

## [3.0.0] - 2026-11-06

### Added
- **Agent-to-Agent Messaging & Coordination (Phase 52, AGT-01..03, UNI-R01)**:
  - **Addressing & Bounded Mailboxes (`AGT-01`)**: Stable per-pane agent names (`:agent name [id] <name>`, `agent.name`, env `BILTERM_AGENT`) mapped in `AgentMailRegistry` with ordered per-recipient mailboxes (`MAX_INBOX_DEPTH = 64`, `MAX_BODY_BYTES = 8192`).
  - **Three Delivery Modes (`AGT-02`)**: `mailbox` (default queued delivery), `nudge` (one-line notification injected into the target pane only when idle/waiting and automatically suppressed during `!ECHO` password lock or `ALT_SCREEN`), and `file` (`0600` private payload file written via `secure_fs` under `agent-mail/<to>/msg-<id>.txt` with path attached), plus blocking/polled `agent.wait` with reply matching and timeout.
  - **Coordination, Safety & Surfaces (`AGT-03`)**: `:agent <name|send|broadcast|inbox|ack|list|enable>`, JSON-RPC `agent.{name,send,broadcast,inbox,ack,list,wait}`, MCP tool `bilterm_agent_mail`, dynamic MCP resource `bilterm://agent/<name>/inbox`, `/events` `AutomationEvent::AgentMessage`, unread mail badges (`✉N`) in the `AGENTS` list window and Navigator drawer, opt-in `[api] allow_agent_messaging` gate, per-sender rate limit (`32/min`), and `reply_to` hop-count loop guard (`MAX_HOPS = 8`).
- **Session & Window Management (Phase 53, SES-01..05, UNI-R01)**:
  - **Cross-Session Window Move (`SES-01`)**: Live window migration between sessions (`:window move <session>`, Navigator `m` key, and right-click context menu) preserving the live PTY process, scrollback buffer, running command, and z-order/focus invariants.
  - **Window & Session Rename (`SES-02`)**: `:window rename [id] <new>` and `:session rename <old> <new>` with `validate_safe_name`/`sanitize_display` enforcement and deterministic duplicate disambiguation.
  - **Multi-Select & Atomic Bulk Operations (`SES-03`)**: Multi-select windows in the Navigator (`Space`, `Shift+Up/Down`, `Ctrl+A`, `Ctrl+Click`, `:window select <toggle|range|all|none|invert|id>`) with visual `[✓]` badges and all-or-nothing bulk actions (`:window bulk <move|close|force-close|rename-prefix|tile|pin>`) honoring exit-guard protection.
  - **Single-Step Topology Undo & Persistence (`SES-04`)**: `TopologyUndoEntry` undo stack (`:window undo`, Navigator `u` key) restoring placement, name, order, and selection across moves, renames, and bulk operations, persisted across TOML session save/load.
  - **Automation API Parity (`SES-05`)**: JSON-RPC `window.{move,rename,select,bulk,undo}` and `session.rename`, plus MCP tool `bilterm_window_manage`.
- **Session Packing Viewer & Drag-and-Drop (Phase 54, VIEW-01..04, UNI-R01)**:
  - **Deterministic 2D Squarified Treemap (`VIEW-01`)**: Pure layout engine (`pack_sessions_treemap`) packing sessions and nested sub-sessions into proportional 2D containers with character-cell aspect ratio compensation and zero-panic tiny-rect fallback.
  - **Non-Modal `SESSION MAP` Window (`VIEW-02`)**: First-class floating, pinnable (`[•]`), and dockable (`[□]`) window (`:sessions map`, `:packing`) rendering packed session containers and window cards in both TUI (Borland box-drawing) and `--gui` vector mode.
  - **Mouse Drag-and-Drop & Keyboard Equivalents (`VIEW-03`, `VIEW-04`)**: Drag window cards across session containers by mouse (highlighting valid drop targets, `Esc` to cancel) or via keyboard pickup/target/drop (`Space`/`m` pickup, `Tab`/arrows target session, `Enter` drop, `Esc` cancel), plus JSON-RPC `session.map` and MCP tool `bilterm_session_map`.
- **Daemon Supervisor & Multi-Daemon Awareness (Phase 55, DAEM-05..08, UNI-R01)**:
  - **Singleton Lock & Auto-Dispatch (`DAEM-05`)**: Exclusive flock/PID `DaemonLock` (`daemon-singleton.lock`) under `0700` `secure_fs` runtime dir with stale-PID verification (`kill(pid, 0)`) and automatic stale socket recovery; `bilterm ctl` auto-spawns the singleton daemon on first need.
  - **Opt-In Multi-Daemon Isolation (`DAEM-06`)**: `--daemon --name <name>` and `[daemon] mode = "multi"` isolate each named daemon with its own `daemon-<name>.sock`, `daemon-<name>.lock`, and metadata entry.
  - **Live Peer Registry, Handshake Safety & Cross-Daemon Find (`DAEM-07`, `DAEM-08`)**: `DaemonRegistry` with atomic `0600` JSON metadata and dead-peer pruning, `CARGO_PKG_VERSION` wire handshake check, `:daemon <list|status|start|stop|switch|prune>`, leader chords `Ctrl+X D <L|S|N|Q|W>`, `Tools > Daemons` menubar dropdown, JSON-RPC `daemon.*`, MCP tool `bilterm_daemon`, and cross-daemon `:find` discovery (`Origin::Daemon`).

## [2.9.0] - 2026-11-06

### Added
- **First-Class Utility Windows & Script Studio (Phase 51.2, WIN-01..03, UNI-R01)**:
  - **FONTS Utility Window (`WIN-01`, `:fonts`, `:font list`, `:font presets`, `:font scan`)**: First-class floating, pinnable, and dockable window for live typography configuration. Unpinned mode dismisses on Enter apply; pinned mode (`*` or `[•]`) stays open for instant real-time A/B visual comparison while cycling font presets and custom TTF files. Includes `+`/`-` point-size stepping, `[`/`]` scale percentage stepping, `a` apply-to-all toggle, `s` directory rescan, and menubar integration (`View -> Fonts Window`).
  - **Pinnable COMMAND PALETTE Window (`WIN-02`, `:commands`, `:palette`)**: Searchable command window supporting one-shot execution and persistent workbench mode. Pressing `Alt+P` or `*` or clicking `[•]` inside `Modal::Palette` (`Ctrl+P`) promotes the search modal into `CommandWindowState` with query retained. Records command executions, timestamps, exit status, and return messages into a scrollable `OUTPUT / HISTORY` bottom pane.
  - **SCRIPT STUDIO Window (`WIN-03`, `:script`, `:studio`)**: Multi-line `:colon` and shell script editor with live single-step debugging (`[⏭ Step (F10)]`, program counter `▶`), full script runner (`[▶ Run (F5)]`), debugger reset (`[↺ Reset]`), live action recorder (`[● Rec (Ctrl+R)]` capturing executed Bilterm commands into the buffer), and secure persistence (`[💾 Save]` / `[📂 Load]` under `~/.config/bilterm/scripts/*.bt` via `secure_fs` `0600`/`0700`).
  - **Mutual Focus Exclusivity**: Opening any utility window or focusing terminal panes automatically blurs other utility windows and releases keyboard ownership cleanly.
- **Bundled Retro Fonts & Online Font Installers**:
  - Bundled retro fonts: `Lazenby Computer` (Smooth & Liquid variants) and Google Font `VT323` classic DEC pixel terminal font.
  - On-demand Google Fonts installer: `:font google <name-or-url>` downloads and activates Google Fonts dynamically.
  - ZIP / URL font archive installer: `:font add <path.zip|url>` unpacks and loads custom font archives into `~/.config/bilterm/fonts/`.
- **Persistent SSH + `tmux -CC` sessions (`:ssh-tmux`, Phase 51.1, PST-01..04, UNI-R01)**:
  - **Real PTY transport & macOS PATH**: `:ssh-tmux <user@host> [session]` spawns a dedicated PTY running `ssh -tt` into `tmux -CC new-session -A -s <name>` wrapped in a login shell (`exec $SHELL -lc ...`) that includes macOS Homebrew and MacPorts paths (`/opt/homebrew/bin`, `/usr/local/bin`, `/opt/local/bin`).
  - **Honest status & password safety**: Status honestly reports `connecting` until the `ESC P 1000 p` sentinel arrives. Host-key questions and password prompts render interactively in the primary pane with raw keystroke pass-through, bypassing command prompt history, undo/redo buffers, `history.log`, and Find search indexing.
  - **Supervisor & auto-reconnect with exponential backoff**: Deterministic, capped exponential backoff (1s, 2s, 4s, 8s, 16s, 30s; max 20 attempts) automatically reconnects after network drops or transient `%exit` reasons (`server exited unexpectedly`, `lost tty`, `too far behind`, `connection`). Never retries fatal auth errors, missing `tmux`, user disconnects, or cleanly ended sessions.
  - **Topology hydration**: Reconnecting panes settle 300 ms, run `refresh-client -C`, and hydrate screen buffers with `capture-pane -p -e -J -S -2000 -t %N`, holding live output during hydration to prevent interleaved text corruption. Stale unmapped panes are tagged with orphan banners.
  - **Held exit banners**: Exited remote SSH and tmux panes persist with an interactive status banner displaying return code, exit cause, and last diagnostic output lines rather than closing abruptly; click or `r` respawns in-place.
  - **Honest restore labels**: Restoring a saved workspace session no longer marks local shells with remote badges; displays `(not connected)` until reconnected.
  - **SSH keepalive & fresh TCP policy**: Passes `ServerAliveInterval=15`, `ServerAliveCountMax=3`, `TCPKeepAlive=yes`, and `ConnectTimeout=15`. Sets `ControlMaster=no` and `ControlPath=none` for persistent links so every reconnect establishes a fresh TCP connection.
  - **Structured tracing**: Structured `bilterm::link` tracing events (`link.connect`, `link.up`, `link.down`, `link.retry`, `link.give_up`, `link.control_exit`, `link.spawn_failed`, `link.hydrate`, `pane.exit`) with redacted argv (`redact_ssh_argv`) and zero secret leakage in `bilterm.log`.
  - **Unified verbs, chords, menu items & API**:
    - Verbs: `:ssh-tmux reconnect`, `:ssh-tmux disconnect`, `:ssh-tmux info`, `:ssh-tmux prefill`.
    - Keybindings: `Ctrl+Alt+R` (reconnect, reserved in raw passthrough), leader `Ctrl+X U` (reconnect), `Ctrl+X Q` (disconnect), `Ctrl+X u` (prefill).
    - Banner keys: `Enter` / `r` (reconnect), `x` (disconnect), `d` (detach), left-click on banner row (reconnect).
    - Menu bar: Top menu Tmux dropdown items for all four verbs.
    - Automation: JSON-RPC method `remote.link` (`op: "status" | "reconnect" | "disconnect"`), and MCP tool `bilterm_remote_link` (14th tool).
  - **Behaviour changes to note**:
    - `remote.connect_tmux` / `remote.connect_ssh{tmux_session}` returns `status: "connecting"` rather than `connected_ssh_tmux`.
    - `TmuxControlBridge::new()` starts empty (no longer pre-seeded with `%0 -> pane 1`).
    - One persistent remote tmux link can be active at a time; starting a second returns an error instructing to disconnect first.
    - `:ssh` pane OpenSSH connection multiplexing uses `ControlPersist=10s` (shortened from 60s).
- **Graph edges trace real communication.** Edge brightness is a pure function of how often and how recently a pair talked (terminal braille and GUI vector alike). After `agents_window.edge_fade_secs` (default 60, also `:agents fade [secs]`) it decays to a floor and never disappears once the pair has spoken.
- **Communication topology.** A bounded, session-long record of which pairs communicated (count, first/last event) that survives the 512-event ring: `:agents topology` (data over RPC/MCP) and `:agents topology export <name>` (private `0600` file).
- **Find window: `:find agent|session|history` and `Ctrl+Alt+F`** (Phase 50.1). One fuzzy, ranked search over open agents and panes, live and saved sessions, and command history (View > Find Agents / Find Sessions / Find Command History). Every row shows its source (`[live]`, `[saved:<name>]`, `[log:<name>]`). Secret-looking commands are never stored or indexed; secret-looking `history.log` lines are masked on read and only counted (`n masked`). `:finder` drives the open window. Read-only automation: RPC `find.agents`, `find.sessions`, `find.history`, and MCP `bilterm_find` (MCP now has 11 tools). Coverage limits (SSH and tmux, raw-mode input, the `tmux -CC` bridge not reachable from any command) are documented in user guide chapter 12. Bare `:find <text>` and `:search` are unchanged except for the three reserved first words.

## [v2.8.0] - 2026-11-02

### Added
- **Pin the MCP window**: `:mcp pin|unpin` or `*` in the console. A pinned window stays open and stops grabbing the keyboard: Esc (or a click elsewhere) returns focus to the panes, a click inside takes it back, `:mcp close` unpins and closes. The title shows `[PIN]`.
- **Pin the drawer from the keyboard/commands**: `*` in the focused drawer toggles Fixed/OnDemand; `:drawer unpin` added (`:drawer pin` already existed).
- **Interactive panel scale (GUI)**: Ctrl+wheel over the drawer or MCP window, `[` / `]` in either, `:drawer scale N`, `:mcp scale N` (each panel scales independently; `:panel scale 75..200` still sets both).

## [v2.7.0] - 2026-11-02

### Added (Phase 49: command parity and API)
- **Colon parity**: every key-only action now has a colon form (`:crosshair cycle`, `:layout cycle`, `:focal radius`, `:prompt move|resize-height|resize-width`, `:search prefill`).
- **Command registry** (`src/command_registry.rs`): one catalog (name, sub-arguments, summary, alias target, examples, shortcut) joined from completion, palette and help, with drift tests; `bilterm://commands` reads it. Descriptions added for about 80 previously undocumented commands.
- **MCP resources** (`bilterm://state`, `config`, `commands`, `pane/<id>`) and granular error codes (`-32602` invalid params/unknown tool, `-32601` unknown method, `-32603` internal).
- **HTTP + SSE transport**: `bilterm --headless --http 127.0.0.1:PORT` (loopback only, bearer token file 0600, Host/Origin checks, body/header limits; `POST /rpc`, `GET /events`, `GET /health`).
- **`:get`, `:set`, `:config list|save`, `:state`, `:appearance save`** with dotted config keys; `wm.command` results carry a `data` field. API callers (RPC, HTTP, MCP, `pane.send_keys`) cannot write config unless `[api] allow_config_write = true` (default off); the `[api]` section is never settable over the API.
- **Conformance suite** `tests/api_conformance.rs`, `bilterm::api::RPC_METHODS`, and `bilterm::api::parse_ctl_args`.

### Changed
- **JSON parser is now strict (RFC 8259)**: leading-zero numbers, unknown escapes and raw control characters in strings are rejected (floats and surrogate pairs are now accepted). Lax clients may need adjusting; bilterm's own writer is unaffected.

### Fixed
- Base16 TOML themes with standard mixed-case keys (`base0B`) no longer silently keep default colours for those slots; font family display names ("IBM 3270", "PxPlus IBM VGA8", "Tektronix 4014") are accepted by `:font`.
- MCP console: grafting a session onto its current parent is an error; `J`/`K` at a list edge report "already at the top/bottom". `:config save` keeps comments and CRLF; `:get` on a scalar's child key reports an unknown key.
- `bilterm ctl workspace.status` (endpoint omitted) now treats the first argument as the method when it is not an endpoint; it was previously taken as the endpoint.

## [v2.6.0] - 2026-11-02

### Added
- **New appearance system (Phases 44-46)**: `[appearance]` config section and `:appearance legacy|obsidian|midnight|arctic|liquid` (session-only). Obsidian is the default for fresh installs; existing configs keep their look until `profile` is set. Legacy renders exactly as before; nothing was removed.
  - Non-Legacy looks restyle palette, glyphs and chrome; Midnight and Arctic are new palettes. A bundled JetBrains Mono (SIL OFL) is the default font for non-Legacy looks.
  - Display modes `:mode standard|minimal|zen` (Zen keeps a one-line input and shows notices there), `ShellLayout` as the single source of bar offsets for the TUI, GUI and mouse hit-testing.
  - Navigator pills in the top bar, pane chrome options (`[appearance] title = all|focused|none`, `focus_ring`; `:chrome title|ring`), and a contextual split/zoom/close strip on the focused pane.
- **Drawer and `:mcp` console**: horizontal and vertical scrolling (wheel, Shift+wheel, arrows, `h`/`l`), viewport wheel scrolling without moving the selection, `:mcp size <cols>x<rows>|auto`, wider drawer clamp, and GUI-only text scale `:panel scale <75..200>`.
- Command palette (Ctrl+X `:`) entries for the new commands plus about 20 previously missing ones; Tab completion lists every parser command. Parity tests keep both lists in sync with the parser.

### Fixed
- `scripts/verify.sh` isolates `XDG_STATE_HOME` so tests no longer read real sessions.

### Known limitations
- Live-GUI rendering of the new looks, Zen, pills and panel scale is test-verified only; Windows/macOS builds of the bundled-font call sites are verified by CI only. `:appearance`, `:mode` and `:panel` do not persist; `[appearance] padding` is not implemented.

## [v2.5.1] - 2026-10-31

### Added
- **Snazzy Rich Glyphs & Frosted Glass Visual Style (`src/ui/visual_style.rs`, `src/ui/mod.rs`, `src/ui/status_bar.rs`, `src/main.rs`)**:
  - Added `:snazzy`, `:glass`, `:style [classic|snazzy|glass|both]` (`F11` cycle) and CLI flags `--snazzy`, `--glass` (`--gui-glass`), and `--drawer-push`.
- **Configurable Function Keys (`F1..F12`) in RAW Mode (`src/ui/visual_style.rs`, `src/input/keymap.rs`, `src/input/mod.rs`)**:
  - Added `RawFkeyMode` (`:fkeys [auto|bilterm|app|send F1..F12]`, `--raw-fkeys <auto|bilterm|app>`): `auto` (default) triggers Bilterm actions for `F1..F12` in RAW shell mode while auto-forwarding to `ALT_SCREEN` TUI apps; `Shift+F1..F12` always sends the raw VT escape sequence to the app; `Alt+F1..F12` or `Ctrl+X F1..F12` always runs the Bilterm action.
- **Top-Level Session Save & Rename + Drawer Session Hotkeys (`src/colon_command/parse.rs`, `src/wm/session.rs`, `src/input/modal.rs`)**:
  - Added top-level `:save [name]`, `:rename [old_name] <new_name>`, `:session save [name]`, `:session save-as <name>`, and drawer `s` (save session) / `r` (rename session) / `:` (command prompt) hotkeys.

### Fixed
- **Per-Window Theme & Element Color Overrides + Canvas Background (`src/ui/mod.rs`, `src/ui/renderer.rs`, `src/ui/contrast.rs`, `src/ui/theme_import.rs`, `src/wm/chrome_style.rs`, `src/wm/v2_runtime.rs`)**:
  - Fixed `WorkspaceWidget::render` and `GuiWorkspaceRenderer::render_workspace` to pass the fully resolved per-window `pane_palette` (including `:window cursor-color`, `bg`, `font-color`, `prompt-bg`, `prompt-color`, `status-color`, `badge-color`, `crosshair-color`, `shadow-color`) to `CompositePaneWidget`.
  - Fixed `readable_canvas_cell_style` and `render_output_canvas` so unhighlighted `Color::Reset` canvas cells paint with the window's resolved `palette.window_frame_bg` and `palette.text_fg` instead of staying Borland Blue.
  - Fixed `OpenColorScheme::to_theme_palette` so `:iterm` schemes populate `text_fg` and `cursor_fg`, and cleared stale active-window theme overrides when running `:theme <preset>` or `:iterm`.
- **Slide-Out / Push-Out Drawer Title, `Ctrl+X`, `F7`, and Minimize/Maximize Controls (`src/ui/drawer.rs`, `src/wm/drawer.rs`, `src/input/keymap.rs`, `src/input/mouse_wm.rs`)**:
  - Renamed drawer header from `"HERDR"` to `"DRAWER"`, fixed `Ctrl+X` leader chords while the drawer is focused, fixed `F7` when `BlockPage` scroll mode is not holding a page, and wired clickable `[_]`, `[□]`, `[X]`, and `[M:Float]`/`[M:Push]` drawer controls.
- **Session Startup & Installer Hardening (`src/main.rs`, `src/wm/mod.rs`, `src/vt/worker.rs`, `scripts/install.sh`, `scripts/build-binaries.sh`)**:
  - Prevented CLI `-n`/`-B` double-shell spawning and `DISABLE_AUTO_UPDATE=true` propagation to avoid `oh-my-bash` `update.lock` collisions.
  - Fixed unbound `SHARE_DIR` (`SHARE_ROOT`) in `scripts/install.sh`, auto-rebuilt stale release binaries during install, and added comma-separated `--targets` support in `scripts/build-binaries.sh`.

## [v2.5.0] - 2026-10-31

### Added
- **2D Rectangular Block Selection, Highlight & Copy (`src/pane/modes.rs`, `src/pane/scroll.rs`, `src/input/mouse.rs`, `src/input/modal.rs`, `src/input/keymap.rs`, `src/ui/oia.rs`, `src/colon_command/parse.rs`)**:
  - Added first-class `:rect` / `:select` / `:copy rect` commands and `Alt+R` (`Action::SelectCommand("rect")`) to enter 2D rectangular block selection mode with an OIA `" INPUT: RECT [F8/Enter/Esc] "` / `" INPUT: RECT BOX "` status indicator.
  - Added `Alt+LeftClick` / `Alt+LeftDrag` on any pane's `OutputCanvas` to drag-select a 2D rectangular region (even inside `RawPtyPassthrough` / mouse-reporting TUI apps), keeping the rectangular highlight visible on mouse release while yanking the block to the system/OSC 52 clipboard and paste buffer.
  - Added `:rect mode [on|off|toggle]` so plain `LeftClick` / `LeftDrag` on the output canvas performs 2D rectangular selection without holding `Alt`.
  - Added coordinate-based `:rect <r1> <c1> <r2> <c2> [copy|highlight]` for exact 1-based (`row`, `col`) rectangular block highlighting or copying, plus `:rect all [copy]`, `:rect copy` (`:rect yank`), `:rect cut`, and `:rect clear`.
  - Added `r` / `R` toggle in Vi Copy Mode (`F8`) and preserved `CopySelectionKind::Block` during `Shift+Arrow` / `Alt+Shift+Arrow` selection extension.
- **Full Per-Pane Session Persistence — Layout + Shell + Running Software/Commands + CWD (`src/wm/session.rs`, `src/wm/layout_profile.rs`, `src/wm/journal.rs`, `src/wm/session_manager.rs`, `src/pane/mod.rs`, `src/pane/scroll.rs`, `src/config/mod.rs`)**:
  - Extended `SavedPaneState` and `PaneJournalRecord` with `shell: Option<String>`, `shell_args: Vec<String>`, `running_command: Option<String>`, and `remote_target: Option<String>` alongside `cwd: Option<String>`, `title`, `prompt_pos`, `prompt_height`, and `PaneChromeStyle`.
  - Live pane state introspection via `CompositePane::resolve_pane_cwd()` (`OSC 7` -> `/proc/<fg_or_shell_pid>/cwd` -> `tracked_cwd` -> `current_dir()`) and `CompositePane::resolve_running_command()` (`prompt.running_command` excluding trivial `cd`/`clear`/`cls`/`exit`/`logout`, plus `/proc/<fg_pgid>/cmdline` foreground process inspection on Linux).
  - Added `session_restore_processes: bool` (default `true` in `config.toml`) and unified `WindowManager::restore_session` with `apply_saved_session_snapshot` so every session restore/switch spawns each pane with its saved `shell`, `shell_args`, and `cwd` and automatically relaunches each pane's saved `running_command` (`htop`, `vim`, `cargo watch`, `ssh`, `tail -f`, etc.).
  - Added `:session processes [on|off|toggle]`, `:session cmd [<command>|clear]`, `:session shell [<program> [args...]]`, `:session cwd [<path>]`, `:session relaunch` (re-executes saved `running_command` across panes), and `:session info` (`:session inspect` / `:session details`) for per-pane `shell`, `cwd`, and `cmd` inspection.

## [v2.4.1] - 2026-10-31

### Added
- **Per-Window Theme Browser & Interactive Window Style Customizer (`src/wm/window_style.rs`, `src/mcp_console/mod.rs`, `src/wm/v2_runtime.rs`)**:
  - `:window` (or `:window menu` / `:window list` / `:window customize`) opens an interactive Borland/MCP customizer popup for the focused window with 1-click/Enter selection for per-window themes, outlines, bold borders, and individual element color pickers.
  - `:window theme` (or `:window theme list`) opens a dedicated **Per-Window Theme Browser** listing all 14 built-in presets plus discovered `.itermcolors`/TOML/YAML schemes scoped exclusively to the focused window (`window_theme_target`).
  - `:window theme browse [dir]` / `:window browse [dir]` and `:window theme import [file|dir|glob]` open the interactive File & `.itermcolors` Browser scoped to the active window.
- **Per-Window Individual Theme Element Color Overrides (`src/wm/chrome_style.rs`, `src/ui/theme.rs`, `src/ui/contrast.rs`, `src/ui/chrome.rs`, `src/ui/status_bar.rs`, `src/ui/cursor_cmd.rs`, `src/wm/session.rs`)**:
  - Added per-window element color overrides (`:window <element> <color|reset>` and two-word `:window <elem> color <color>`, or `:window <element>` to open that element's interactive swatch picker) for:
    - `font-color` (`fg`, `font`, `text`) — terminal canvas & floating prompt default text color
    - `cursor-color` (`cursor`, `caret`) — per-window software cursor color
    - `frame-color` (`border-color`, `frame`) & `inactive-border` (`inactive-frame`) — active/inactive window border colors
    - `controls-color` (`controls`, `badges-color`) — window control badges (`[_][□][X]`, `◢`, `[▲][▼]`)
    - `title-color` (`title`) — window & prompt title bar text color
    - `status-color` (`status`, `oia-bg`) & `badge-color` (`status-badge`, `oia-badge`) — 3270-OIA status bar and badge colors
    - `bg` (`background`), `prompt-bg` (`cmd-bg`), `prompt-color` (`prefix-color`), `crosshair-color`, and `shadow-color`
  - Persists per-window `colors` overrides in saved session TOML files (`SavedPaneState.colors`) alongside `theme`, `outline`, and `bold`.
  - Added full `<Tab>` completion for `:window`, `:win`, `:pane-style`, and `:theme window ` in `src/pane/completion.rs`, plus top `"Window"` menu bar items (`Window Theme Browser...`, `Customize Window Colors...`).

## [v2.4.0] - 2026-10-29

### Added
- **Per-Window Themes, Outlines & Bold Borders (`src/wm/chrome_style.rs`, `src/wm/window_style.rs`, `src/ui/mod.rs`)**:
  - `:window theme|outline|bold|reset|show|global-bold` (aliases `:win`, `:pane-style`, `:theme window <name>`, `:outline pane <style>`) give each window its own palette, outline (`double`, `single`/`thin`, `rounded`, `thick`, `dotted`, `dashed`, …) and bold border.
  - `:outline bold [on|off]` and config `window_outline_bold`; `thin`/`light` outline aliases.
  - Per-window styles persist in saved sessions (`theme`, `outline`, `bold` pane keys; backward compatible). Theme preset labels (e.g. `IBM-3278-GRN`) now re-resolve by name.
- **Clearer Window Controls (`src/ui/glyphs.rs`, `src/ui/chrome.rs`)**: `[_]` minimize, `[□]` maximize (CP437 `[↑]`, ASCII `[+]`), red bold `[X]` close.

### Fixed
- **Fuzz-Torture Grid Underflow (`src/vt/mod.rs`)**: 16-way splits yielded 1-row panes; `vt100-ctt` `Grid::col_wrap` underflowed on soft-wrap. VT grids are now clamped to `>= 2x2` (`MIN_GRID_DIM`).

## [v2.3.0] - 2026-10-29

### Added
- **Session Creation, Naming/Renaming, Persistent Ordering & CLI Switches (`src/wm/session_manager.rs`, `src/wm/drawer.rs`, `src/colon_command/parse.rs`, `src/main.rs`)**:
  - Added `:session new [name]` / `:new-session [name]` to save the outgoing session and start a new 1-pane workspace session (auto-naming `session-2`, `session-3`, ... when `[name]` is omitted).
  - Added `:session blank [name]` / `:session clean [name]` to start a clean 1-pane blank session without restoring prior multi-pane layout state.
  - Added `:session rename [old_name] <new_name>` / `:rename-session <new_name>`, `:session switch <name>` / `:session open <name>`, and `:session delete <name>`.
  - Added persistent session ordering (`session-order.json`) with `:session move [name] <up|down|top|bottom|1..N>` (`:session up|down|top|bottom`), `:session reorder <s1> <s2> ...`, `:session swap <a> <b>`, and `<F7>` Slide-Out Drawer hotkeys (`N` for new session; `Shift+Up` / `Alt+Up` / `K` and `Shift+Down` / `Alt+Down` / `J` to move selected sessions up/down).
  - Added CLI subcommands and switches `bilterm new [SESSION]`, `bilterm -n, --new-session [SESSION]`, `bilterm blank [SESSION]`, and `bilterm -B, --blank, --blank-session, --clean`.

### Fixed
- **Software Cursor Blinking (`src/ui/cursor.rs`, `src/ui/cursor_cmd.rs`, `src/wm/mod.rs`, `src/input/mod.rs`, `src/ui/mod.rs`)**:
  - Implemented software cursor blink phase tracking (`cursor_blink_hidden`, `tick_cursor_blink`, `reset_cursor_blink`) at 500ms (`blink`) and 250ms (`rapid`) intervals across `FloatingCommandPrompt`, `RawPtyPassthrough`, and `CopyMode`, resetting the cursor to solid-visible on any keypress.
- **Mouse Text Selection Alignment in Normal & Scaled Windows (`src/pane/mod.rs`, `src/wm/mod.rs`, `src/wm/z_stack.rs`, `src/ui/typography.rs`, `src/ui/renderer.rs`, `src/ui/gui_font/linux_x11.rs`)**:
  - Unified Copy-Mode floating-prompt dodge inside `CompositePane::prompt_rect` so rendering and mouse hit-testing always match.
  - Accounted for `show_top_menubar` (`top_off`) and `show_dos_fkey_bar` (`bot_off`) in `WindowManager::resize_all` and `current_workspace_area`.
  - Added `tui_cell_grid_mode`, `mouse_pixel_hint`, and `WindowManager::translate_pane_mouse_event` for accurate scaled-pane mouse selection in both TUI and X11 GUI modes.
- **Borland Top Menu Bar Alignment, Pull-Down Menus & Clickable Help (`src/ui/modals.rs`, `src/input/mouse.rs`, `src/input/mouse_wm.rs`, `src/input/modal.rs`)**:
  - Replaced hardcoded top menu bar column ranges with exact title-width helpers (`menubar_category_at_col`, `menubar_category_x_offset`, `menubar_dropdown_rect`, `menubar_item_command`).
  - Wired mouse hover and left-click across all top menu bar categories (including `" Help "` at category 6), pull-down menu items, `<F1>` Help modal rows, and `<Ctrl+P>` Command Palette rows.

## [v2.2.0] - 2026-10-29

### Added
- **Interactive Text File & Theme Directory Browser (`src/ui/file_browser.rs`, `src/ui/theme_import.rs`, `src/wm/v2_runtime.rs`, `src/input/modal.rs`)**:
  - Added `:browse [dir]`, `:files [dir]`, `:filebrowser [dir]`, `:theme browse [dir]`, and argumentless `:theme import` to open an interactive Borland-styled File & Directory Browser in the `:mcp` floating/push-out window.
  - Supports parent/child directory navigation (`Enter`/`Right` into folders, `Backspace`/`Left`/`-` to `..`), live case-insensitive type-to-filter filename filtering, direct `.itermcolors`/`.toml`/`.yaml` theme import & preview on `Enter`, and scrollable text file preview.
  - Auto-initializes `~/.config/bilterm/config.toml` and `~/.config/bilterm/themes/` on startup and exposes `:theme config` to inspect active configuration paths.
- **Smart `:theme import <file|dir|glob>` Subdirectory & Glob Resolution + `<Tab>` Path Completion (`src/ui/file_browser.rs`, `src/pane/completion.rs`)**:
  - Updated `:theme import <dir>` to automatically scan nested `schemes/`, `themes/`, `iterm2/`, `alacritty/`, `kitty/`, and `wezterm/` subdirectories (such as `iterm2colors/schemes/*.itermcolors`), expand `~/` and `*` wildcard globs, register all discovered schemes into the runtime catalog, apply the first imported theme immediately, and open the interactive browser when multiple themes are imported.
  - Added filesystem directory & theme file `<Tab>` completion for `:theme import <Tab>`, `:theme browse <Tab>`, `:browse <Tab>`, and `:files <Tab>`.
- **Full Cursor Customization Engine (`src/ui/cursor.rs`, `src/ui/cursor_cmd.rs`, `src/config/mod.rs`, `src/colon_command/parse_visual.rs`, `src/colon_command/execute_wm.rs`)**:
  - Added `:cursor` (and `:cursor list`) interactive Cursor Style, Blink & Color Selector popup with 1-click/Enter presets.
  - Added cursor shapes (`block` `█`, `hollow` `▯`, `underline`/`underscore` `_`, `bar`/`beam` `▏`, and `custom <char>` e.g. `:cursor custom ◆` or `:cursor custom ❯`), blink modes (`blink` 500ms, `solid`/`steady`, `rapid` 250ms, `auto`), custom colors (named `green`, `amber`, `cyan`, `yellow`, `white`, `red`, `magenta`, `blue`, `orange`, `pink`, `theme`, or `#RRGGBB` hex), compound commands (`:cursor hollow blink amber`, `:cursor custom ◆ solid #00ff66`, `:cursor reset`), and `config.toml` fields (`cursor_style`, `cursor_blink`, `cursor_char`, `cursor_color`).

## [v2.1.2] - 2026-10-28

### Added
- **WCAG 2.1 Highlighted Text & Agent Output Legibility Engine (`src/ui/contrast.rs`, `src/ui/mod.rs`, `src/ui/cursor.rs`)**:
  - Added WCAG 2.1 relative luminance and contrast ratio enforcement (`>= 5.2:1` on highlighted/inverse cells and `>= 4.5:1` on standard text), hue-preserving foreground contrast boosting across the exact `0.185` equal-contrast luminance crossover, per-theme 16-color ANSI RGB tables, and `>= 4.8:1` cross-hair cursor contrast preservation.
- **CLI/TUI Agent Marker Vector, Bitmap & Xft Fallback Rendering (`src/ui/gui_font/geometric.rs`, `src/ui/bitmap_font.rs`, `src/ui/gui_font/linux_x11.rs`)**:
  - Added geometric vector rasterization, 5×7 bitmap glyph definitions, and `XftCharExists` symbol-font fallback for 56 CLI/TUI agent markers including Claude Code chevrons (`❯` `U+276F`, `❮` `U+276E`), tool/tree markers (`⏺` `U+23FA`, `⎿` `U+23BF`), thinking spinners (`✢`..`✽`), check/cross marks (`✓`, `✔`, `✗`, `✘`), bullets/diamonds (`●`, `○`, `◆`, `◇`, `•`), and arrows (`→`, `←`, `↑`, `↓`, `↳`, `↪`).

### Fixed
- **TUI Variation Selectors, Split Multi-Byte UTF-8 Chunks & TrueColor SGR Sub-Parameters (`src/ui/mod.rs`, `src/vt/mod.rs`, `src/vt/scan.rs`)**:
  - Updated `is_safe_terminal_cluster` and `render_output_canvas` so 1-column cells containing `U+FE0E`/`U+FE0F` variation selectors are preserved without overflowing into adjacent columns.
  - Added `utf8_carry` trailing incomplete UTF-8 reassembly (`split_incomplete_utf8_tail`) in `VtParser::process` and fixed `apply_extended_sgr` / `normalize_extended_sgr_for_vt100` to skip `38;2;R;G;B`, `48;2;R;G;B`, `38;5;N`, and `48;5;N` color parameters.
- **Bounded Non-Blocking System Clipboard I/O (`src/clipboard.rs`)**:
  - Isolated automated integration test binaries (`is_automated_test_process`) to the in-process clipboard and added `--type text/plain` + bounded 120ms/200ms timeouts (`wait_child_bounded` / `run_read_command_bounded`) for `wl-copy`/`wl-paste`/`xclip`/`xsel`.

## [v2.1.1] - 2026-10-28

### Added
- **Multi-Profile Layout Manager & Automatic Layout Saving (`src/wm/layout_profile.rs`, `src/config.rs`, `src/colon_command/parse_visual.rs`, `tests/layout_profiles_and_autosave.rs`)**:
  - Added multi-profile pane/window layout management supporting built-in templates (`default`, `single`, `dual-v`, `dual-h`, `main-side`, `quad`, `cascade`) and custom user-saved `.toml` profiles (`:profile save [name]`, `:layout save [name]`).
  - Enabled automatic layout saving by default (`layout_autosave = true`) across pane/window mutations (`split_focused`, `remove_pane`, `toggle_layout_mode`, `toggle_zoom`, `move_focused_pane_or_window`, `resize_focused_pane_or_window`, `reset_window_geometries`) with runtime toggle via `:layout autosave [on|off|toggle]` / `:autosave`.
  - Added active default profile selection (`:profile default <name>`, `:layout default <name>`) with startup auto-restoration and dynamic profile switching (`:profile switch <name>`, `:profile next`, `:profile prev`, `:profile list`).
- **Interactive `.itermcolors` Discovery & Browser (`src/ui/theme_import.rs`, `src/colon_command/parse_visual.rs`, `src/wm/v2_runtime.rs`, `src/mcp_console/mod.rs`)**:
  - Added `:itermcolors` / `:iterm2colors` commands and enhanced `:theme list` / `:theme import <file.itermcolors|dir>` to discover `.itermcolors`/`.toml`/`.yaml` schemes across candidate directories (including filenames with spaces), display them in the interactive theme browser pop-up, and apply them via `Enter`/click or `:theme <name_or_path.itermcolors>`.
- **Direct OS Clipboard Paste in `INPUT: RAW PTY` & `herdr` (`src/action.rs`, `src/input/keymap.rs`, `src/input/mod.rs`, `src/colon_command/parse.rs`, `src/colon_command/execute.rs`)**:
  - Added `Action::PasteClipboard` bound to `Ctrl+Shift+V`, `Shift+Insert`, Leader `Ctrl+X p` / `Ctrl+X v` / `Ctrl+X ]`, and `:paste` / `:p`, reading the OS clipboard via `src/clipboard.rs` and injecting directly into the active PTY even in `INPUT: RAW PTY` (`RawPtyPassthrough`) and inside `herdr`.

### Fixed
- **`nucleo-matcher` Panic on `iterm2colors` / Mixed-Case & Unicode Queries (`src/wm/session.rs`, `src/pane/fuzzy_history.rs`, `tests/itermcolors_and_paste_fixes.rs`)**:
  - Fixed `nucleo-matcher-0.3.1/src/fuzzy_optimal.rs:37` (`should have been caught by prefilter`) panic in `WindowManager::filtered_palette_items` and `FuzzyHistorySearchState::recompute` by normalizing queries to lowercase, using `Pattern::parse(&q_lower, CaseMatching::Ignore, Normalization::Smart)`, and guarding with `catch_unwind` + a deterministic subsequence fallback scorer.
- **Bracketed Paste (`?2004h`) Multi-Line Modal Bypass & Compound DECSET Parsing (`src/input/mod.rs`, `src/vt/scan.rs`, `tests/itermcolors_and_paste_fixes.rs`)**:
  - Updated `handle_paste_event` so multi-line pastes in `INPUT: RAW PTY` bypass the confirmation modal whenever bracketed paste (`?2004h`) is enabled, wrapping the sanitized payload cleanly in `\x1b[200~...\x1b[201~`.
  - Updated `VtParser::scan_csi_sequence` to parse compound semicolon-separated DECSET/DECRST private mode sequences (e.g., `\x1b[?1049;2004h`).

## [v2.1.0] - 2026-10-28

### Added
- **Live Background OS Process Daemonization for `:detach` / `bilterm attach` (`DAEM-03`, `DAEM-04`, `src/daemon/process.rs`, `src/daemon/mod.rs`, `src/api/rpc_handlers.rs`, `src/main.rs`, `tests/live_daemon_detach_attach.rs`)**:
  - Added per-session `0700`/`0600` Unix socket lifecycle (`session_daemon_socket_path_in`, `probe_or_cleanup_stale_socket` unlinking stale sockets only on `ConnectionRefused`/`NotFound`), `spawn_background_daemon_for_session` (`process_group(0)` detached `bilterm --daemon --session <name>`), `list_active_daemon_sessions`, and `bilterm ls` / `bilterm sessions` CLI discovery.
  - Added `"session.save"` and `"session.restore"` JSON-RPC 2.0 handlers and auto-restoration of `--session <name>` on `--daemon` / `--mcp` startup.
- **Interactive Mouse & Keyboard Navigation + Live Telemetry in `:mcp` Console Window (`MCP-03`, `MCP-04`, `src/mcp_console/mod.rs`, `src/ui/mcp_ui.rs`, `src/wm/v2_runtime.rs`, `src/input/modal.rs`, `src/input/mouse_wm.rs`, `tests/mcp_interactive_navigation.rs`)**:
  - Added `McpRowAction` (`FocusPane(PaneId)`, `SessionNode(String)`, `ApplyTheme(String)`, `None`), `infer_row_action`, `select_next_row`, `select_prev_row`, `select_row_at`, and highlighted `► ` row selection cursor inside `:mcp status`, `:mcp tree`, `:session tree`, and `:theme list`.
  - Pressing `Enter` or left-clicking any row in the `:mcp` floating/push-out window focuses and raises the selected pane, attaches/switches to the selected session node, or live-applies the selected theme preset; added `r` (refresh live telemetry), `f` (freeze/thaw session node), `n` (branch child session), `m` (Float↔Push), and `d` (cycle dock edge).

## [v2.0.0] - 2026-10-27

### Added
- **TRON-Inspired Master Control Program (`MCP`) Root Console & Floating/Push-Out Window (`MCP-01..02`, `src/mcp_console/mod.rs`, `src/wm/v2_runtime.rs`, `src/wm/drawer.rs`, `src/ui/mod.rs`)**:
  - Added `:mcp` (`:mcp status`, `:mcp tree`, `:mcp float`, `:mcp push [top|bottom|left|right]`, `:mcp attach <node>`, `:mcp spawn <parent/child>`, `:mcp graft <src> <dst>`, `:mcp detach-subtree <node>`, `:mcp broadcast <node> <cmd>`, `:mcp freeze <node>`, `:mcp thaw <node>`, `:mcp derez <node> --confirm`, `:mcp checkpoint`, `:mcp shutdown --confirm`).
  - Renders `:mcp status`, `:mcp tree`, `:session tree`, and `:theme list` in a dedicated Borland/TRON console window that switches between **Floating Overlay (`Overlay`)** and **Push-Out (`Push`, shrinking pane geometry on `Top`, `Bottom`, `Left`, or `Right`)** via `:mcp float` / `:mcp push [edge]`, keyboard (`m` = toggle Float↔Push, `d` = cycle edge, `Up`/`Down`/`PgUp`/`PgDn` = scroll, `Esc`/`q` = close), or clickable header badges (`[FLOAT]`, `[PUSH:EDGE]`, `[EDGE]`, `[×]`).
- **Full Multi-Pane Window Layout Detach & Seamless Re-Attach (`DAEM-01..02`, `PERS-01..02`, `src/wm/session.rs`, `src/wm/z_stack.rs`, `src/wm/v2_runtime.rs`, `src/main.rs`)**:
  - `Ctrl+X D`, `:detach`, and Exit Guard `[d] Detach` persist the complete multi-pane workspace (`SplitTree` ratios, `ZStack` order + custom `FloatingWindowGeometry` positions/sizes/minimized state, `layout_mode`, `zoomed_pane`, and per-pane `cwd`, `title`, prompt anchor/height/width/offset/input, history, font scale, scroll mode, read-only state, and visible screen lines) to `<session_dir>/<session>.toml` (`detached = true`) alongside an atomic `WorkspaceJournal` (`0600`) checkpoint.
  - Added `bilterm attach [session]`, `bilterm -a [session]`, `:attach [session]`, and automatic detached-session layout restoration on `bilterm` startup.
- **Root Shell Exit Guard & Remain-on-Exit Pane Protection (`SAFE-01..02`, `src/pane/exit_guard.rs`, `src/ui/exit_guard_ui.rs`)**:
  - Intercepts `exit`, `logout`, `Ctrl+D`, `:quit`, and root PTY exits on the final pane with a Borland modal (`[r] Respawn Shell`, `[d] Detach Session`, `[q] Quit Client`, `[x] Kill Session`, `[Esc] Cancel`), configurable via `:exit-guard [guard|respawn|detach|off]` and `:respawn-pane`.
- **Hierarchical `SessionTree` & Crash-Safe `WorkspaceJournal` (`TREE-01..02`, `PERS-01..02`, `src/wm/session_tree.rs`, `src/wm/journal.rs`, `src/daemon/mod.rs`)**:
  - Parent/child session hierarchy (`root -> project -> agent-worker`) supporting `:session branch`, `:session graft`, `:session detach-subtree`, `:session tree`, and `:session checkpoint`.
- **Universal Open Color Scheme & Theme Typography Engine (`THM-01..02`, `src/ui/theme_import.rs`, `src/ui/theme.rs`)**:
  - Added 22 built-in presets (`Dracula`, `GruvboxDark`, `GruvboxLight`, `Nord`, `CatppuccinMocha`, `CatppuccinLatte`, `TokyoNight`, `TokyoNightStorm`, `KanagawaWave`, `RosePine`, `EverforestDark`, `OneDarkPro`, `MonokaiPro`, `Nightfox`, `AyuMirage`, `tron-legacy`) plus `:theme import <path>` (`.itermcolors`, Alacritty/WezTerm/Foot/Windows Terminal/Base16/Bilterm TOML) and `:theme export [file.toml]`.
- **Mainframe Block/Page-Hold (`MORE...`) & Smooth Kinetic Scroller (`SCRL-01..02`, `src/pane/mod.rs`, `src/ui/oia.rs`)**:
  - Added `PaneScrollMode` (`Smooth`, `BlockPage`, `Instant`) with `:scroll [smooth|page|instant|toggle|next|prev]`, `:more`, and `PF8`/`PA2`/`Space` page advance.
- **Comprehensive `<F1>` / `:help` Reference, Command Palette & `<Tab>` Completion (`src/ui/help_catalog.rs`, `src/ui/modals.rs`, `src/pane/completion.rs`)**:
  - Expanded `<F1>` / `:help`, `Ctrl+P` / `:palette`, and `<Tab>` completion to document and complete every `:colon` command and `:mcp` directive.
- **Compounded Lessons Learned & Agent Autonomy Guides (`docs/LESSONS_LEARNED_COMPOUNDED.md`, `docs/AGENT_AUTONOMY_AND_PERMISSIONS.md`)**:
  - Synthesized 15 engineering invariants (`INV-01..15`) and cross-CLI zero-prompt autonomy configurations.

### Fixed
- **3270-OIA Status Bar Mouse Click Isolation (`src/input/mouse.rs`, `src/input/tests.rs`)**:
  - Clicks and drags on the bottom OIA status bar row (`status_rect`) are strictly isolated from `OutputCanvas` copy/selection and act exclusively as interactive status bar controls (`4B:001` block jump, `HOLDING`/`MORE...` page advance, `READY` / `INPUT: CMD BOX` mode cycle, `SCRL` mode cycle, `FONT` reset, `LOCK` toggle, and `v2.0.0` version badge toggle).

## [v1.12.0] - 2026-10-26

### Added
- **Native Linux/Unix X11 + Xft/Fontconfig Desktop GUI Window (`src/ui/gui_font/linux_x11.rs`, `src/ui/gui_font/mod.rs`, `src/ui/gui_window.rs`)**:
  - Added runtime `dlopen`-loaded `libX11`, `libXft`, and `libfontconfig` native desktop GUI backend for `bilterm --gui` (`-G`) on Linux/Unix with zero hard build-time C library dependencies.
  - Supports anti-aliased TrueType/OpenType monospace font rendering (`XftFontOpenName` / `XftDrawStringUtf8`), custom `.ttf`/`.otf` registration (`FcConfigAppFontAddFile` / `FcConfigAppFontAddDir`), crisp geometric box-drawing/Braille/Sextant rasterization, full keyboard/mouse/wheel event routing, and live window resize (`ConfigureNotify`).
- **Independent Per-Pane Font Scaling & Inverse PTY/VT Screen Resizing (`src/ui/typography.rs`, `src/ui/renderer.rs`, `src/wm/mod.rs`, `src/input/keymap.rs`)**:
  - `Ctrl++` / `Ctrl+=`, `Ctrl+-` / `Ctrl+_`, `Ctrl+0`, and `Ctrl+Wheel` now scale each pane's font independently (`PaneFontOptions::scale_pct`), including when focused on interactive `RawPtyPassthrough` / `DECSET 1049` TUI apps (`nmon`, `htop`, `vim`) or after a `Ctrl+X`/`Ctrl+B` leader prefix.
  - Each pane's PTY (`SIGWINCH`) and `VtParser` viewport `(rows, cols)` dynamically scales inversely to its font scale (`pane_scaled_inner_rect`), and `GuiWorkspaceRenderer` + `X11GuiCanvas` / `Win32GuiCanvas` render each pane at its own scaled cell dimensions and cached TrueType point size (`GuiGlyphRun::font_size_pt`).
- **All-Border & All-Corner Multi-Pane Frame Mouse Resizing (`src/input/mouse.rs`, `src/wm/split_tree.rs`, `src/wm/z_stack.rs`)**:
  - Added `WindowResizeEdge::TopLeft` and `TopRight` and enabled dragging all 4 borders (`Top`, `Bottom`, `Left`, `Right`) and all 4 corners across both `Tiled` and `Stacked` multi-pane layouts.
  - Added `SplitTree::set_split_ratio_for_border` and outer-border delta mapping so dragging top borders in `Tiled` mode resizes the horizontal divider instead of swapping panes, and dragging outer borders or corners resizes the corresponding split without collapsing sibling axes.
- **Extended CLI Flags, 10-Chapter User Guide, SVG Screen Renders & 5 Starter Packs (`src/main.rs`, `docs/user-guide/`, `starter-packs/`, `tests/full_suite_battle_and_perf.rs`)**:
  - Added `--gui-font`, `--gui-font-size`, `--gui-font-file`, `-T`/`--theme`, and `bilterm run <PLAYBOOK.toml>` CLI aliases in `src/main.rs`.
  - Added Chapters 08 (`08-extended-cli-and-gui-examples.md`), 09 (`09-use-cases-and-workflows.md`), and 10 (`10-security-and-best-practices.md`) plus two new SVG workspace screen renders (`screenshot-per-pane-scaling.svg` and `screenshot-multi-agent-swarm.svg`) and 5 ready-to-run starter packs (`starter-packs/01..05`).

### Fixed
- **Small-Canvas Floating Prompt Clamp Panic (`src/pane/prompt_editor.rs`)**:
  - Guarded `FloatingCommandPrompt::effective_height` with `.clamp(3, canvas_height.max(3)).min(canvas_height)` so panes shrunk below 3 canvas rows never panic in `core::cmp::Ord::clamp`.

## [v1.11.1] - 2026-10-26

### Fixed
- **Non-Blocking Windows ConPTY Session Reaper (`src/pty/mod.rs`)**:
  - Updated `PtySession::drop` to close and drain `output_rx` immediately and offload `writer`, `child.kill()`/`child.wait()`, and `master` handle teardown to a background `bilterm-pty-reaper` thread so Windows ConPTY pipe closures never deadlock the UI or test runner thread.
- **Windows `~` Home Directory Tab Completion Fallback (`src/pane/completion.rs`)**:
  - Added `USERPROFILE` fallback when `HOME` is unset on Windows in `complete_filesystem_path` so `cd ~<Tab>` and `~/...` path completions work natively across Windows shells.
- **Windows Integration Test Suite Parity (`tests/pty_lifecycle.rs`, `tests/terminal_torture_and_stress.rs`, `tests/v110_v120_v130_automation_api_mcp_playbooks.rs`)**:
  - Updated `pty_lifecycle` on Windows to spawn `cmd.exe`, submit `\r`-terminated commands, and flush DSR query responses back to the ConPTY master.
  - Updated `terminal_torture_and_stress` environment variable tab completion check to account for Windows `${PATHEXT}` alongside `${PATH}`.
  - Switched playbook `.ppm` export path interpolation in `v110_v120_v130_automation_api_mcp_playbooks` to a single-quoted TOML literal string (`path = '{}'`) so Windows `\` path separators are not misinterpreted as `\U` Unicode escapes.

## [v1.11.0] - 2026-10-25

### Added
- **Standalone Native OS GUI Window & 1:1 HiDPI ClearType TrueType/OpenType Font Engine (`GPU-02`, `FONT-02`, `src/ui/gui_window.rs`, `src/ui/gui_font/`, `src/ui/bitmap_font.rs`, `src/pane/typography.rs`, `src/main.rs`)**:
  - **Native Desktop Window (`bilterm --gui` / `-G`)**: Drives `App` + `GuiWorkspaceRenderer` + `GuiFrameSurface` in a native Win32 (`user32.dll` + `gdi32.dll`) desktop window with 1:1 `CreateDIBSection` + `BitBlt`, `SetProcessDpiAwarenessContext` (`DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2`), full keyboard (`WM_KEYDOWN` / `WM_SYSKEYDOWN` / `WM_CHAR`), mouse drag/click/scroll (`WM_LBUTTONDOWN`, `WM_MOUSEMOVE`, `WM_MOUSEWHEEL` + `Ctrl+Wheel` font zoom), and live pixel-to-cell window resizing (`WM_SIZE`).
  - **1:1 ClearType TrueType/OpenType Font Engine & Runtime `.ttf`/`.otf` Loader (`src/ui/gui_font/win32_gdi.rs`, `src/pane/typography.rs`)**: Probes and renders installed monospace fonts (`Cascadia Mono`, `Cascadia Code`, `Consolas`, `JetBrains Mono`, `Fira Code`, `Iosevka Term`, `IBM Plex Mono`, `Hack`, `IBM 3270`, `PxPlus IBM VGA8`, `Lucida Console`, `Courier New`) via `CreateFontW(CLEARTYPE_NATURAL_QUALITY)` and loads custom `.ttf`/`.otf`/`.ttc` font files on the fly via `--font-file <PATH>`, `-F/--font <FAMILY>`, `--font-size <PT>`, `:font add <path.ttf>`, `:font cycle`, and `~/.config/bilterm/fonts/`.
  - **Geometric Box-Drawing & IBM VGA 5×7 Bitmap Fallback (`src/ui/gui_font/geometric.rs`, `src/ui/bitmap_font.rs`)**: Draws edge-to-edge Borland double/single/rounded box borders (`U+2500..U+257F`), block elements (`U+2580..U+259F`), Braille (`U+2800..U+28FF`), and Sextant (`U+1FB00..U+1FB3B`) sub-cells with zero inter-cell gaps alongside a crisp 5×7 IBM VGA / CP437 bitmap glyph fallback for headless `.ppm` snapshots.
- **OS Desktop Launcher Integration & Non-TTY Auto-Relaunch (`src/launcher.rs`, `scripts/install.sh`, `scripts/install.ps1`)**:
  - Added `--desktop-file` flag and installer integration for freedesktop.org XDG `.desktop` entries (`~/.local/share/applications/bilterm.desktop`), macOS `.app` bundle `Info.plist`, and Windows Start Menu shortcuts (`Bilterm.lnk`), plus automatic terminal-emulator detection and relaunch when started from a desktop icon without an attached TTY.

### Fixed
- **Windows ConPTY 3270 Floating Prompt Command Submission (`src/pane/mod.rs`)**:
  - Normalized submitted floating prompt command line endings to `\r` (`0x0D`) on Windows (`#[cfg(windows)]`) so `powershell.exe` and `cmd.exe` inside Windows ConPTY execute commands immediately on `Enter`.
- **Linux Cross-Platform Parity & Per-Pane Font Size Isolation (`src/ui/gui_window.rs`, `src/ui/typography.rs`, `tests/vt_worker_and_snapshot_seam.rs`)**:
  - Scoped Windows-only mouse/event imports in `src/ui/gui_window.rs` and imported `WorkspaceFrameRenderer` under `#[cfg(not(windows))]`.
  - Preserved workspace-wide `config.font_size_pt` and `config.font_scale_pct` when running single-pane `:font` commands so per-pane font sizes/scales remain independent across split panes.

## [v1.10.2] - 2026-10-25

### Changed
- **Strict Acyclic Core Domain DAG (`error/secure_fs -> pty -> vt -> pane`, `src/pty/line_discipline.rs`, `src/vt/snapshot.rs`, `src/pane/typography.rs`, `tests/vt_worker_and_snapshot_seam.rs`)**:
  - Moved `Osc133Phase` into `src/pty/line_discipline.rs`, `LineSizeAttr` and `scan_dec_line_size_escapes` into `src/vt/snapshot.rs`, and `FontFamilyPreset`, `PaneFontOptions`, and `CanvasResolution` into `src/pane/typography.rs`, eliminating all upward `crate::ui` and `crate::config` imports from `pty`, `vt`, and `pane`.
  - Added automated CI layer DAG acyclicity tests (`core_domain_layers_pty_vt_pane_form_strict_acyclic_dag` and `ui_layer_never_imports_api_layer`).
- **`FloatingPromptState` Encapsulation & `ARCH-R04` Module Decompression (`src/pane/prompt_editor.rs`, `src/colon_command/parse_visual.rs`, `src/vt/scan_osc_dcs.rs`)**:
  - Restricted internal buffer/cursor fields on `FloatingPromptState` (`input`, `lines`, `cursor_row`, `cursor_col`, `cursor_char_idx`, `scroll_offset`, `h_scroll_offset`, `history_index`) to `pub(crate)` visibility and added read-only getters.
  - Split `src/colon_command/parse.rs` (`412` LOC) + `src/colon_command/parse_visual.rs` (`338` LOC) and `src/vt/scan.rs` (`352` LOC) + `src/vt/scan_osc_dcs.rs` (`378` LOC) so all `75` source files remain well below the `800`-line `ARCH-R04` ceiling.
- **Dirty-Driven Redraw, Cached `PixelCanvasBuffer` Rasterization & Single-Pass `ESC` Scanner (`src/app.rs`, `src/ui/canvas_raster.rs`, `src/vt/scan.rs`)**:
  - Updated `CompositePane::poll_pty_events`, `CompositePane::ingest_pty_events`, and `WindowManager::poll_all_ptys` to return `bool`, gating `App::run` terminal redraws on `self.needs_redraw`.
  - Added generation-keyed `Arc<PixelCanvasBuffer>` caching (`RASTER_CACHE`) in `render_graphical_canvas` so idle frames reuse rasterized pixel buffers without re-allocating RGBA framebuffers.
  - Replaced the 14 separate `text.match_indices(...)` passes in `VtParser::scan_control_sequences` with a single-pass `text.match_indices('\x1b')` dispatcher (with a fast `!bytes.contains(&0x1b)` early return).

## [v1.10.1] - 2026-10-25

### Security
- **Unified Automation File-Write Confinement & Atomic Private Exports (`SEC-R01`, `src/secure_fs.rs`, `src/wm/mod.rs`, `src/colon_command/execute_wm.rs`, `src/ui/hires_subcell.rs`, `src/api/rpc_handlers.rs`)**:
  - Added `WindowManager::apply_automation(action, confine)` and `AutomationControlPlane::apply_with_policy(action, policy)` so all JSON-RPC (`wm.command`, `canvas.command`), MCP, and confined Playbook actions route through a single policy gate.
  - Confined both `:canvas export <name>` and `:record start <name>` / `:record workspace <name>` under `SnapshotPolicy::Confined` to `snapshot_dir` via `secure_fs::validate_plain_file_name`, rejecting path traversal (`..`, `/`, `\`, NUL) and symlinks, and writing canvas exports atomically (`0600`) via `secure_fs::write_private_file`.
  - Added checked `u16::try_from` bounds validation for `size` and `scale_pct` in `workspace.fontsize` (`src/api/rpc_handlers.rs`).
- **Supply-Chain & Dependency Hardening (`Cargo.toml`, `Cargo.lock`, `docs/DEPENDENCY_AUDIT.md`)**:
  - Disabled unused `default = ["tui-term"]` feature on `vt100-ctt = { version = "0.17.1", default-features = false }`, pruning 13 unused transitive dependencies (including duplicate `ratatui 0.29.0`, unmaintained `paste 1.0.15` `RUSTSEC-2024-0436`, and `lru 0.12.5` `RUSTSEC-2026-0002`) for `0` CVEs across `247` lockfile crates.

### Fixed
- **Live `CanvasResolution` Wiring, Dynamic Canvas Export Dimensions & Cached `TIOCGWINSZ` Probing (`src/ui/canvas_raster.rs`, `src/ui/hires_subcell.rs`, `src/app.rs`)**:
  - Wired `scene.resolution.resolve_px_per_cell(canvas.width, canvas.height)` into `render_graphical_canvas` (capped at `4..=16 × 8..=32` px/cell for 60 FPS on-screen `HalfBlock`/`Octant` rendering while preserving full uncapped resolution on `:canvas export`).
  - Cached `ioctl(TIOCGWINSZ)` terminal pixel dimensions in `CACHED_TERMINAL_PIXELS` refreshed on `Event::Resize` (`refresh_terminal_pixel_size`), avoiding per-frame syscalls.
  - Updated `:canvas export` and `:canvas encode` to use the active pane's exact `self.vt.size()` dimensions instead of hardcoded `(80, 24)` and surfaced `wm.split_focused(...)` errors in the pane status bar.

### Changed
- **Module DAG Decoupling & `ARCH-R04` Ceiling Decompression (`src/api/rpc_handlers.rs`, `src/colon_command/execute_wm.rs`, `src/pane/tests.rs`, `src/wm/tests.rs`, `docs/ARCHITECTURE_REVIEW.md`, `docs/REFACTOR_LOG.md`)**:
  - Eliminated the `ui <-> api` circular dependency by moving `handle_rpc_canvas` and `handle_rpc_fontsize` into `src/api/rpc_handlers.rs`.
  - Split `src/colon_command/execute.rs` into `execute.rs` (`298` LOC) and `execute_wm.rs` (`505` LOC) and extracted unit tests into `src/pane/tests.rs` and `src/wm/tests.rs` so all source files remain comfortably under the `800`-line `ARCH-R04` ceiling.

## [v1.10.0] - 2026-10-25

### Added
- **High-Resolution Anti-Aliased Pixel/GPU Canvas & Adaptive SSH/GUI Graphics Engine (`CANV-02`, `SSH-GFX-01`, `CLI-GFX-01`, `src/ui/pixel_canvas.rs`, `src/pane/canvas_scene.rs`, `src/ui/renderer.rs`, `src/main.rs`)**:
  - **`PixelCanvasBuffer` Anti-Aliased RGBA Framebuffer (`CANV-02`)**: Renders `PaneCanvasScene` and `TektronixState` with Xiaolin Wu anti-aliased lines and cubic Bezier curves, signed-distance-field anti-aliased circles/discs, high-DPI plots with gridlines and gradient area fill, bilinear RGBA image resampling, smooth pixel-space radial focal zoom lens (`apply_focal_lens`), and direct `.ppm` / `.svg` export (`:canvas export <path.ppm|path.svg>`).
  - **Adaptive Pure-SSH & Native GUI Graphics Negotiation (`SSH-GFX-01`)**: `CanvasRenderBackend` (`Auto`, `Kitty`, `Sixel`, `ITerm2`, `HalfBlock`, `Braille`, `Sextant`, `Quadrant`) inspects `$TERM`, `$TERM_PROGRAM`, `$LC_TERMINAL`, `$KITTY_WINDOW_ID`, `$GHOSTTY_RESOURCES_DIR`, `$WEZTERM_EXECUTABLE`, and `$WT_SESSION`, encodes `Kitty APC G`, `DEC Sixel DCS q`, or `iTerm2 OSC 1337` streams with automatic `\x1bPtmux;\x1b...\x1b\\` DCS passthrough (`:canvas encode [kitty|sixel|iterm2]`), renders `1×2` 24-bit TrueColor `HalfBlock` (`▀`/`▄`) bitmaps (`:canvas hires` / `:canvas mode halfblock`) over any SSH session with `FloatingCommandPrompt` occlusion, and attaches full-resolution `GuiImageTexture` layers in `GuiWorkspaceRenderer`.
  - **Ultra-High-Resolution Presets (`1x`..`4K`), Hardware `TIOCGWINSZ` Probing & 2-Color TrueColor `Octant` Supersampling (`CANV-03`, `src/ui/hires_subcell.rs`)**: Added `CanvasResolution` (`Auto` querying OS `ioctl(TIOCGWINSZ)` `ws_xpixel × ws_ypixel` with `2x` Retina `16×32` px/cell `1280×768` default, `1x`, `2x`, `4x`, `720p`, `1080p`, `4k` `3840×2160`, and custom `<W>x<H>` via `:canvas res <mode>`) plus `CanvasSubcellMode::Octant` (`2×4` 8-subpixel per cell 2-color `fg`+`bg` 24-bit TrueColor partitioned supersampling, `4×` the spatial resolution of `HalfBlock`).
  - **Selectable Per-Pane & Per-Window Font Options (`FONT-02`, `src/ui/typography.rs`)**: Added `FontFamilyPreset` (`Ibm3270`, `BorlandDosVga`, `Tektronix4014`, `JetBrainsMono`, `FiraCode`, `IosevkaTerm`, `CascadiaCode`, `Hack`, `Custom`) and `PaneFontOptions` per `CompositePane` (`:font <family|size|scale|bold|italic|double|pane <id> ...|all ...|reset|list>`), emitting per-pane font metadata in `WorkspaceFrameSnapshot` and rendering per-pane `bold`, `italic`, and `2×1` `double_width` character expansion in TUI mode.
  - **`bilterm plot` CLI Subcommand (`CLI-GFX-01`)**: Plot `line`, `bar`, `scatter`, `candlestick`, `heatmap`, or `hires` demo scenes directly from the CLI or SSH shell (`bilterm plot line 10,25,18,42 -o chart.svg` or `-b kitty|sixel|iterm2|halfblock`).

## [v1.9.1] - 2026-10-24

### Fixed
- **WSL & Linux 3270 Command Prompt Password Input Lock (`src/pane/mod.rs`, `src/pane/modes.rs`, `src/pty/line_discipline.rs`, `src/vt/mod.rs`, `src/secure_fs.rs`)**:
  - Reset `force_command_prompt = false` in `CompositePane::submit_command` so cycling terminal modes (`F4` / `Alt+E` / `Alt+T` / `Alt+B` / `Alt+S`) never prevents subsequent `sudo` / `ssh` password prompts from auto-hiding the 3270 command prompt and routing keystrokes to `RawPtyPassthrough`.
  - Transitioned `VtParser::record_command_submission` immediately to `Osc133Phase::CommandExecuted` so the 16ms `refresh_line_discipline` tick does not clear `running_command` while `OSC 133;A` (`PromptStart`) is still active before `PS0` (`\e]133;C\a`).
  - Updated `LineDisciplineState::is_password_prompt` and `inspect_pty_fd` to recognize non-canonical `!ECHO && !ICANON` password prompts (`sudo 1.9.15+` with `use_pty`, `sudo-rs`, and subshells) and added a zero-allocation `cur_c == 0` fast path to `canvas_cursor_line_looks_like_password_prompt`.
  - Allowed symlinked parent `XDG_RUNTIME_DIR` (`/run/user/1000 -> /mnt/wslg/runtime-dir`) on WSL2 in `private_dir_in` while preserving `O_NOFOLLOW` / `symlink_metadata` validation on target runtime directories.
- **Windows PowerShell Build, Clippy & ConPTY Test Suite (`src/api/server.rs`, `src/app.rs`, `src/pty/mod.rs`, `src/pane/history_store.rs`, `tests/full_suite_battle_and_perf.rs`)**:
  - Eliminated non-Unix unused-import and unused-variable warnings under `cargo clippy --all-targets -- -D warnings`.
  - Fixed `App::new` to propagate `pane.is_headless()` so headless tests do not spawn a live `powershell.exe` ConPTY inside `QuickTerminal`, ordered `PtySession::writer` before `master` for clean ConPTY teardown, and kept headless `HistoryStore` instances disabled in `apply_settings` unless a custom `dir` is configured.

## [v1.9.0] - 2026-10-24

### Added
- **Interactive Mouse & Keyboard Window/Pane Moving, Resizing, Minimize & Maximize (`src/wm/z_stack.rs`, `src/wm/split_tree.rs`, `src/input/mouse.rs`, `src/ui/chrome.rs`)**:
  - **Z-Stack & Tiled Window Moving & Resizing**: Drag any window's top title bar (`╔═╗`) to move it freely across the workspace (or swap panes in Tiled mode; `Alt+Drag` pops a tiled pane into Z-Stack mode). Drag any window border or lower-right `◢` corner resize handle to resize windows in Z-Stack mode or adjust split ratios in Tiled mode.
  - **Keyboard & `:colon` Geometry Commands**: Added `Alt+Shift+Arrows` (`<Leader> M`) and `:move <left|right|up|down|x y> [n]` (`Action::WindowMove`), `Ctrl+Alt+Arrows` (`<Leader> <`/`>`/`+`/`-`) and `:resize <left|right|up|down|w h> [n]` (`Action::WindowResize`), and `:cascade` / `:equalize` (`<Leader> =`, `Action::WindowResetGeometry`).
  - **Resizable Modals (`F1` Help, `F9` Inspector, `Ctrl+P` Palette, `F10` Quake) + Title-Bar `[_][↕][▪]` Controls**: Added `[_]` Minimize (`minimize_badge`) alongside `[↕]` Maximize/Zoom and `[▪]` Close on Borland window frames. Help, Inspector, and Command Palette modals can be moved by dragging their title bar, resized via their lower-right `◢` corner or borders, maximized/restored via `[↕]`, and closed via `[_]`/`[▪]`.
- **Conventional Unix/Linux Short & Long CLI Switches (`src/main.rs`, `docs/bilterm.1`)**:
  - Added full short and long flag parity (`-f <VAL>`, `--flag <VAL>`, `-f=<VAL>`, `--flag=<VAL>`): `-v`/`-V`/`--version`, `-h`/`--help`, `-m`/`--mcp`, `-d`/`--headless`/`--daemon`, `-l`/`--listen`, `-r`/`--allow-remote`, `-t`/`--token-file`, `-S`/`--snapshot-dir`, `-p`/`--playbook`, `-g`/`--gui-dump`, `-s`/`--session`, `-c`/`--config`, `-C`/`--completions`, and `-M`/`--man`.
- **Cross-Platform Developer Setup & Plain Binary Installer Scripts (`scripts/setup.{sh,ps1}`, `scripts/install.{sh,ps1}`)**:
  - Added `scripts/setup.sh` (Linux/macOS) and `scripts/setup.ps1` (Windows PowerShell) to check/install system C compilers, `rustup`, Rust `1.90`, `rustfmt`, `clippy`, and optional dev tools (`cargo-nextest`, `cargo-insta`, `cargo-llvm-cov`).
  - Added `scripts/install.sh` and `scripts/install.ps1` supporting `--local` (`~/.local/bin`), `--cargo` (`~/.cargo/bin`), `--global` (`/usr/local/bin`), `--prefix <DIR>`, `--binary-only` (GitHub Release download), `--from-source`, `--dry-run`, and `--uninstall`.
- **Text-Mode Font Scaling & Sub-Pixel Graphical Canvas Lens for `:focalzoom` (`src/ui/typography.rs`, `src/ui/cursor.rs`, `src/ui/canvas_raster.rs`)**:
  - `:focalzoom` (`Alt+Shift+O`) now scales `font_scale_pct` (`125%..=300%`) and emits host terminal font-scaling sequences in text mode without inserting blank spaces between characters, while applying a smooth sub-pixel radial lens (`SubcellFocalLens`) to Tektronix 4014 vectors and `PaneCanvasScene` graphics.

### Fixed
- **Interactive `:tek` / `:canvas` Immediate Rendering & Terminal Text Passthrough (`src/vt/tektronix.rs`, `src/ui/canvas_raster.rs`, `src/pane/mod.rs`)**:
  - Separated `TektronixState::stream_capture` (only enabled by in-band `DECSET ?38h` `\x1b[?38h` PTY escape streams) from `active` so interactive `:tek demo` never swallows subsequent VT100 shell output into Tektronix labels, preserved non-empty terminal text cells during `SubcellBuffer::flush_to_ratatui`, and auto-dismissed the demo wireframe when the next shell command is submitted.

## [v1.8.0] - 2026-10-24

### Added
- **Tektronix 4010/4014 Vector Storage-Tube Emulation & Modern Graphical Canvas (`TEK-01`, `CANV-01`, `src/vt/tektronix.rs`, `src/pane/canvas_scene.rs`, `src/ui/canvas_raster.rs`)**:
  - **Tektronix 4010/4014 Vector State Machine (`TEK-01`)**: Decodes `\x1b[?38h` / `\x1b[?38l` / `:canvas tek [on|off|erase]` / `:tek`, 10-bit (`1024×780` scaled to `4096×3120`) and 12-bit (`4096×3120`) vector coordinates, `GS` (`0x1D`) dark-move & bright-vector drawing, `FS` (`0x1C`) point plot, `RS` (`0x1E`) 8-direction incremental plot, `US` (`0x1F`) alpha text labels, `ESC `` ` / `a` / `b` / `c` / `d` solid/dotted/dot-dash/short-dash/long-dash line styles, and `\x1b\x0c` screen erase with authentic green 3278 (`#00FF66`) / amber 3279 (`#FFB000`) phosphor persistence decay.
  - **Modern Retained Scene-Graph, 2D Sprite Engine, Declarative Plotting & Image Inspector (`CANV-01`)**: Supports vector primitives (`Line`, `Polyline`, `CubicBezier`, `Circle`, `RectShape`, `Polygon`, `TextLabel`), 2D sprites (`id`, position, velocity, multi-frame animation, z-index, AABB collision detection), declarative live plots (`Line`, `Scatter`, `Bar`, `Candlestick`, `Heatmap`), and an interactive image viewer (`pan`, `zoom`, `inspect_pixel`), controllable via in-band `OSC 1337;Canvas=<cmd>\x07` sequences, `:canvas <subcommand>`, JSON-RPC `canvas.command` / `canvas.status`, and MCP `bilterm_canvas`.
  - **Sub-Cell Unicode Rasterizer**: Renders Tektronix 4010/4014 vectors and `PaneCanvasScene` into Unicode `2×4` Braille (`U+2800..U+28FF`), `2×3` Sextant (`U+1FB00..U+1FB3B`), or `2×2` Quadrant sub-cell blocks with 24-bit TrueColor in Pass 1 (`render_output_canvas`), keeping the floating command prompt (`Pass 2`) and OIA status bar (`Pass 3`) cleanly composited on top.
- **`herdr`-Style Slide-Out Sessions/Windows/Panes & Fleet Drawer (`DRW-01`, `DRW-02`, `src/wm/drawer.rs`, `src/ui/drawer.rs`)**:
  - Supports 4-edge docking (`Left`, `Right` vertical tree; `Top`, `Bottom` horizontal ribbon), 3 visibility modes (`OnDemand`, `Fixed`, `AutoHide` triggered by leader chord, mouse edge hover, or background pane notification/exit alert), and 2 layout modes (`Overlay` floating over the workspace with Borland drop shadow and zero `SIGWINCH`, or `Push` carving out `drawer_rect` from `workspace_area` and reflowing panes).
  - Renders hierarchical tree connectors (`├─`, `╰─`) and live per-pane telemetry badges: focus & Z-order rank (`► [1] Z:1/N`), activity braille spinner (`⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏`) + throughput sparkline (`▁▂▃▅▆▇`), OSC 133 command status (`⚙ RUN`, `✓ 0`, `✗ <code>`), mode/security badges (`🖥 ALT`, `🔑 !ECHO`, `🔒 PROT`, `⏺ REC`, `📡 BCAST`, `🔔 N`), and transport badges (`🌐 SSH`, `🔗 TMUX`).
  - Controllable via `F7`, `Alt+Shift+D`, `<Leader> d`, `:drawer [toggle|focus|left|right|top|bottom|fixed|autohide|ondemand|float|push|size <n>]`, interactive keyboard navigation (`j`/`k`/`h`/`l`/`Enter`/`Space`/`x`/`z`/`d`/`m`/`p`), and mouse edge hover/click/drag.
- **Dynamic Terminal Text & Font Size Scaling (`FONT-01`, `src/ui/typography.rs`, `src/ui/renderer.rs`)**:
  - Wired `Action::FontZoomIn`, `Action::FontZoomOut`, `Action::FontZoomReset`, and `Action::FontSetSize(u16)` to `Ctrl++`/`Ctrl+=`, `Ctrl+-`, `Ctrl+0`, `<Leader> 0`, `:fontsize [+|-|reset|<pt>|<pct>%]`, JSON-RPC `workspace.fontsize`, MCP `bilterm_workspace_fontsize`, and `config.toml` (`font_size_pt`, `font_scale_pct`, `cell_width_px`, `cell_height_px`, `host_font_passthrough`).
  - `GuiWorkspaceRenderer` and `GuiFrameSurface` dynamically scale cell pixel dimensions (`50%..=300%`), SVG `<text font-size="...">`, and `.ppm` raster glyph dimensions, and recalculate `(rows, cols)` character grids for a given pixel window size (`resize_workspace_for_pixel_window`).
  - `VtParser` and `render_output_canvas` parse and render DEC VT100/VT220 line-size attributes (`\x1b#5` `DECSWL`, `\x1b#6` `DECDWL` double-width, `\x1b#3`/`\x1b#4` `DECDHL` double-height top/bottom) across 2 horizontal cells per character in TUI mode, paired with `OSC 50` host-terminal font passthrough (`encode_host_font_passthrough`).
- **Built-in Whole-Workspace Asciicast v2 (`.cast`) Compositor Frame Recorder (`REC-02`, `src/vt/recording.rs`)**:
  - `:record start [path]` / `:record workspace [path]` / `:record stop` (`Ctrl+X R`) diffs rendered multi-pane `ratatui::buffer::Buffer` frames into ANSI escape sequences so splits, Z-order stacks, floating prompts, Borland menus, 3270 cross-hairs, and modals are captured into a single playable `.cast` stream.
- **Unified `Action` Command Vocabulary & Declarative Keymap Tables (`ARCH-R01`, `src/action.rs`, `src/input/keymap.rs`)**:
  - Every key chord, `:colon` command, playbook step, and JSON-RPC/MCP operation lowers into `crate::action::Action` executed by `WindowManager::apply`.
  - Dual-leader prefix (`Ctrl+B` and `Ctrl+X` when standalone; automatic fallback to `Ctrl+X` inside outer `$TMUX`), held-`Ctrl` leader chord normalization (`Ctrl+X Ctrl+<key>`), `tmux`/`herdr` chord parity (`"`, `%`, `n`, `p`, `z`, `o`, `[`), and `asciinema` PTY-wrapper `!ECHO` override harmony.
- **`TerminalBackend` Port Trait & Reference `MockTerminalBackend` (`ARCH-R03`, `ARCH-R05`, `src/vt/backend.rs`, `docs/adr/007-unwired-subsystems.md`)**:
  - Isolated all `vt100_ctt` types inside `src/vt/`, added `trait TerminalBackend` implemented by `VtParser`, `MockTerminalBackend`, and `GhosttyVtEngine`, wired `TmuxControlSubprocess` into `WindowManager`, and added `docs/DEVELOPER_AND_AGENT_GUIDE.md`.

### Changed
- **Modular Architecture & Encapsulated State Invariants (`ARCH-R02`, `ARCH-R04`)**:
  - Decomposed `src/vt/`, `src/pane/`, `src/input/`, `src/api/`, `src/ui/`, and `src/wm/` into focused submodules (all `src/**/*.rs` files `<= 800` lines; `handle_wm_key_event <= 80` lines) with zero `pane ↔ wm` dependency cycles.
  - Encapsulated `WindowManager` and `CompositePane` fields behind invariant-preserving methods (`WindowManager::remove_pane`, `CompositePane::submit_command`, exclusive `enum Modal`, and `enum Focus { Quick, Pane(PaneId) }`).

## [v1.7.0] - 2026-10-23

### Security
- **Headless Daemon Listen Policy & Bearer Auth Gate (SEC-R01)**: The headless JSON-RPC automation daemon (`bilterm --headless`) now defaults to a private `0600` Unix domain socket with peer UID verification. Non-loopback TCP listeners strictly require `--allow-remote` and `--token-file <path>` (enforcing `0600` mode). Token-protected listeners enforce an initial `auth.login` handshake before dispatching any command; unauthenticated requests receive error code `-32001` and are immediately closed. Secret tokens are never logged or leaked in error messages.
- **Workspace Snapshot Confinement (SEC-R02)**: Direct RPC and MCP `workspace.snapshot` commands and RPC-submitted playbooks are strictly confined to the designated snapshot directory (default `$XDG_STATE_HOME/bilterm/snapshots` or `--snapshot-dir <path>`). Path traversal, absolute paths, and planted symlinks are rejected via `O_NOFOLLOW` open and parent directory canonicalization.
- **Private Temporary Files & Recordings (SEC-R03)**: All Bilterm-managed temporary and state files (shell integration rc scripts, command history exports, history store fallback directory, asciicast recordings, and SSH control paths) reside in per-user private `0700` directories with race-free `O_CREAT|O_EXCL` `0600` creation.
- **SSH Destination Injection Guards (SEC-R04)**: Remote SSH host destinations reject options beginning with `-` across all input vectors (`:ssh`, `:ssh-tmux`, `:remote add`, `fleet.register`), and argument vectors separate options with `--` before host destinations.

### Changed (breaking)
- `bilterm ctl` default target endpoint changed from `127.0.0.1:7370` to the local private Unix domain socket.
- `bilterm --headless` with `--listen <addr>` refuses non-loopback addresses unless `--allow-remote` is supplied.
- `workspace.snapshot` `ppm_path` parameter over RPC/MCP must be a bare file name within the snapshot directory.
- `RemoteHostProfile::build_ssh_args` and `build_ssh_tmux_cc_args` now take `control_dir: Option<&Path>` and return a `Result<Vec<String>>`.

## [v1.6.0] - 2026-10-23

### Added
- **Persistent, session-segmented command history**: named sessions (`--session <name>` / `history_session`) stored in `<history_dir>/sessions/<name>/history.log` (`0700`/`0600`); each run is a segment (`:history runs`); the last `history_load_limit` commands are restored into Up / `Ctrl+R` / the history popup on startup; bounded by `history_max_entries` compaction.
- **Dynamic, RAM-scaled scrollback** (`[scrollback]`, `src/vt/scrollback.rs`): global budget defaults to 10% of physical RAM (`memory_budget = "auto" | "25%" | "8GiB"`), panes start at `initial_lines` and double on demand into unused budget, and contract toward a fair share under budget overrun or low system memory (`low_memory_pct`). New `:scrollback` / `:sb` report and `:scrollback clear`.
- **`ghostty-vt` feature now builds** against `libghostty-vt` 0.2.2 (opt-in; requires Rust 1.90+ and Zig 0.15.2; `zig_0_15` added to the flake devShell).

### Fixed
- PTY output beyond 32 KB per frame was silently discarded, splitting escape sequences and losing mode changes (alt-screen, bracketed paste, OSC 133).
- Width changes (splits/resizes) rebuilt the terminal from only the last 64 KB of output, discarding older scrollback; scrollback is now preserved and reflowed.
- `~/.config/bilterm/config.toml` was never loaded; it is now read at startup and parse errors are shown in the OIA bar.
- Headless JSON-RPC daemon: one client's connection reset terminated the daemon, and deeply nested JSON overflowed the stack. Connections are now isolated per task, request lines are capped at 1 MiB, and JSON nesting is limited to 128.
- `GhosttyCAbiTerminal` exposed undefined behaviour through a safe public constructor; construction is now restricted and the invariant documented.

### Changed
- MSRV raised to **Rust 1.88**.
- History file escaping now also escapes backslashes; legacy per-run history logs are no longer written (existing ones are left untouched).

### Security
- `tokio` 1.54.0 → 1.54.1 (RUSTSEC-2026-0384; 1.54.0 yanked).
- `time` 0.3.45 → 0.3.55 (RUSTSEC-2026-0009).

## [v1.5.0] - 2026-10-22

### Added
- **Toggleable, Resizable Focal Spotlight Shader (`SpotlightMode`, `render_spotlight_cursor`, `src/ui/cursor.rs`, `src/config/mod.rs`, `src/ui/mod.rs`, `src/pane/colon_command.rs`, `src/input/mod.rs`)**:
  - Supports **Circular** (aspect-corrected `2:1` for terminal character cells) and **Elliptical** (`spotlight_rx`, `spotlight_ry`) spotlight shapes centered at the active cursor (`Alt+O` / `Ctrl+X L` / `:spotlight`).
  - **Smooth Fuzzy Falloff (`spotlight_pixelated = false`)**: Hermite `smoothstep` ($3t^2 - 2t^3$) radial luminance attenuation and phosphor core bloom.
  - **Pixelated Character-Block Mode (`spotlight_pixelated = true`)**: Quantizes spotlight coordinates to `2×1` character-cell blocks (`x & !1`) and renders stepped block dither rings (`▒` -> `░` -> ` `) on background cells.
  - Live dynamic resizing via `Alt+Shift+]` (`Alt+}`) / `Alt+Shift+[` (`Alt+{`) or `:spotlight [+|-|size <rx> [ry]|feather <pct>|full|pane|off]`.
- **Focal Zoom (Fisheye Magnifying Lens) Shader (`render_focal_zoom_cursor`, `src/ui/cursor.rs`, `src/config/mod.rs`, `src/ui/mod.rs`, `src/pane/colon_command.rs`, `src/input/mod.rs`)**:
  - Real-time radial inverse-mapped magnifying lens centered at the cursor with multiple smooth magnification levels (`1.25x`, `1.50x`, `2.00x`, `3.00x`, or custom `1.05x..=4.00x` via `Alt+Shift+O` / `:focalzoom` / `:lens`).
  - Uses Hermite `smoothstep` radial magnification falloff to `1.00x` at the lens rim, anti-stutter primary-cell glyph placement with `Modifier::BOLD` + phosphor clarity boost, continuous box-drawing line stretching (`─`, `═`, `│`, `║`), and optional `2×1` pixelated character-block magnification (`:focalzoom pixel`).
- **Universal Leader Prefix (`Ctrl+X`), macOS `Option` Key Normalization & Readline Word Navigation (`src/input/mod.rs`, `src/config/mod.rs`)**:
  - Added configurable `leader_key` (`"Ctrl+X"` default) that works identically in both `CommandPrompt` and `RawPtyPassthrough` modes without colliding with macOS window manager shortcuts or outer `tmux` (`Ctrl+B`).
  - Added `normalize_macos_option_key` (`macos_option_as_alt = true`) translating macOS `Option+<key>` Unicode symbols (`˙`, `√`, `∫`, `ƒ`, `†`, `∂`, `∑`, `Ω`, `≈`, `π`, `≤`, `≥`, `÷`, `` ` ``) back into `Alt+<key>` chords.
  - Added Readline word-wise navigation and deletion (`Alt+Left`/`Alt+B`, `Alt+Right`/`Alt+F`, `Alt+Backspace`/`Ctrl+W`, `Alt+D`/`Alt+Delete`) in `FloatingPromptState`.
- **3-Way Command Prompt Mode Toggle (`PromptMode`, `F4` / `Alt+E` / `Ctrl+X e` / `:mode [float|fixed|terminal|cycle]`)**:
  - Cycles seamlessly between **Floating Command Prompt**, **Fixed (Non-Overlapping Docked) Command Prompt**, and **Regular Terminal (`RawPtyPassthrough`)**, or via clicking the bottom OIA status bar.

### Fixed
- **`sudo` / `sudo-rs` / `ssh` Non-Canonical `!ECHO` Password Prompt Input Capture (`src/pty/line_discipline.rs`, `src/pane/mod.rs`)**:
  - Modern `sudo` (`sudo-rs` on Ubuntu 25.10+) and `ssh` disable both `ECHO` and `ICANON` (`!ECHO && !ICANON`) while running in a foreground child process group (`fg_pgrp != shell_pgid`). `inspect_pty_fd` and `LineDisciplineState::is_password_prompt` now distinguish shell Readline/ZLE (`fg_pgrp == shell_pgid`) from foreground child `!ECHO` prompts (`fg_pgrp != shell_pgid`) and include defense-in-depth canvas password prompt detection (`[sudo`, `Password:`, `passphrase`), immediately switching to `RawPtyPassthrough` (`🔒 !ECHO LOCK`) so password prompts capture keyboard input directly.
- **Eliminated Command Prompt Flashing Under Readline / ZLE / Oh-My-Bash (`src/pty/line_discipline.rs`)**:
  - Distinguishes interactive shell line-editor states (`!ICANON && !ECHO` with foreground `tcgetpgrp == shell_pid`) from genuine password prompts (`ICANON && !ECHO` or child subcommand `sudo`/`ssh`), preventing the floating prompt from hiding between commands.

## [v1.4.0] - 2026-10-21

### Added
- **First-Class SSH Domains, Remote `tmux -CC` Persistence & `herdr`-Style Central Fleet Federation (`REM-01`, `src/remote/mod.rs`, `src/wm/mod.rs`, `src/pane/colon_command.rs`, `src/api/mod.rs`, `src/ui/mod.rs`)**:
  - **SSH Composite Panes (`:ssh <user@host> [port]`)**: Spawns remote SSH sessions inside local Composite Panes with automatic `OSC 133` + `OSC 7` shell-integration bootstrap (`remote_osc133_bootstrap_command`), full local `FloatingCommandPrompt` editing, `!ECHO LOCK` passphrase/sudo protection, and a live `🌐 SSH:<user@host>` badge in the IBM 3270 OIA status bar.
  - **Remote Persistent `tmux -CC` over SSH (`:ssh-tmux <user@host> [session]`)**: Bridges remote `tmux -CC new-session -A -s <session>` streams over SSH (`build_ssh_tmux_cc_args`) into `TmuxControlBridge`.
  - **`herdr`-Style Central Fleet Registry & Tag Fan-Out (`FleetRegistry`, `:remote add|list|exec|disconnect`)**: Manages local and remote nodes with `[remotes.<name>]` profiles in `config.toml` and tag-filtered command fan-out (`all`, `local`, `remote`, `@tag`, `<node_id>`).
  - **JSON-RPC 2.0 & MCP Fleet Tools**: Added `remote.connect_ssh`, `remote.connect_tmux`, `fleet.register`, `fleet.list`, `fleet.exec`, `fleet.disconnect`, and MCP tools `bilterm_remote_connect` and `bilterm_fleet_exec`.

## [v1.3.0] - 2026-10-21

### Added
- **Structured Automation Event Subscription Bus & Declarative Robot Playbooks (`AUTO-03`, `src/api/mod.rs`, `src/main.rs`)**:
  - `AutomationEvent` tracks `command_submitted`, `command_completed` (with `OSC 133;D` exit code and duration), `trigger_matched`, `notification_received` (`OSC 9`/`OSC 777`), `echo_lock_changed`, and `alternate_screen_changed` via `events.poll`.
  - `Playbook` (`bilterm --playbook <file.toml>` / `playbook.run`) executes declarative multi-step TOML automation playbooks (`colon`, `exec`, `send_keys`, `feed_output`, `assert_screen_contains`, `assert_trigger_fired`, `assert_exit_code`, `export_ppm`).

## [v1.2.0] - 2026-10-21

### Added
- **Native Model Context Protocol (MCP) Server for AI Agents (`AUTO-02`, `bilterm --mcp`, `src/api/mod.rs`, `src/main.rs`)**:
  - Zero-wrapper JSON-RPC 2.0 MCP (`2024-11-05`) server over `stdio` exposing `initialize`, `ping`, `tools/list`, and `tools/call` for 6 agent-native tools: `bilterm_workspace_status`, `bilterm_exec_command`, `bilterm_inspect_pane`, `bilterm_send_keys`, `bilterm_colon_command`, and `bilterm_run_playbook`.

## [v1.1.0] - 2026-10-21

### Added
- **JSON-RPC 2.0 Automation Control Plane, `--headless` Daemon & `bilterm ctl` CLI (`AUTO-01`, `src/api/mod.rs`, `src/main.rs`)**:
  - `AutomationControlPlane`, `run_headless_tcp_server` (`bilterm --headless --listen <addr>`), and `send_rpc_request` (`bilterm ctl <endpoint> <method> [params]`) exposing 100% of Bilterm's workspace, pane, `:colon` command, key-chord, and snapshot capabilities over JSON-RPC 2.0 with built-in `!ECHO LOCK` and `🔒 PROT` safety guards.

## [v1.0.0] - 2026-10-21

### Added
- **CLI Shell Completions, Manpage Generator & Nix Flake Packaging (`PKG-01`, `src/main.rs`, `docs/bilterm.1`, `flake.nix`)**:
  - Added `bilterm --completions bash|zsh|fish` and `bilterm --man` CLI flags alongside the standalone `roff(7)` manual page (`docs/bilterm.1`) and reproducible Nix flake (`flake.nix`).
  - Promoted crate version to `1.0.0` with full documentation synchronization across `README.md`, `docs/`, and `docs/user-guide/`.

## [v0.7.0] - 2026-10-21

### Added
- **`OSC 9` / `OSC 777` Desktop Notifications & OIA Bell Telemetry (`NTF-01`, `src/vt/mod.rs`, `src/ui/mod.rs`, `src/pane/colon_command.rs`)**:
  - Parses iTerm2 `OSC 9;<message>ST` and rxvt-unicode `OSC 777;notify;<title>;<body>ST` notifications alongside `BEL` (`0x07`), displaying a live `🔔 <count>:<title>` badge in the IBM 3270 OIA status bar and clearing via `:notifications clear` (`:notify clear`).
- **Custom Output Highlight Triggers (`TRG-01`, `src/config/mod.rs`, `src/ui/mod.rs`, `src/pane/colon_command.rs`)**:
  - Highlights user-defined pattern matches across the `OutputCanvas` in real time via `:trigger add <pattern>`, `:trigger clear`, or `triggers = [...]` in `config.toml`.
- **Asciicast v2 (`.cast`) Terminal Session Recorder (`REC-01`, `src/vt/mod.rs`, `src/ui/mod.rs`, `src/pane/colon_command.rs`)**:
  - Records live PTY output streams into standard Asciicast v2 JSONL `.cast` files (`:record start [path]` / `:record stop`) with a live `⏺ REC` indicator in the OIA status bar.

## [v0.6.0] - 2026-10-21

### Added
- **Interactive Fuzzy Command Palette (`CMD-01`, `Ctrl+P` / `Alt+Space` / `:palette`, `src/wm/mod.rs`, `src/input/mod.rs`, `src/ui/mod.rs`)**:
  - Borland Turbo Vision modal command palette powered by `nucleo-matcher` that searches and executes all `:colon` commands, switches panes, and applies themes with instant fuzzy filtering.
- **Custom Keybinding Remapping Engine (`CFG-02`, `src/config/mod.rs`, `src/input/mod.rs`)**:
  - Supports `[keybindings]` in `~/.config/bilterm/config.toml` (e.g. `"Ctrl+T" = ":split v"`) via `format_key_chord` and `execute_colon_command` dispatch.
- **Retro CRT Phosphor Scanline Shader (`CRT-01`, `:crt [on|off]`, `src/config/mod.rs`, `src/ui/mod.rs`, `src/ui/renderer.rs`)**:
  - Optional even-row scanline luminance modulation across both the Ratatui TUI compositor and the native `GuiFrameSurface` RGBA rasterizer.

## [v0.5.0] - 2026-10-21

### Added
- **Bi-Directional `tmux -CC` Session Daemon & Layout Topology Bridge (`TMUX-03`, `src/tmux/mod.rs`)**:
  - `parse_tmux_layout_panes()` parses `tmux` layout strings (`<checksum>,<WxH>,<X>,<Y>{...}[...]`) and automatically hydrates 1:1 local `CompositePane` instances on `%layout-change`.
  - Handles `%window-pane-changed`, `%window-close` / `%unlinked-window-close`, and `%exit [reason]`, and routes `FloatingCommandPrompt` submissions back to `tmux` via `TmuxControlBridge::route_prompt_submission` (`send-keys -t %<id> -H <hex>`), `queue_split`, and `queue_resize_client`.
  - `TmuxControlSubprocess::spawn_attach_or_new` spawns `tmux -CC new-session -A -s <session>` with asynchronous `stdin`/`stdout` Tokio channels.
- **Kitty Graphics Protocol (`APC G`) & DEC Sixel (`DCS q`) Support (`GFX-01`, `src/vt/mod.rs`, `src/ui/mod.rs`, `src/ui/renderer.rs`)**:
  - Decodes Kitty Graphics Protocol (`\x1b_G<k=v,...>;<base64>\x1b\\`) queries (`a=q` -> `\x1b_Gi=<id>;OK\x1b\\`), RGB/RGBA transmissions & placements (`a=t`, `a=T`, `a=p`), and deletions (`a=d`).
  - Decodes DEC Sixel (`\x1bP<params>q<sixel>\x1b\\`) raster attributes (`"Pan;Pad;Ph;Pv`), RGB color registers (`#<reg>;2;<r>;<g>;<b>`), RLE repeat (`!<count><char>`), and 6-pixel vertical bands into RGBA pixel buffers.
  - Renders `TerminalGraphicPlacement` regions onto TUI `OutputCanvas` cells using 24-bit TrueColor Unicode half-blocks (`▀`) and attaches full-resolution `GuiImageTexture` buffers to `GuiFrameSurface` in GPU mode.

## [v0.4.0] - 2026-10-21

### Added
- **Native GPU/GUI Workspace Renderer & Framebuffer Pipeline (`GPU-01`, `src/ui/renderer.rs`, `src/main.rs`)**:
  - `GuiWorkspaceRenderer` and `GuiFrameSurface` implement `WorkspaceFrameRenderer` for `GPUI` / `winit + egui` integration, emitting `GuiQuadPrimitive` backgrounds/underlines, `GuiGlyphRun` text runs, `GuiImageTexture` quads, and a deterministic RGBA / Netpbm `P6` `.ppm` software rasterizer (`--gui-dump <path.ppm>`).
- **`libghostty-vt` C-ABI Vtable & FFI Handle (`GHOSTTY-01`, `src/vt/ghostty_backend.rs`)**:
  - Added `GhosttyCAbiVtable` (`terminal_new`, `terminal_free`, `terminal_vt_write`, `terminal_resize`) and safe `GhosttyCAbiTerminal` wrapper alongside the `--features ghostty-vt` binding.

## [v0.3.5] - 2026-10-21

### Changed
- **Living Documentation & User Guide Synchronization (`README.md`, `docs/architecture.md`, `docs/user-guide/`)**:
  - Synchronized all documentation tables, architecture diagrams, keyboard/mouse/`:command` references (`F9`, `Alt+F`, `Alt+L`, `Alt+/`, `Alt+C`, `:inspector`, `:hints`, `:lock`, `:broadcast`, `:menubar`, `:session`, `:search`, `:links`, `:copy`), and multi-pane session guides with `v0.2.0`–`v0.5.0`.

## [v0.3.0] - 2026-10-21

### Added
- **Live 3270 Terminal Inspector Modal (`BEL-01`, `F9` / `:inspector`, `src/vt/mod.rs`, `src/ui/mod.rs`, `src/input/mod.rs`)**:
  - Real-time Borland Turbo Vision diagnostic overlay inspecting the focused `CompositePane`'s active `DECSET` modes (`?1049`, `?2004`, `?1006`, `?1007`, `?2026`, `?2027`, `?2031`, `?2048`), `DECCKM`/`DECBKM`, Kitty keyboard protocol flags (`CSI > flags u`), cursor coordinates, cell-under-cursor grapheme + `U+XXXX` codepoints, extended SGR underline/overline state, 3-signal line-discipline status, and a bounded 16-entry ring buffer of recent CSI/OSC escape sequences.
- **`OSC 9;4` OIA Progress Bar Gauge (`BEL-02`, `src/vt/mod.rs`, `src/ui/mod.rs`)**:
  - Parses ConEmu/Ghostty `\x1b]9;4;<state>;<pct>(\x07|\x1b\\)` progress sequences (`Normal`, `Error`, `Paused`, `Indeterminate`, and reset `0`) and renders a live 8-cell block progress bar (`[████░░░░] 50%`, `![████░░░░] 50%`, `⏸[████░░░░] 50%`, `[▓▓░░░░▓▓] BUSY`) inside the IBM 3270 Operator Information Area (OIA) status bar.
- **Color Scheme Change Notifications (`BEL-03`, `DECSET ?2031` & `CSI ? 996 n`, `src/vt/mod.rs`, `src/wm/mod.rs`, `src/pane/colon_command.rs`)**:
  - Replies to `CSI ? 996 n` color-scheme DSR queries with `CSI ? 997 ; 1 n` (dark) or `CSI ? 997 ; 2 n` (light) computed from the active theme background luminance, and automatically dispatches unsolicited `CSI ? 997 ; 1|2 n` notifications to all panes with `DECSET ?2031` enabled whenever `:theme` changes.
- **Unicode Grapheme Cluster Mode (`FND-07`, `DECSET ?2027`, `src/ui/mod.rs`)**:
  - Preserves multi-codepoint Zero-Width Joiner (`U+200D`) and Variation Selector-16 (`U+FE0F`) grapheme clusters on the `OutputCanvas` when `DECSET ?2027` is active.
- **QuickSelect 3270 Field Hints (`ECO-01`, `Alt+F` / `:hints`, `src/vt/mod.rs`, `src/pane/mod.rs`, `src/ui/mod.rs`, `src/input/mod.rs`)**:
  - Scans the visible `OutputCanvas` for URLs (`https://`, `http://`, `file://`), file paths (`/path`, `./path`, `../path`, `~/path`, `dir/file`), IPv4 addresses (`a.b.c.d[:port]`), and Git commit SHAs (`7..40` hex chars), overlays high-contrast `[a]..[z]` jump badges, and inserts the selected token into the floating command prompt while yanking via `OSC 52`.
- **Workspace Layout & Session Serialization (`ECO-02`, `:session save <name>` / `:session restore <name>` / `:session list`, `src/wm/mod.rs`, `src/pane/colon_command.rs`)**:
  - Saves and restores complete multi-pane workspace topologies (`WorkspaceLayoutMode`, `SplitTree`, `ZStack` z-order, zoom state, pane titles, working directories, `PromptAnchor`, prompt dimensions, read-only locks, and command histories) to declarative TOML files in `$XDG_STATE_HOME/bilterm/sessions/<name>.toml`.
- **Interactive Top Borland Turbo Vision Menu Bar (`ECO-03`, `:menubar [on|off]`, `src/ui/mod.rs`, `src/input/mod.rs`, `src/config/mod.rs`)**:
  - Optional 1-row top pull-down menu bar (`≡ System  Window  Prompt  View  Theme  Tmux  Help`) with mouse click activation, keyboard arrow navigation, and Borland shadow-framed pull-down menus.
- **Read-Only Protected 3270 Field Lock & Multi-Pane Input Broadcast (`ECO-04`, `Alt+L` / `:lock` & `:broadcast`, `src/pane/mod.rs`, `src/wm/mod.rs`, `src/input/mod.rs`, `src/ui/mod.rs`)**:
  - Per-pane Read-Only lock (`Alt+L` / `:lock [on|off]`) displays a `🔒 PROT` OIA badge and blocks accidental shell command submissions or raw PTY keystrokes while still permitting `:colon` commands.
  - Synchronized Multi-Pane Input Broadcast (`:broadcast [on|off]`) displays a `📡 BCAST` badge and fans out submitted commands to all unlocked workspace panes simultaneously.

## [v0.2.5] - 2026-10-21

### Added
- **Renderer-Agnostic `GridSnapshot` & `CellSnapshot` Seam (`ARCH-01`, `src/vt/snapshot.rs`, `src/vt/mod.rs`)**:
  - Point-in-time `GridSnapshot`, `RowSnapshot`, `CellSnapshot`, `CursorSnapshot`, `UnderlineKind`, and `RgbTriplet` structures that decouple the UI rendering layer (`Ratatui`, `GPUI`, or `winit + egui`) from the underlying virtual terminal state machine.
- **Dedicated Emulation Worker Thread Pipeline (`ARCH-02`, `src/vt/worker.rs`, `src/vt/ghostty_backend.rs`)**:
  - `VtWorkerHandle` and `SharedGridSnapshot` spawn a dedicated OS worker thread (`bilterm-vt-worker`) paired with a `portable-pty` reader pipe (`bilterm-pty-pipe`), feeding raw VT/ANSI byte chunks into `libghostty-vt` (`GhosttyVtEngine` behind `--features ghostty-vt`) or `VtParser`, answering terminal queries (`DSR`, `CPR`, `DA1`, `DECRPM`, `OSC 4/10/11/12`, `XTGETTCAP`) directly on the worker thread, and publishing atomic `GridSnapshot` frames to the UI layer.
- **Abstract UI & Window Layer Renderer Seam (`ARCH-03`, `src/ui/renderer.rs`)**:
  - `WorkspaceFrameSnapshot`, `PaneFrameSnapshot`, and `WorkspaceFrameRenderer` (`RatatuiWorkspaceRenderer`) allow `Ratatui`, Zed's `GPUI`, or `winit + egui` to render the entire multi-pane workspace (`SplitTree`, `ZStack`, `QuickTerminal`, `FloatingPrompt`, `OiaStatusBar`) from immutable snapshots.
- **Soft-Wrapped Scrollback Reflow (`FND-08`), Extended SGR Attributes (`FND-09`) & In-Band Size Reports (`VAL-05`, `src/vt/mod.rs`)**:
  - Reflows soft-wrapped primary-screen lines when horizontal pane columns shrink or expand (`VtParser::set_size`), while leaving Alternate Screen (`?1049`) grids un-reflowed.
  - Parses extended SGR sub-parameter underlines (`4:0` none, `4:1` single, `4:2` double, `4:3` curly, `4:4` dotted, `4:5` dashed), `SGR 53`/`55` overline, and `SGR 58;2;r;g;b` / `58:2::r:g:b` RGB underline colors.
  - Emits in-band resize notifications (`CSI 48 ; rows ; cols ; 0 ; 0 t`) when `DECSET ?2048` is enabled.
- **`vttest` / `esctest` & 17-Session Torture Suite (`tests/vttest_esctest_fuzz_torture.rs`, `tests/vt_worker_and_snapshot_seam.rs`)**:
  - Added 1-byte/3-byte/7-byte split-boundary escape sequence fuzzing, parameter bomb tests, 16-workspace-pane + 1-Quake-panel simultaneous tiling/stacking/shuffling stress tests, and live `portable-pty` -> `VtWorkerHandle` -> `GridSnapshot` integration tests (74 total tests passing).

## [v0.2.0] - 2026-10-21

### Added
- **Paste Injection Sanitization & Unsafe Multi-Line Paste Guard (`FND-01`, `src/vt/mod.rs`, `src/input/mod.rs`, `src/ui/mod.rs`)**:
  - `sanitize_paste_bytes()` strips dangerous C0/DEL control bytes (`NUL`, `ESC`, `DEL`, `VINTR 0x03`, `VQUIT 0x1C`, `VSUSP 0x1A`, `VWERASE 0x17`, `VLNEXT 0x16`) from all clipboard pastes.
  - `is_unsafe_paste()` intercepts unbracketed multi-line pastes and embedded `\x1b[201~` bracketed-paste breakout payloads in `INPUT: RAW PTY` mode and opens a Borland Turbo Vision `[!] UNSAFE PASTE GUARD` confirmation modal (`y`/`Enter` to confirm, `n`/`Esc` to abort).
- **Mouse Alternate Scroll (`DECSET ?1007`, `FND-02`, `src/vt/mod.rs`, `src/input/mod.rs`)**:
  - Tracks `\x1b[?1007h`/`l` (enabled by default) and translates mouse wheel scroll events on the `OutputCanvas` into `Up`/`Down` arrow keys (`\x1bOA`/`\x1bOB` or `\x1b[A`/`\x1b[B`) when in Alternate Screen (`?1049`) without mouse tracking enabled (`less`, `man`, `git log`).
- **Modern Terminal Protocol Queries (`DECRPM`, Kitty Keyboard `CSI u`, Dynamic `OSC 4/10/11/12`, `XTGETTCAP` & `DECRQSS`, `FND-03..06`, `src/vt/mod.rs`, `src/input/mod.rs`)**:
  - `DECRPM` (`CSI ? Pd $ p` & `CSI Pd $ p`) mode state reporting (`CSI ? Pd ; Ps $ y`) for `?1`, `?7`, `?25`, `?47`, `?67`, `?1000..1007`, `?1047`, `?1049`, `?2004`, `?2026`, `?2027`, `?2031`, `?2048`.
  - Per-screen Kitty Keyboard Protocol flag stacks (`CSI > flags u`, `CSI < count u`, `CSI = flags ; mode u`, `CSI ? u`) and `CSI u` key encoding (`encode_key_to_pty_bytes_full`).
  - Dynamic palette color query responders for `OSC 4`, `OSC 10` (fg), `OSC 11` (bg), and `OSC 12` (cursor) (`\x1b]10;rgb:RRRR/GGGG/BBBB\x1b\\`).
  - `XTGETTCAP` (`DCS + q <hex> ST` -> `DCS 1 + r <hex>=<hex> ST` for `TN`, `Co`, `RGB`, `Tc`, `Smulx`, `Setulc`, `Ms`) and `DECRQSS` (`DCS $ q <pt> ST`).
- **Zero-Config Shell Integration Auto-Injection (`VAL-01`, `src/pty/shell_integration.rs`, `src/pty/mod.rs`)**:
  - Automatically injects `OSC 133;A/B/C/D;<exit>` and `OSC 7` working directory reporting hooks into interactive `bash` (`--rcfile`), `zsh` (`ZDOTDIR`), and `fish` (`XDG_DATA_DIRS`) sessions without modifying user dotfiles.
- **Command Exit-Code Badges & Execution Duration Telemetry (`VAL-06`, `src/vt/mod.rs`, `src/ui/mod.rs`)**:
  - Records per-command execution duration (`duration_ms`) and exit code (`exit_code`) on `CommandBlockRecord` and renders `✓ 0 [12ms]` / `✗ 1 [45ms]` telemetry badges in the floating prompt's `LAST CMD` banner.
- **Output Canvas Scrollback Search & Match Highlighting (`VAL-02`, `Alt+/` / `:search <query>`, `Alt+n` / `Alt+N`)**:
  - Case-insensitive search across the `OutputCanvas` grid with bright yellow/amber match cell highlighting and `next`/`prev` navigation.
- **`OSC 8` Explicit Hyperlinks & URL Auto-Detection (`VAL-03`, `Ctrl+Click` / `:links`)**:
  - Parses explicit `OSC 8` hyperlinks and auto-detects `https://`, `http://`, and `file://` URLs on the `OutputCanvas` with cyan underline styling and `Ctrl+LeftClick` / `:links` `OSC 52` clipboard yanking.
- **Vi Copy Mode & Rectangular Block Selection (`VAL-04`, `Alt+C` / `:copy`, `Alt+LeftDrag`)**:
  - Keyboard-driven Vi Copy Mode (`h/j/k/l/0/$/w/b`, `v` character selection, `V` line selection, `b`/`Ctrl+V` rectangular block selection, `y`/`Enter` yank via `OSC 52` and prompt yank buffer) plus `Alt+LeftDrag` mouse rectangular block selection on the `OutputCanvas`.

## [v0.1.0] - 2026-10-20

### Added
- **Core PTY & VT100/VT220/Xterm Emulation Engine (`src/pty/`, `src/vt/`)**:
  - Cross-platform non-blocking PTY process manager (`portable-pty` + `tokio`) with dynamic `TIOCSWINSZ` resize propagation and bounded 64KB chunk streaming for zero-freeze flood resilience (`tail -f /dev/random`).
  - Full control sequence state machine (`VtEngine`): Alternate Screen (`DECSET ?1049/?1047/?47`), Application Cursor Keys (`DECCKM ?1`), Bracketed Paste (`DECSET ?2004`), SGR/X10/Button/Any Mouse Tracking (`?1000/?1002/?1003/?1006`), Focus Reporting (`?1004`), Synchronized Output (`?2026`), `OSC 133` (`A`/`B`/`C`/`D`) semantic shell prompt markers, `OSC 52` clipboard capture, `OSC 0`/`OSC 2` window titles, `OSC 7` working directory tracking, and `DSR`/`CPR`/`DA1` bidirectional terminal query replies.
  - 3-Signal Line-Discipline Detector (`src/pty/line_discipline.rs`): Combines `DECSET 1049`, `OSC 133`, and `tcgetattr` (`ECHO`/`ICANON`) with printable heuristic fallback so binary output floods never hide or lock out the floating command prompt.
- **Composite Terminal Pane & Floating Command Prompt (`src/pane/`)**:
  - 4-mode Command Prompt Layout (`PromptAnchor`): Floating Top (`Top`), Floating Bottom (`Bottom`), and non-overlapping Split Command/Output Panes (`SplitTop`, `SplitBottom`).
  - Resizable command prompt width (`Alt+]`/`Alt+[`, `:prompt width <cols|full>`, left/right/corner mouse drag) and vertical/horizontal prompt viewport scrolling (`Shift+PageUp`/`Shift+PageDown`, mouse wheel, right-border scrollbar indicator).
  - Running/Last Command indicator banner (`⟳ RUNNING:` / `● LAST CMD:`) displayed inside the command prompt box after submitting a command (`Enter`).
  - Context-aware `<Tab>` completion (`src/pane/completion.rs`) for `$PATH` executables (first token) and relative、`~/`、or directory paths (subsequent tokens) with longest-common-prefix expansion and candidate cycling.
  - Multi-line shell editor with live syntax highlighting, fuzzy history search (`Ctrl+R`), and `OSC 133` command block jump (`Alt+Up`/`Alt+Down`).
- **Persistent Session Command History & History Pop-up (`src/pane/history_store.rs`)**:
  - Automatic per-session history persistence (`$XDG_STATE_HOME/bilterm/history/history-<terminal_id>-<session_id>.log`) with ISO-8601 UTC timestamps, unique session IDs, pane IDs, and configurable file rotation (`history_max_files`, `:history on|off`, `:history max-files <N>`).
  - Temporary shell script export (`:history save [path]`) and interactive Borland-style Command History Pop-up Window (`Alt+P` / `:history`).
- **Multi-Pane Window Manager, Z-Order Deck & Quake Drop-Down (`src/wm/`)**:
  - Binary Split Tree (`SplitNode`) for arbitrary horizontal/vertical composite pane splits (`Alt+H`, `Alt+V`) and directional navigation.
  - Overlapping Z-Order Window Stack (`ZOrderStack`) with cycle-raise, shuffle, and mouse click-to-focus.
  - Persistent Quake/Guake drop-down quick terminal (`F12` / `` Ctrl+` ``).
  - Interactive `<F1>` / `:help` Borland Turbo Vision Quick Reference Help Modal (`Up`/`Down`/`PageUp`/`PageDown` scrollable).
- **Borland Turbo Vision Chrome, IBM 3270 Cross-Hairs & Configuration (`src/ui/`, `src/config/`)**:
  - 5 built-in retro palettes (`borland-classic`, `turbo-vision-dark`, `ibm-3270-green`, `ibm-3270-amber`, `cyberpunk-neon`), 8 border outline styles (`double`, `single`, `rounded`, `thick`, `dotted`, `dashed`, `ascii`, `none`), and 4 DOS drop-shadow styles (`classic`, `solid`, `tinted`, `none`).
  - Software IBM 3270 Cross-Hair Cursor (`Alt+X`, `:crosshair full | pane | off`) with pane-local and full-screen span modes plus 4 caret glyphs (`Block`, `HollowBlock`, `Underscore`, `Bar`).
  - Rich IBM 3270 OIA Status Bar with 4 glyph profiles (`unicode`, `cp437`, `nerdfont`, `ascii`), live `⌖ R:xx C:xxx` cursor coordinates, and `≣ OUT:<lines>L/<bytes>` output length telemetry.
  - Persistent TOML configuration (`~/.config/bilterm/config.toml`) with live `:set` and `:save` commands.
- **Dual-Mode `tmux` Integration (`src/tmux/`)**:
  - Host `tmux` detection (`$TMUX`, `DCS tmux;` passthrough wrapping) and `tmux -CC` control-mode parser (`%output`, `%layout-change`, `%exit`).
- **Testing & Documentation (`tests/`, `docs/`)**:
  - 55 automated unit, integration, `insta` snapshot, and terminal torture/stress tests (`81.83%` line coverage across `src/`).
  - Architecture guide (`docs/ARCHITECTURE.md`), coverage report (`docs/TEST_COVERAGE.md`), and 7-chapter User Manual (`docs/user-guide/`).
