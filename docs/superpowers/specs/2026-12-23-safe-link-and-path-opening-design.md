---
status: approved-for-roadmap
date: 2026-12-23
id: LINK (requirements LINK-01..05, GSD Phase 72.1)
extends: URL-01 (docs/user-guide/18-mouse-selection-and-urls.md)
---

# Safe opening of URLs, file paths and OSC 8 hyperlinks (LINK)

## 1. Goal

Right click any URL, filesystem path or `OSC 8` hyperlink on a pane canvas and open it safely.
Every mouse gesture has a keyboard equivalent that works without a mouse, including the Linux
text console on a Raspberry Pi, and a command / RPC / MCP / `bilterm ctl` equivalent (`UNI-R01`).

## 2. Owner decisions (2026-12-23)

- File default action: "Open it inside bilterm in a new pane (`$EDITOR` at line:col for text,
  pager otherwise); system app only from the menu."
- Keyboard: "Extend the existing hints mode (`Alt+F` / `F3` / leader `f`): label opens the menu,
  `Shift`+label copies, `Tab` toggles insert mode."
- `OSC 8`: "Yes: record which screen cells each hyperlink covers so they can be clicked and
  labelled."
- Remote panes: "Copy, or open a new pane on that same remote (editor/pager there); never open
  locally."

## 3. What exists (origin/main `bfe14a0`)

| Piece | Where | Today |
|-------|-------|-------|
| URL detection | `src/vt/url_detect.rs` (`VtParser::url_span_at`) | `http`, `https`, `file://`, `mailto` text, soft-wrap aware |
| Click / right click | `src/input/url_mouse.rs` | left click opens, right click -> `Action::UrlMenu(Open)` |
| Menu | `src/wm/url_open.rs`, `src/ui/url_menu_ui.rs` | installed browsers + Copy URL; keys `Up/Down/j/k/Enter/1..9/Esc` |
| Opener | `src/url_open.rs` | `validate_open_url`, argv only, no shell, `BILTERM_NO_BROWSER` |
| Hints | `src/vt/detect.rs::detect_visible_hints`, `src/pane/modes.rs` | finds URLs, paths, IPv4, git SHAs; accept = yank + insert only |
| OSC 8 | `src/vt/scan_osc_dcs.rs` | URI list only (`osc8_links`, cap 1024); no cell positions |
| Pane cwd | `VtParser::reported_cwd` (OSC 7) | path kept, **host dropped** |
| Origin | `WindowManager::pane_origin` | `Local/Ssh/TmuxLink/AttachClient/RemoteDaemon/Other` |

Gaps:

1. Plain paths (`src/main.rs:42:7`, `./build.log`, `~/notes.md`) cannot be clicked or opened.
2. `OSC 8` link text is not clickable unless the text itself is a URL.
3. Keyboard opening needs copy mode + cursor + `:open-url`.
4. **Safety bug:** `file://` goes straight to `xdg-open` / `open` / `rundll32`. A `.desktop`
   file, an `.app` / `.command` bundle, a script or a `.jar` can be launched by the opener. The
   host part of `file://host/...` and the pane's origin are ignored, so a path printed by a remote
   program is opened on the local machine.

## 4. Design

### 4.1 Link model

```rust
pub enum LinkTarget {
    Url(String),                                   // http, https, mailto
    Path { raw: String, line: Option<u32>, col: Option<u32> }, // as printed
    Osc8 { uri: String, text: String },            // real target + visible text
}
pub struct LinkSpan { start: (u16, u16), end: (u16, u16), target: LinkTarget }
```

`VtParser::link_span_at(row, col)` replaces `url_span_at` as the single hit test, in priority
order: `OSC 8` span, URL, path. `detect_visible_hints` reuses the same detectors so hints, clicks
and commands never disagree. `file://` URLs become `Path` after the host check (4.3).

### 4.2 Path detection and resolution (`src/links/path.rs`, pure, no I/O except `resolve`)

- Token rules: today's `is_path_token`, plus a trailing `:LINE` or `:LINE:COL` (also
  `(LINE,COL)` and `", line N"` from Python tracebacks), trailing `.,;:)` stripped.
- Resolution order: absolute; `~/` -> `$HOME`; relative -> pane cwd (OSC 7, then the child's cwd
  from `/proc/<pid>/cwd` on Linux / `proc_pidinfo` on macOS); if missing, retry without a git
  diff prefix `a/` / `b/`.
- A **local** path counts as a link only if it exists after resolution (one `symlink_metadata`
  per candidate; hints cap the scan at 256 candidates). Unknown cwd + relative path: not a link,
  status line says why.
