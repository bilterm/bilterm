# Chapter 3: Multi-Pane Window Manager, Z-Order Stacking, Mouse Frame Resizing & Guake Quick Terminal

[← Back to Project README](../../README.md) | [User Guide Home](README.md) | [← Chapter 2: Command Prompt](02-floating-command-prompt.md) | [Chapter 4: Themes & Config →](04-themes-glyphs-and-config.md)

## Table of Contents

- [1. Splitting Composite Panes Horizontally & Vertically (`WM-01`)](#1-splitting-composite-panes-horizontally--vertically-wm-01)
- [2. All-Border & All-Corner Mouse Frame Resizing + Per-Pane Font Scaling (`v1.12.0`)](#2-all-border--all-corner-mouse-frame-resizing--per-pane-font-scaling-v1120)
- [3. Z-Order Window Stacking, Deck Shuffling & Selective Raise (`WM-02`)](#3-z-order-window-stacking-deck-shuffling--selective-raise-wm-02)
- [3a. Tabbed Layout (one window per tab)](#3a-tabbed-layout-one-window-per-tab)
- [4. Persistent Guake / Quake-Style Drop-Down Quick Terminal (`WM-05`)](#4-persistent-guake--quake-style-drop-down-quick-terminal-wm-05)
- [4a. Minimize Tray (`TR1`)](#4a-minimize-tray-tr1)
- [5. Slide-Out Sessions/Windows/Panes & Fleet Drawer (`F7` / `:drawer`)](#5-slide-out-sessionswindowspanes--fleet-drawer-f7--drawer)
- [6. Workspace Session Serialization, Multi-Pane Broadcast & 3270 Field Lock (`ECO-02`..`ECO-04`)](#6-workspace-session-serialization-multi-pane-broadcast--3270-field-lock-eco-02eco-04)

---

## 1. Splitting Composite Panes Horizontally & Vertically (`WM-01`)

Every `CompositePane` (complete with its own PTY `OutputCanvas` and its own movable `FloatingCommandPrompt`) can be recursively split into binary space-partitioned (`SplitTree`) layouts:
- **Horizontal Split (Top / Bottom)**: Press `F2`, `Alt+H`, `Ctrl+B "` / `Ctrl+X -`, or run `:split h` (or `:sp`).
- **Vertical Split (Left / Right)**: Press `Alt+V`, `Ctrl+B %` / `Ctrl+X |`, or run `:split v` (or `:vsplit` / `:vs`).
- **Close Focused Pane**: Press `Alt+W`, `Ctrl+B w`, click `[X]` on the pane's top-left title bar, or run `:close`.
- **Zoom / Maximize Focused Pane**: Press `F5`, `Alt+Z`, `Ctrl+B z`, click `[▲]`/`[▼]` on the pane's top-right title bar, or run `:zoom`.

---

## 2. All-Border & All-Corner Mouse Frame Resizing + Per-Pane Font Scaling (`v1.12.0`)

- **Drag Any Edge or Corner with the Mouse**:
  - **Edges (`Top`, `Bottom`, `Left`, `Right`)**: Dragging any interior shared border moves the corresponding `SplitTree` divider directly; dragging an outer pane border adjusts the opposite divider so every frame edge is responsive. In `Stacked` Z-order mode, dragging any edge resizes that side while anchoring the opposite edge.
  - **Corners (`TopLeft`, `TopRight`, `BottomLeft`, `BottomRight`)**: Dragging any of the 4 corners (`╔`, `╗`, `╚`, `╝`) resizes both horizontal and vertical dimensions simultaneously.
- **Keyboard Resize & Equalize**:
  - Use `Ctrl+Alt+Left/Right/Up/Down` (or `Alt+Shift+Left/Right/Up/Down` or `:resize left|right|up|down [N]`) to resize by keyboard.
  - Run `:equalize` (or `:resize reset` / `<Leader> =`) to reset all split dividers to 50/50.
- **Independent Per-Pane Font Scaling (`Ctrl++`, `Ctrl+-`, `Ctrl+0`, `Ctrl+Wheel`)**:
  - Press **`Ctrl++`** / **`Ctrl+-`** / **`Ctrl+0`** (or hold **`Ctrl`** and scroll the mouse wheel over any pane) to scale **only that pane's** font size (`50%..=300%`).
  - Zooming a pane's font automatically recalculates its `cols × rows` PTY grid (so a pane at `80%` font scale fits `1.25×` more columns and rows, while a pane at `125%` scale renders larger text with proportionally fewer columns and rows), working seamlessly even inside interactive full-screen TUI apps like `nmon`, `htop`, and `vim`.

---

## 3. Z-Order Window Stacking, Deck Shuffling & Selective Raise (`WM-02`)

Inspired by classic **Borland Turbo Vision (Turbo C / Turbo Pascal)** overlapping windows, Bilterm maintains a **Z-Order Deck (`ZStack`)** across all open composite panes:
- **Cycle Tiled / Stacked / Tabbed Layout**: Press `Cmd+L` / `Ctrl+Shift+L` (`<Leader> M`, Window mode `Space`) to cycle Tiled -> Stacked -> Tabbed, use Window mode `s` / `t` / `b` (`Ctrl+X w s`), or run `:layout stack` / `:layout tile` / `:layout tabbed`.
- **Shuffle Deck Top-to-Bottom (`Next Window`)**: Press `Ctrl+Tab` (kitty-protocol terminals and `--gui`; in any terminal use `Ctrl+Alt+X` / `Ctrl+Alt+Z` to walk every window and side window), `Alt+Tab` (`legacy` profile), `F6`, `<Leader> Tab`, `<Leader> n`, or run `:deck next`. Sends the current top window to the bottom of the deck (`Z:1/N`) and promotes the next window to the top (`Z:N/N`).
- **Shuffle Deck Bottom-to-Top (`Prev Window`)**: Press `Ctrl+Shift+Tab`, `Alt+Shift+Tab`, `<Leader> BackTab`, or run `:deck prev`. Pulls the bottom-most window to the top of the deck.
- **Selective Raise by Window Number**: Press `Alt+1` through `Alt+9` (`<Leader> 1..9`) or run `:focus <id>` to immediately pluck pane `#1..#9` from anywhere in the stack and raise it to the front.
- **Selective Raise & Move by Mouse**: Click anywhere inside an occluded window to raise it to the top of the z-order stack and focus it; drag its top title bar to reposition it across the workspace.

---

## 3a. Tabbed Layout (one window per tab)

The third layout mode next to Tiled and Stacked. One window is visible at a time and fills the workspace; a one-row **tab bar** above it lists every window of the session.

```
 1:bash  !2:make test   3:vim notes.md*
╔═[3] vim notes.md ════════════════════════════════════╗
║ ...                                                   ║
```

- **Select it**: `:layout tabbed` (aliases `:layout tabs`, `:layout tab`), Window mode `b` (`Ctrl+X w b`), the layout cycle (`Cmd+L` / `Ctrl+Shift+L`, `Ctrl+X M`, Window mode `Space`: Tiled -> Stacked -> Tabbed), menu `Window > Tabbed` (or `Window > Cycle Layout`), or over the API with `wm.command` / MCP `bilterm_command` and `":layout tabbed"`. Start in it with `default_layout_mode = "tabbed"` in `config.toml` (`"tiled"` is the default; a restored session or layout profile keeps its own saved layout).
- **Tab bar**: tabs are numbered by position in the session's window order (`:window reorder` moves a tab). The focused tab is highlighted; `!` marks a tab whose window needs attention (bell, unread mail, exited shell, password prompt, blocked agent) and `*` one running a foreground command. Long titles are cut with `…`; when the tabs do not fit, the strip scrolls to keep the active tab visible and `<` / `>` mark hidden tabs.
- **Switch tabs**: `:tab next` / `:tab prev` (also `:deck next|prev`, `:focus next|prev`, `Ctrl+Tab` / `F6` / `<Leader> Tab` / `<Leader> n` and their reverse, Window mode `h` / `l` and arrows) walk the tabs left and right, wrapping. `:tab <n>`, `:tab select <n>` or `Alt+1..9` (in the Tabbed layout only) jumps to tab `n`. In Tiled and Stacked, `Alt+1..9` keeps focusing the window with that **id**; `:focus <id>`, `<Leader> 1..9` and Window mode `1..9` focus by id in every layout (the `[id]` in the frame title can differ from the tab number).
- **Mouse**: click a tab to select it, click `<` / `>` or scroll the wheel over the bar to step one tab, middle-click a tab to close that window (same as a middle click on a window frame).
- **Navigator pills**: with a non-Legacy appearance profile the Navigator pill bar is hidden while Tabbed is active, so the tab bar is the only window list; it comes back when you leave Tabbed.
- **Hidden tabs keep running** and keep the content size, so switching tabs never resizes a program's terminal.
- **Zoom vs. tabbed**: `:zoom` temporarily maximizes the focused window inside any layout and is not saved as a layout; Tabbed is a layout mode that is saved with the session (`layout_mode = "Tabbed"`), restored, and shows the other windows as tabs. Zooming inside Tabbed hides the tab bar until you un-zoom. Session files from older builds load unchanged, and an unknown `layout_mode` value loads as Tiled.
- The thin client (`bilterm --thin`) shows the same tab bar and accepts the same clicks: it is drawn by the host compositor and mouse events run through the host's mouse path.

---

## 4. Persistent Guake / Quake-Style Drop-Down Quick Terminal (`WM-05`)

Need to run a quick "by-the-way" command without disrupting your tiled or stacked workspace?
- Press **`F10`**, **`Alt+\``** (Alt+Backtick), **`Ctrl+\`**, **`Ctrl+Space`**, or run **`:quake`** to toggle the top-anchored **Quake Quick Terminal (`[Q] QUAKE QUICK TERM [~]`)**.
- When hidden, its underlying shell and PTY session remain **100% persistent** in the background — press `F10` or `Alt+\`` again at any time to slide it back down with your running process and command history intact.
- **One per session (`QT1`).** Each session owns its quick terminal, created on the first toggle in the focused window's directory and parked with its session when you switch. Set `[quick_terminal] scope = "global"` to share a single one across sessions.
- **Size presets.** `:quake size drop [<pct>] | full | half-h [bottom] | half-v [left] | tl | tr | bl | br | float [<x> <y> <w> <h>]`; while the quick terminal is focused, Window mode keys `D F H V Y U B N O` pick drop/full/half-h/half-v/TL/TR/BL/BR/float. On wide terminals (96+ columns) the title bar shows clickable chips `[drop][full][=][|][TL][TR][BL][BR][flt][x]`. The preset and cwd are saved with the session (scrollback is not). Other verbs: `:quake show|hide|focus|state`.
- **Automation.** RPC `quick.toggle {op}`, `quick.size {preset, edge?, height_pct?, x,y,w,h?}`, `quick.state`; MCP `bilterm_window_manage` actions `quick_toggle`, `quick_size`, `quick_state`.

---

## 4a. Minimize Tray (`TR1`)

A minimized window leaves the layout and goes into a one-row **tray strip** inside the session window (bottom edge by default). It keeps running (PTY, agent tracking and group membership are untouched) and comes back to where it was (tile slot, z position, zoom). Items read `[n title]` and carry the agent badge of the window.

The tray is on in the modern looks and off in the Legacy look, where the `[_]` badge keeps its old collapse ("shade"). Set `[tray] enabled = true|false` to override; `edge = "bottom"|"top"`; `always = true` keeps the empty strip visible. With the tray off, `:window shade [id]` still collapses a window to its title bar.

| Action | Mouse | Keys | Colon command | RPC / MCP |
|---|---|---|---|---|
| Minimize the focused or a given window | `[_]` title badge | Window mode `_` | `:window minimize [id]`, `:min [id]` | `tray.minimize`, `bilterm_window_manage` action `minimize` |
| Restore | click an item | Window mode `+` restores the last one; tray focused: `Enter`, digits `1`-`9` | `:window restore [id\|last]`, `:tray restore [n\|last]` | `tray.restore`, action `restore` |
| Focus the tray | click the strip | Window mode `T` | `:tray focus`, `:tray blur` | `wm.command` |
| Move the cursor | wheel | `Left`/`h`, `Right`/`l`, `Home`, `End`, `Esc` blurs | `:tray next\|prev\|first\|last` | `wm.command` |
| Close an item | | tray focused: `x` | `:tray close [n]` | `tray.close`, action `tray_close` |
| Reorder | | tray focused: `Shift`+`Left`/`Right` | `:tray move <n> <to>` | `tray.move`, action `tray_move` |
| List | | | `:tray` or `:tray list` | `tray.list`, action `tray_list` |
| Shade (collapse to title bar) | | | `:window shade [id]` | `window.shade`, action `shade` |

Item numbers are 1-based. Closing an item goes through the normal exit guards. The tray state is saved with the session and travels with live session transfer and host upgrade. `pane.list` reports `"minimized": true`.

---

## 5. Slide-Out Sessions/Windows/Panes & Fleet Drawer (`F7` / `:drawer`)

- Press **`F7`**, **`Alt+Shift+D`**, **`<Leader> d`**, or run **`:drawer`** to toggle the **Navigator-style Slide-Out Drawer** displaying all active sessions, windows, composite panes (with live process status and geometry), and registered remote SSH fleet nodes.
- Dock the drawer to any screen edge (`:drawer left | right | top | bottom`), switch between `Overlay` (floating with DOS drop shadow) and `Push` (shrinking tiled workspace so zero cells are occluded via `:drawer push | float`), or set visibility (`:drawer fixed | autohide | ondemand`).
- **Interactive Session Creation & Reordering in the Drawer**:
  - Press **`N`** inside the focused `<F7>` Drawer to create and switch to a new session immediately.
  - Press **`Shift+Up`** / **`Alt+Up`** / **`K`** or **`Shift+Down`** / **`Alt+Down`** / **`J`** inside the focused `<F7>` Drawer to move the selected session up or down in the session list order (persisted to `session-order.json`).

---

## 6. Workspace Session Serialization, Multi-Pane Broadcast & 3270 Field Lock (`ECO-02`..`ECO-04`)

- **Create, Name/Rename, Reorder, Save & Restore Multi-Pane Workspaces (`:session`)**:
  - `:session new [name]` (or `:new-session [name]`, `bilterm new [name]`, `bilterm -n [name]`) saves the outgoing session, leaves it running in the background, and starts a fresh 1-pane session (auto-named `session-2`, `session-3`, ... when `[name]` is omitted). A name that is already running in the background is refused; re-using the active session's own name resets that session.
  - `:session blank [name]` (or `:session clean [name]`, `bilterm blank [name]`, `bilterm -B`) starts a clean 1-pane blank session without restoring prior multi-pane state. The session you leave keeps running in the background.
  - `:session rename [old_name] <new_name>` (or `:rename-session <new_name>`) renames the active or specified session in place while preserving its position in the session list.
  - `:session move [name] <up|down|top|bottom|1..N>` and `:session reorder <s1> <s2> ...` (or `:session swap <a> <b>`) reorder sessions in `:session list` and the `<F7>` Drawer.
  - `:session save <name>` serializes the active layout (`Tile` vs `Stack`), `SplitTree` ratios, `ZStack` order, pane titles, per-pane **shell program & arguments (`shell`, `shell_args`)**, **running software/commands (`running_command`)**, **current working directories (`cwd`)**, remote SSH targets (`remote_target`), per-window chrome/color overrides, `PromptAnchor`, prompt dimensions, read-only locks, and command histories to `$XDG_STATE_HOME/bilterm/sessions/<name>.toml`.
  - `:session switch <name>` (or `:session open <name>`) goes to another session and **leaves the current one running in the background**: its shells, agents and ssh links are not touched, and switching back returns the same live panes. A session that is not live (it exists only as a saved file, for example after a restart) is reconstructed as `:session restore` does; a name that does not exist yet is created. Switching to the session you are already in changes nothing.
  - <a id="session-carousel"></a>**Session carousel.** `Ctrl+F6` (`:session next`) goes to the next session and `Ctrl+Shift+F6` (`:session prev`, or `previous`) to the one before, the way `F6` walks the windows of one session. The order is the `WORKSPACES` list of the drawer, wrapping at both ends, and each step is a `:session switch`. The status line shows where you landed (`session 2/4: work`; the numbers count the whole list).
    - Only running sessions are visited: the active one and those in the background with at least one program that has not exited. Saved sessions, and sessions still waiting to be restored, are skipped, because walking past one would start it: its shells, and also its saved commands with `session_restore_processes = true` (off by default). A session whose name contains a space is skipped too. `:session next all` / `:session prev all` visit every listed session and start a saved one as `:session switch` does.
    - The two keys follow `F6`: bilterm takes them, like `F6`, also in raw mode and under every `raw_fkeys` setting. `Shift+F6` sends a plain `F6` to the program.
    - Some terminals cannot send `Ctrl+F6`: the Linux text console, and macOS, where the system takes `Ctrl+F6` unless that keyboard shortcut is turned off. There, use `:session next` / `:session prev`, the palette, the `≡ System` menu, or bind your own keys in `config.toml`:

      ```toml
      [keys.bind]
      "Alt+=" = ":session next"
      "Alt+-" = ":session prev"
      ```
  - `:session restore <name>` with another session's name switches to it like `:session switch` (the current session keeps running in the background). Restoring the active session (`:session restore` with no name, or its own name) reloads its saved layout **without ending any running program**: a running window whose id is in the layout keeps its slot, and running windows the layout does not name are moved to a background session `<name>-kept` (the status line says so). The same applies to `:window undo`, to recovery after an unclean shutdown, and to `:session new` with the active session's own name. Only windows without a running program are rebuilt: each spawns with its saved `shell`, `shell_args`, and `cwd`, and (only when you opt in with `session_restore_processes = true`; default off) **automatically relaunches each pane's saved `running_command`** (`htop`, `vim`, `cargo watch`, `tail -f`, `ssh`, etc.); `:session list` displays all saved session profiles in your custom order.
  - **Ending a session without ending bilterm**:
    - `:session on-empty [end|keep-last|keep]` chooses what happens when the last window of a session exits or is closed. `keep-last` (default in the TUI and GUI) behaves like `end` while another session exists, but when it is the only session it stays open and empty instead of quitting bilterm. `end` always ends the session and moves to another one, as above (headless daemons use it). `keep` leaves the session open with no windows: it shows `Session empty - :new / :split to open a window`, bilterm does not quit (even when it is the only session), and the session stays in the drawer, can be switched to, saved and restored. `:new`, `:split` or `:vsplit` open a window in it again; `:session kill` ends it. Without an argument it shows the current value. The same setting is `session_on_empty = "keep-last"` (or `"end"`, `"keep"`) in `config.toml` (`:set session_on_empty keep`, then `:config save`).
    - `:session kill [name]` (aliases `:session end`, `:session close`) ends the active session, or the named one. Its programs stop; its saved layout (if any) stays, so `:session switch <name>` can bring it back later. The Exit Guard's **`(K)ill session`** button (shown when you type `exit` or press `Ctrl+D` in the last window) does the same for the active session.
    - `:session delete <name>` ends the session the same way and also deletes its saved layout and its place in the session list. It works on the active session too.
    - The navigator drawer ends a session with `X` or "End session" (`:drawer end`), and deletes one with `D` or "Delete session" (`:drawer delete`). Both need a repeat to confirm. Programs use `session.end` and `session.delete` (see `docs/API.md`), which act at once.
    - Ending a **background** session stops only that session's programs; the active session is not touched.
    - Ending the **active** session moves you to another session: the one you left most recently that is still running in the background, otherwise a saved session (sessions you already ended in this run are skipped). The other sessions keep running. Only when no other session exists does bilterm quit, as before. Over RPC/MCP (`wm.command`) the reply says `quit`, but the TUI keeps running.
    - **Last window of a session.** When the last window of the active session goes away, because its shell exited or because you closed it (`:close`, `Alt+W`), the session ends and bilterm moves to another session by the same rule. With the default `keep-last`, the last session instead stays open and empty (`:new` / `:split` refill it); only `:quit` or `:session kill` on it leave bilterm. With `end`, a shell exit on the last session quits bilterm, and `:close` on the last window does nothing.
  - **Per-Pane Session Process, Shell & CWD Controls (`v2.5.0`)**:
    - `:session info` (aliases `:session inspect`, `:session details`) — Display each pane's tracked `shell`, `cwd`, and `running_command` alongside the `session_restore_processes` setting.
    - **Parked and queued panes are one gesture from running.** After a restore each pane shows a chip on its top border (`⏳ #3 queued`, `▶ starting`, `⏸ parked`, `✖ failed (n/3)`, `✔ resumed`). Click the chip, press `Enter` on the pane's row in the drawer or the AGENTS list, or press `Enter` in the pane to launch it; `Ctrl+X Insert` (or `:restore all`) queues every parked pane. A toast reports the start ("restoring 27 agents, 2 at a time") and the end ("restore done: 25 resumed, 2 parked") of the wave.
    - `:session processes [on|off|toggle]` — Enable or disable automatic relaunch of per-pane running commands when restoring or switching sessions (`session_restore_processes = true` in `config.toml`). Relaunches are paced (`[restore]`, `:restore status`); agents, ssh sessions and watchers relaunch on their own, every other typed command is parked (pre-typed in the prompt, Enter runs it) unless this setting is on.
    - `:session cmd [<command>|clear]` — Set, override, or clear the focused pane's startup/running command saved with the session.
    - `:session shell [<program> [args...]]` — Set or inspect the shell binary and arguments saved for the focused pane.
    - `:session cwd [<path>]` — Set or inspect the working directory saved for the focused pane (and `cd` into it).
    - `:session relaunch` — Re-execute the saved/tracked `running_command` across all panes in the active session on demand.
- **Synchronized Multi-Pane Input Broadcast (`:broadcast [on|off]`)**:
  - Displays a `📡 BCAST` badge in the OIA status bar and fans out every command submitted in the focused prompt to **all unlocked panes** simultaneously.
- **Read-Only Protected 3270 Field Lock (`Alt+L` / `:lock [on|off]`)**:
  - Locks a pane against accidental command submissions or raw keystrokes (`🔒 PROT` badge in OIA) and excludes it from `:broadcast` fan-out while still allowing `:colon` commands.
- **Top Borland Turbo Vision Menu Bar (`:menubar [on|off]`)**:
  - Enables a 1-row top pull-down menu bar (`≡ System  Window  Prompt  View  Theme  Tmux  Help`) navigable by mouse click or keyboard arrows.

---

[← Chapter 2: Command Prompt](02-floating-command-prompt.md) | [User Guide Home](README.md) | [Chapter 4: Themes & Config →](04-themes-glyphs-and-config.md)
