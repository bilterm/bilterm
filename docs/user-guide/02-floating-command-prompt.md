# Chapter 2: The Command Prompt, Tab Completion, History & Command Blocks

[← Back to Project README](../../README.md) | [User Guide Home](README.md) | [← Chapter 1: Getting Started](01-getting-started.md) | [Chapter 3: Window Manager →](03-window-manager-and-z-stack.md)

## Table of Contents

- [1. Positioning, Non-Overlapping Split Mode & Resizable Width/Height](#1-positioning-non-overlapping-split-mode--resizable-widthheight)
- [2. Running / Pending Command Banner](#2-running--pending-command-banner)
- [3. Scrollable Multi-Line Command Prompt & Live Syntax Highlighting](#3-scrollable-multi-line-command-prompt--live-syntax-highlighting)
- [4. Command History Pop-up Window, Session Persistence & Temp-File Export](#4-command-history-pop-up-window-session-persistence--temp-file-export)
- [5. `OSC 133` Command Block Jumping & `OSC 52` Clipboard](#5-osc-133-command-block-jumping--osc-52-clipboard)
- [6. Popup Prompt Editor (`:compose`)](#6-popup-prompt-editor-compose)

---

## 1. Positioning, Non-Overlapping Split Mode & Resizable Width/Height

### Starting at the shell prompt, and quitting

Windows start in Regular Terminal mode: the shell's own prompt, with no command box. Press `F4` (or `Alt+E`) to cycle to the command box described below, or set `default_prompt_mode = "float"` (or `"fixed"`) in `config.toml`. `:colon` commands are typed into the command box; at the shell prompt use the leader key, the command palette or the drawer.

Quitting and detaching (`Ctrl+Q`, `Cmd+Q`, `:quit`, `:quit --end`, `:detach`, closing the window, the Dock's Quit) ask first, and the dialog says what keeps running. It opens on **No**: `Enter`, `Esc` or `n` stay, `y` (or selecting **yes** and `Enter`) leaves, and repeating `Cmd+Q` does nothing. `confirm_quit = false` turns the question off. RPC, `bilterm ctl`, signals and system shutdown never ask. The `bilterm attach` viewer's two-key detach (`Ctrl+]` then `d`) does not ask either.

Every `CompositePane` includes a dedicated command prompt that can either **float over** the scrolling `OutputCanvas` or **partition the pane with zero overlap**, and can be resized both vertically and horizontally via **keyboard**, **mouse**, or **`:command`**:

| Action | Keyboard | Mouse | `:command` |
|--------|----------|-------|------------|
| Pin to **Top** (Floating IBM 3270 Default) | `Alt+T` | Click `[▲]` badge on top-right border, or drag top border to row 0 | `:prompt top` |
| Pin to **Bottom** (Floating) | `Alt+B` | Click `[▼]` badge on top-right border, or drag top border to bottom | `:prompt bottom` |
| **Non-Overlapping Split** (Command + Output with zero overlap) | `Alt+S` | — | `:prompt split-top` / `:prompt split-bottom` / `:prompt split` |
| **Free-Float** vertically & horizontally | `Alt+Up` / `Alt+Down` | Drag the prompt's top border (`╔═╣ BILTERM 3270 ... ╠═╗`) | `:prompt float <row>` |
| **Resize Height** (`3..12` rows) | `Alt+Plus` / `Alt+Minus` | Drag the prompt's bottom border (`╚═══╝`) up or down | `:prompt height <3..12>` |
| **Resize Width** (`16..cols` or full width) | `Alt+]` / `Alt+[` | Drag the prompt's **left border**, **right border**, or **bottom-right corner (`◢`)** | `:prompt width <cols\|full>` |

---

## 2. Running / Pending Command Banner

When you submit a command with `Enter` (for example, `tail -f /dev/null` or `tail -f /dev/random`), Bilterm keeps the command visible in a dedicated banner at the top of the command prompt window while giving you a clean input line below it:
- **`⟳ RUNNING:  tail -f /dev/null`** — Displayed in bright yellow/cyan while a foreground subcommand is actively executing in the PTY.
- **`● LAST CMD:  ...`** — Displayed after submission until the next command or `Ctrl+C` clears it.
- Pressing `Ctrl+C` while a foreground command is streaming sends `SIGINT` (`0x03`) to the PTY and clears the running banner.

---

## 3. Scrollable Multi-Line Command Prompt & Live Syntax Highlighting

- **Insert Newline**: Press `Shift+Enter` or `Alt+Enter` to write multi-line scripts (`==> ` on line 1, `... ` on continuation lines).
- **Scroll Prompt Content**:
  - When a command has more lines than the current prompt box height, a visual scrollbar (`█`/`░`) appears on the right border of the prompt.
  - Scroll the prompt viewport vertically using **`Shift+PageUp` / `Shift+PageDown`** or the **mouse scroll wheel** while hovering over the prompt box.
  - Long single-line commands automatically scroll horizontally to follow the cursor.
- **Tab Completion (`Tab` / `Shift+Tab`)**:
  - Completes `:colon` commands and sub-arguments (`:prompt`, `:outline`, `:shadows`, `:theme`, `:history`, etc.), shell builtins, `$PATH` executables, `$ENV` / `${ENV}` variables, and filesystem paths (`./`, `/`, `~/`, and the child shell's live working directory via `OSC 7` or `/proc/<pid>/cwd`).
  - Multiple matches open a live `TAB:` completion ribbon at the bottom of the prompt; press `Tab` / `Shift+Tab` to cycle and `Esc` to dismiss.

---

## 4. Command History Pop-up Window, Session Persistence & Temp-File Export

### Interactive History Modes
1. **Borland Command History Pop-up Window (`Alt+P` or `:history`)**:
   - Opens a centered Borland-style modal dialog listing all commands executed in the active pane along with its unique **Session ID** and **Persistence Status (`PERSIST:ON/OFF`)**.
   - Use `Up`/`Down` (or `k`/`j`) to select a command, `Enter` to load it into the prompt, **`s`** to export the pane's command history to a temporary `.sh` script file, or `Esc`/`q` to close.
2. **Fuzzy History Search (`Ctrl+R`)**:
   - Opens the inline `nucleo-matcher` reverse-i-search overlay with matched characters highlighted in **Bold Underlined Yellow**.

### Persistent Named Sessions, Run Segments & Compaction
By default (`history_enabled = true`), Bilterm persists every submitted command to disk (`$XDG_STATE_HOME/bilterm/history/` or `~/.local/state/bilterm/history/`) and **restores it on the next run**:
- History is grouped into **named sessions** (`history_session = "default"` in config, or `bilterm --session <name>`; names are sanitized to `[A-Za-z0-9._-]`). Every pane of every run of a session appends to one file: `<history_dir>/sessions/<name>/history.log` (directories `0700`, file `0600` on Unix).
- Each bilterm run is a **segment** identified by its run id (epoch, PID, counter). Each line records:
  ```text
  [2026-10-20T21:45:00Z | session=default | run=1792532700-4120-1 | pane=1] tail -f /dev/null
  ```
  Newlines/backslashes inside a command are escaped (`\n`, `\\`).
- When a pane opens (or the configured dir/session changes) the newest `history_load_limit` commands (default `10000`, consecutive duplicates collapsed) are loaded, so `Up`/`Down`, `Ctrl+R`, and the pop-up see prior runs.
- Once a session file grows past `history_max_entries` (default `100000`, with 5% slack) it is compacted to the newest entries via temp file + atomic rename.
- **Commands & Config Controls**:
  - `:history save [optional/path.sh]` — Save current pane commands out to a temporary file (or custom path) and display the path in the status bar.
  - `:history off` / `:history on` — Toggle command history persistence on or off at runtime.
  - `:history runs` — Show the session's segment (run) count and the most recent runs in the status bar.
  - `:history max-files <N>` — Set the maximum number of retained session directories (least-recently-used sessions are pruned; the active one never is).

---

## 5. `OSC 133` Command Block Jumping, `OSC 52` Clipboard & 2D Rectangular Block Selection (`:rect`)

- **Jump to Previous / Next Command Block**: Press `Alt+PageUp` / `Alt+PageDown` (or `:block prev` / `:block next`) to jump directly between prior commands in scrollback.
- **Yank to System Clipboard (`OSC 52`)**: Run `:yank` to copy the selected command block (or screen contents) via `OSC 52` (`DCS tmux;` wrapped when inside `tmux`).
- **2D Rectangular Block Select, Highlight & Copy (`:rect`, `:select`, `:copy rect`, `Alt+R`, `Alt+LeftDrag`)**:
  - **Mouse Rectangular Drag**: Hold **`Alt` and Left-Click + Drag** (`Alt+LeftDrag`) anywhere on a pane's `OutputCanvas` (even inside `RawPtyPassthrough` / mouse-reporting TUI applications) to highlight a 2D rectangular block. Releasing the mouse keeps the rectangular highlight visible on the canvas and automatically copies the rectangular block to the system/OSC 52 clipboard and paste buffer.
  - **Persistent Mouse Rectangular Mode (`:rect mode [on|off|toggle]`)**: Run `:rect mode on` (or `:rect mode`) so plain `LeftClick` + `LeftDrag` on the output canvas performs 2D rectangular selection without holding `Alt` (`INPUT: RECT BOX` badge in the OIA bar).
  - **Keyboard Rectangular Copy Mode (`Alt+R` or `:rect` / `:select` / `:copy rect`)**: Enters Copy Mode anchored in 2D rectangular block selection (`INPUT: RECT [F8/Enter/Esc]` badge in the OIA bar). Move the cursor with `Arrows` or `h/j/k/l` to resize the highlighted rectangle, press `Enter` or `y` to yank, `x`/`d` to cut, `r`/`v`/`V` to switch selection modes, or `Esc`/`F8` to exit.
  - **Coordinate-Based Rectangular Highlight & Copy**:
    - `:rect <r1> <c1> <r2> <c2>` — Highlight the 1-based (`row`, `col`) rectangular region on the canvas.
    - `:rect <r1> <c1> <r2> <c2> copy` — Highlight and immediately copy that rectangular region to the clipboard.
    - `:rect all [copy]`, `:rect copy` (`:rect yank`), `:rect cut`, and `:rect clear` — Select the full visible grid as a rectangle, copy/cut the active rectangular highlight, or clear the selection.

---

## 6. Popup Prompt Editor (`:compose`)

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

---

[← Chapter 1: Getting Started](01-getting-started.md) | [User Guide Home](README.md) | [Chapter 3: Window Manager →](03-window-manager-and-z-stack.md)