- The resolved path is always absolute and canonical, so it never starts with `-` and is passed
  as one argv element.

### 4.3 Safety (`src/links/safety.rs`, pure + unit tested per platform table)

`classify(path, meta) -> FileClass { Dir, Text, Binary, Launchable(reason), Special }`:

- `Launchable` (never handed to the system opener): unix exec bit on the canonical target;
  extensions `.desktop .sh .bash .zsh .fish .py .pl .rb .php .jar .appimage .run .bin .exe .com
  .bat .cmd .ps1 .psm1 .vbs .vbe .js .jse .wsf .wsh .msi .msp .lnk .url .scr .cpl .hta .reg
  .app .command .tool .workflow .terminal .scpt .pkg .mpkg`; macOS bundle directories.
- `Special`: device, fifo, socket. Refused everywhere except Copy.
- `Text` vs `Binary`: first 8 KiB has no NUL and is valid UTF-8 (lossy ratio check).
- Symlinks are classified by their target; the menu shows the target when it differs.

Rules:

1. "Open with default app" is offered only for `Text`, `Binary` (not launchable) and `Dir`
   (as "Show in file manager"). Refusals say which rule fired.
2. `file://host/path` opens only when host is empty, `localhost`, or this machine's hostname;
   otherwise it is a remote path (4.6).
3. `OSC 8` link text may lie: the menu always shows the real URI first. A left click on an
   `OSC 8` link whose text differs from its URI opens the menu instead of the target.
4. URI schemes other than `http`, `https`, `mailto`, `file` (e.g. `vscode://`, `ssh://`) are
   Copy-only.
5. Unchanged from URL-01: no shell, user gesture required, API opens behind the write gate.

### 4.4 Actions and the link menu

`UrlMenu` generalises to `LinkMenu` (`:url-menu` stays as an alias). Menu rows by target:

| Target | Rows (first = Enter / plain click default) |
|--------|-------------------------------------------|
| URL | today's rows (browsers, Copy URL) |
| Text file | Open in editor pane, Open in pager pane, Open with default app, Show in file manager, Copy path, Insert path |
| Binary file | Open with default app, Show in file manager, Copy path, Insert path |
| Launchable / special | Copy path, Insert path (+ greyed reason row) |
| Directory | New pane here, `cd` here (prompt insert, not executed), Show in file manager, Copy path |
| Remote path | Open in editor/pager pane on that remote, Copy path, Insert path |
| Other `OSC 8` scheme | Copy URI |

New `Action::OpenPath { path, line, col, how: OpenHow }` with
`OpenHow = Editor | Pager | App | Reveal | NewPaneHere | Copy | Insert`.

- Editor: `[links] editor`, else `$VISUAL`, else `$EDITOR`, else the built-in editor window
  (`spawn_editor_pane` + `EditorState::open_file`). Position syntax from a small table
  (`vi/vim/nvim/nano/micro/emacs/kak`: `+LINE`; `hx`, `code -g`: `path:LINE:COL`); unknown
  editors get the path only. The editor value is split on whitespace, never run through a shell.
- Pager: `[links] pager`, else `$PAGER`, else `less`.
- Panes open with `split_focused` + `CompositePane::spawn` (same pattern as `spawn_dos_pane`) with
  the file's directory as cwd; the pane closes on exit like other program panes.
- App / Reveal: `xdg-open` / `open` (`open -R` for reveal) / `explorer` (`/select,` for reveal),
  only after `classify` allows it; `BILTERM_NO_BROWSER=1` also blocks these.

### 4.5 Keyboard: hints mode

- `Alt+F`, `F3`, leader `f`, `:hints` unchanged as entry points. All work on the Linux console
  (`Alt+F` arrives as `ESC f`); no `Ctrl+Alt` chord is required.
- New default action **Open**: typing a label opens the link menu anchored at that hint.
  `Shift`+label copies the target. `Tab` toggles to **Insert** (today's yank + insert); the status
  line shows the current mode. `[links] hints_default = "open" | "insert"`.
- Hint kinds without a link target (IPv4, git SHA) keep insert behaviour in both modes.
- `push_hint_char` stops lowercasing; uppercase labels mean `Shift`.

### 4.6 Remote panes and the thin client

- Origin `Ssh`: "Open in editor/pager pane on that remote" spawns a new ssh pane to the same
  target (`spawn_ssh_pane`) running the editor/pager. The remote command is built from validated
  parts with POSIX single-quote escaping; paths with control characters are refused. No existence
  check is possible locally, so the menu says "(not checked)".
- `TmuxLink`: `tmux new-window` on the linked session through the existing remote tmux manager.
- `AttachClient`, `RemoteDaemon`, `Other`: Copy / Insert only.
- OSC 7 keeps the host part, so a remote shell's cwd is never mistaken for a local one.
- Thin client (`--thin`, `--remote`): editor/pager panes run on the host, which is where the file
  is. App / Reveal run on the client only when the transport is a local socket on the same
  machine; with `--remote` they are not offered.

### 4.7 OSC 8 cell spans

The framer dispatches each OSC between engine feeds (`src/vt/scan.rs`), so the engine cursor is
current when `OSC 8` arrives.

- Open (`OSC 8 ; params ; URI`): record `start = (abs_row, col)` from the cursor.
- Close (empty URI) or a new open: record `end`, and the visible text of the range.
- Store `Osc8Span { uri, id, start_abs, end_abs, text }` per screen (primary / alternate),
  bounded at 1024 spans and 2048-byte URIs (existing limits).
- Lookup checks that the current cells still hold `text`; a mismatch drops the span (handles
  overwrite, clear and reflow without tracking every erase).
- Spans with the same `id` are joined (hyperlinks split across rows).
- `ghostty-vt` feature: use the engine's own hyperlink data if available, same `LinkSpan` output.

### 4.8 Surfaces (`UNI-R01`)

| Capability | Mouse | Keys | Command | API |
|------------|-------|------|---------|-----|
| Link menu | right click | hints label; menu keys | `:link-menu [target]` (`:url-menu` alias) | `wm.command`, MCP |
| Open path | menu row; left click when `path_click = "open"` | hints label + Enter | `:open-path <path>[:L[:C]] [editor\|pager\|app\|reveal\|here\|copy\|insert]` | `wm.command`; `app`/`reveal` behind write gate |
| Hints open/insert | n/a | `Alt+F`/`F3`/leader `f`, `Tab` | `:hints [open\|insert]` | `wm.command` |
| Copy target | menu row | `Shift`+label | `:link-menu copy` | `wm.command` |

`bilterm ctl wm.command ':open-path …'` and MCP `bilterm_colon_command` cover CLI/MCP. Palette entries,
completion, help lines and `every_action_is_reachable_from_keymap_colon_or_rpc` updated per the
AGENTS.md checklist.

### 4.9 Config (`[links]`, new)

```toml
[links]
path_click = "select"      # left click on a path: "select" (today) | "open" | "off"
hints_default = "open"     # "open" | "insert"
editor = ""                # overrides $VISUAL / $EDITOR; "builtin" = bilterm editor window
pager = ""                 # overrides $PAGER
```

`[browser] url_click = "off"` keeps turning off right-click menus for URLs; paths follow
`path_click`.

## 5. Tests

- `src/links/path_tests.rs`: token table (line/col forms, tracebacks, punctuation, `a/` `b/`),
  resolution with a temp dir and fake cwd, missing cwd.
- `src/links/safety_tests.rs`: every launchable extension, exec bit, symlink to launchable,
  fifo, text/binary sniffing, `file://` host rules.
- `src/vt/osc8_span_tests.rs`: open/close, wrap, same-id join, overwrite invalidation, alt screen,
  caps.
- `tests/link_surfaces.rs`: right click, hints label, `:link-menu`, `:open-path`, RPC and MCP reach
  the same `Action` and state; write gate refuses `app`/`reveal` over the API; opener seam
  (`set_url_opener`) records argv instead of launching.
- `tests/link_remote.rs`: ssh-origin pane offers remote open and never calls the local opener;
  thin `--remote` hides App/Reveal.
- Manual: Linux text console (Raspberry Pi) `Alt+F` / `F3` / leader `f`; `ls --hyperlink=auto`,
  `rg --hyperlink-format=default`, `gcc -fdiagnostics-urls=always`.

## 6. Delivery (one PR each, in order)

1. **Safety + paths (local):** `src/links/{path,safety}.rs`, `file://` routed through `classify`
   (fixes gap 4 for URLs too), `LinkMenu`, `OpenPath`, editor/pager panes, `[links]`, surfaces,
   user guide chapter 18 update.
2. **Hints open mode:** 4.5.
3. **OSC 8 spans:** 4.7 + menu real-target row + left-click rule.
4. **Remote + thin client:** 4.6, OSC 7 host.

## 7. Open questions

- Should `path_click = "open"` become the default after PR 1 ships (left click on an existing
  path opens the editor pane)? Draft keeps today's select-only.
- Windows: `.js`/`.vbs` are in the launchable list because Windows Script Host runs them; is any
  extra Windows list (e.g. `PATHEXT`) wanted?
