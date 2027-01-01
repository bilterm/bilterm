# Chapter 18: Mouse Selection, URLs and File Paths

This chapter covers selecting text with the mouse in a pane, and what happens when you click a URL or a file path.

## Selecting text

| Gesture | Result |
|---------|--------|
| Drag with the left button | Stream selection, staged on release. With `copy_on_select = true` (default) it is copied to the clipboard right away. |
| Double click | Select the word under the pointer. |
| Triple click | Select the line under the pointer. |
| `Alt` + drag | Rectangular (block) selection. |
| `Shift` + click | Extend the current selection to the pointer. |
| `Enter`, `y`, `Ctrl+C` | Copy the staged selection (needed when `copy_on_select = false`). |
| `Esc` | Clear the selection. |

A selection that crosses a soft-wrapped row (a long line the terminal wrapped at the pane edge) copies as one line: no newline is inserted where the terminal wrapped it. Rows that really end in a newline are still joined with a newline.

### Programs that use the mouse

When the program in a pane turns on mouse reporting (vim with `mouse=a`, htop, tmux, many TUIs), plain clicks and drags go to that program. Hold `Shift` (or `Alt` for a block) to select in bilterm instead. Which modifiers do this is set by `mouse_select_override` (`shift_alt`, `shift`, `alt`, `off`). The same rule applies to URL clicks below: inside a mouse-reporting program, `Shift`+click a URL to select and open it.

## Clickable URLs

bilterm finds `http://`, `https://`, `file://` and `mailto:` URLs in the visible pane text.

| Gesture | Result |
|---------|--------|
| Left click on a URL | Selects the whole URL and opens it in your default browser. |
| Right click on a URL | Highlights the whole URL and opens a small menu: **Open** (your default browser or mail program), **Open in** each installed browser, [**Open with…**](#open-with), **Copy link**. A `file://` URL gets the [file menu](#the-file-menu) instead. |
| `Ctrl` + left click on a URL | Copies the URL to the clipboard (unchanged). |
| Drag that starts on a URL | A normal drag selection. Nothing is opened. |
| Double / triple click on a URL | Word / line selection. The browser opens once, from the first click. |

What counts as the URL:

- A URL that wraps onto the next row is detected whole, and the selection covers every row it touches. Copy it with `Enter`, `y` or `Ctrl+C` and you get one line.
- Trailing sentence punctuation is dropped: in `(see https://example.com/a).` the URL is `https://example.com/a`.
- Brackets are kept only when balanced inside the URL, so `https://en.wikipedia.org/wiki/Rust_(programming_language)` keeps its closing paren.
- The URL ends at a space, a quote, `<`, `>`, a backtick or any non-ASCII character.

The URL menu is keyboard driven too: `Up`/`Down` (or `j`/`k`) move, `Enter` runs the selected row, `1`..`9` run a row directly, `Esc` or a click outside closes it.

### Installed browsers

The menu lists browsers found on the machine where the browser will open:

- Linux and other Unix: well-known programs on `PATH` (`firefox`, `google-chrome`, `chromium`, `brave-browser`, `microsoft-edge`, `vivaldi`, `opera`, `librewolf`, `epiphany`, `konqueror`, `qutebrowser`).
- macOS: well-known apps in `/Applications` or `~/Applications` (Safari, Firefox, Google Chrome, Chromium, Brave Browser, Microsoft Edge, Arc, Vivaldi, Opera, Orion), opened with `open -a`.
- Windows: well-known install paths under `Program Files`, `Program Files (x86)` and `%LOCALAPPDATA%` (Edge, Firefox, Chrome, Brave, Vivaldi, Opera).

The default browser is opened with `xdg-open` (Linux), `open` (macOS) or `rundll32 url.dll,FileProtocolHandler` (Windows). `mailto:` links offer **Open**, **Open with…** and **Copy link**, but no browsers.

### Commands

Every gesture has a command, so the same thing works from the keyboard, the palette, `bilterm ctl` and MCP (`wm.command`):

| Command | Does |
|---------|------|
| `:open-url` | Open the selected URL, or the URL under the copy-mode cursor, in the default browser. |
| `:open-url firefox` | The same, in an installed browser by id (`firefox`, `chrome`, `chromium`, `brave`, `edge`, `safari`, `vivaldi`, `opera`, ...). |
| `:open-url [browser] <url>` | Open a given URL. `default` names the default browser. |
| `:link-menu [url]` | Open the menu for the selected link (or the given one). `:url-menu` is an alias. |
| `:link-menu next` / `prev` / `pick [N]` / `close` | Drive the menu. |
| `:link-menu copy` | Copy the URL or path of the open menu, else the one under the copy-mode cursor. |

`:linkmenu` and `:urlmenu` also work. Over the API (`wm.command`, MCP) opening a browser is a host-side effect, so `:open-url` is refused unless `[api] allow_config_write = true`, like `:web external`. Without it the link menu can only be closed or its target copied. See [API and MCP callers](#api-and-mcp-callers).

### Settings

In `config.toml`:

```toml
[browser]
# What a left click on a URL does: "open" (select and open, default), "select" (select only), "off".
url_click = "open"
# "none" (a plain click acts on URLs, default) or "shift" (only Shift+click does).
url_click_modifier = "none"
# Browser a click opens with: an id from the menu ("firefox", "chrome", ...); empty = system default.
url_browser = ""
```

`url_click = "off"` also turns off the right-click URL menu (right click on a URL pastes again). `url_click_modifier` applies to file paths too. `BILTERM_NO_BROWSER` set in the environment stops bilterm from launching any browser, any default app and the file manager (the status line reports the error).

### Thin client and remote hosts

With `bilterm --thin` or `bilterm --remote HOST`, the browser opens on the machine you are sitting at, not on the host:

- The thin client tells the host which browsers it has (`ClientInfo.browsers`) and offers the `open_url` capability.
- Your click is applied by the host as usual (selection, menu), then the host sends an `OpenUrl` message to the client that clicked. The client checks the URL again and opens it with its own default browser or one of its own detected browsers. A browser id from the host only selects from the client's own list; it is never run as a program name.
- The client opens a URL only within 10 seconds of a click or key press you made, so a host can never open browser windows on its own.
- An older thin client without `open_url` gets a status message instead, and nothing opens on the host. Select the URL and copy it.
- Only a thin client on the host's own machine (`--thin`, it offers `open_path_local`) may open files. With `--remote`, or with an older client, the file menu has no **Open with default app**, **Open with…** or **Show in file manager** row, and `file://` URLs are refused.
- Editor panes, pager panes and new panes always run on the host.

`bilterm attach` (the per-pane attach client) does not open URLs or files.

## File paths

### What is recognised

In a local pane a path is a link only when the file exists. In a remote pane the local disk is never looked at.

- Paths with a directory: `/abs/file`, `./file`, `../file`, `~/file`, `src/main.rs`. Names may use letters and digits of any script and `.`, `_`, `-`, `+`, `@`, `[`, `]`.
- A position may follow: `file:12`, `file:12:5`, `file(12,5)`, `file(12):`.
- A bare file name counts only with a line number: `main.rs:42`.
- Python traceback frames (`File "my dir/x.py", line 12`), Java frames (`(Foo.java:12)`) and quoted `"app/x.py", line 12`.
- A leading `a/` or `b/` from a diff is dropped when the directory has no such entry.
- Windows: backslash and drive paths too. Network and device paths are refused.

A URL wins over a path on the same text.

To give a path yourself, use `:open-path` or `:link-menu`, or select it first. Spaces are kept there.

### How a relative path is resolved

1. An absolute path is used as it is.
2. `~/` is your home directory on the machine bilterm runs on.
3. Anything else is joined to the working directory of the source pane (from `OSC 7`, else the running process, else a `cd` bilterm saw).

The source pane is the one with the keyboard, for `:open-path` and `:link-menu` alike. While the quick terminal is open, that is the quick terminal. An API caller without `[api] allow_quick_terminal_write` gets the workspace pane instead, and while the quick terminal is open the keys it sends are refused and it cannot paste into it. Hints asked for by a key belong to the pane that has the keyboard; hints asked for by an API command use the source pane.

If the pane's directory is unknown, the open is refused and you are asked for an absolute path. bilterm never guesses with its own directory. Symlinks are followed, and the file that was found is the one that is checked and opened.

### Gestures

| Gesture | Result |
|---------|--------|
| Left click on a path | With `path_click = "select"` (default), selects the whole path. With `"open"`, also runs the default action. With `"off"`, paths are not special. |
| Right click on a path | Highlights the whole path and opens the file menu (not with `path_click = "off"`). |

Inside a program that uses the mouse, hold `Shift`. From the keyboard, use [keyboard hints](#keyboard-hints), or put the copy-mode cursor on the path and run `:link-menu`. Menu keys are the same as for URLs (`Up`/`Down`, `j`/`k`, `Tab`, `Enter`, `1`..`9`, `Esc`, `q`).

The highlight lasts as long as the menu is open. It copies nothing, and a selection you had before comes back when the menu closes.

### The file menu

The rows depend on what the file is. The first row is also the default action of `:open-path` and of a click with `path_click = "open"`.

| File | Rows, in order |
|------|----------------|
| Directory | New pane here, cd here, Show in file manager, Copy path |
| Text file | Open in editor pane, Open in pager pane, Open with default app, Open with…, Show in file manager, Copy path, Insert path |
| Binary file | Open in pager pane, Open with default app, Open with…, Show in file manager, Copy path, Insert path |
| Launchable text file | Open in editor pane, Open in pager pane, Copy path, Insert path |
| Other launchable file or bundle | Copy path, Insert path |
| Device, fifo or socket | Copy path, Insert path |

A file is text when its first 8 KiB hold no NUL byte and are mostly valid UTF-8. The last two rows of the table have no default action.

On Windows, a name with `,` or `=` has no default app or file manager row, because `explorer` would read it as two arguments.

### Open with…

Lets you choose the application for a file or a URL:

- Linux: the menu turns into a list of the installed applications that say they open that type of file or URL (from their `.desktop` files; at most 15). Programs that run in a terminal are left out. A text file of any type also gets the plain-text editors. Associations you added by hand in a file manager (`mimeapps.list`) are not read.
- macOS: the system application chooser.
- Windows: the system "Open with" dialog, for files only. A URL still has a row for each installed browser.
- Thin client on the host's own machine: a file is offered the client's browsers. A URL has them in the menu already.

It follows the same rules as **Open with default app**: launchable files, directories and files from remote panes do not have the row.

### Launchable files

A launchable file never reaches the system opener (no default app, no file manager, no `file://` open). A file is launchable when any of these holds:

- Its extension is on the list: `desktop`, `sh`, `bash`, `zsh`, `fish`, `csh`, `ksh`, `py`, `pyw`, `pyz`, `pyzw`, `pyc`, `pl`, `rb`, `php`, `jar`, `jnlp`, `appimage`, `run`, `bin`, `exe`, `com`, `bat`, `cmd`, `ps1`, `psm1`, `vbs`, `vbe`, `js`, `jse`, `wsf`, `wsh`, `ahk`, `msi`, `msp`, `msix`, `msixbundle`, `appx`, `appxbundle`, `appinstaller`, `application`, `appref-ms`, `lnk`, `url`, `pif`, `scr`, `cpl`, `msc`, `scf`, `chm`, `hta`, `reg`, `settingcontent-ms`, `library-ms`, `search-ms`, `diagcab`, `xll`, `app`, `command`, `tool`, `workflow`, `terminal`, `scpt`, `pkg`, `mpkg`, `dmg`, `inetloc`, `fileloc`, `webloc`, `mobileconfig`, `deb`, `rpm`, `flatpakref`, `snap`, `kdelnk`.
- On Windows, its extension is in `PATHEXT`.
- On Linux and macOS, it has an executable bit.
- Its content starts like a program: ELF, Mach-O, Java class or Java archive, or a binary Windows program.
- It is a macOS bundle directory (`.app`, `.workflow`, `.pkg` and similar).

The status line names the rule, for example `Open path: 'app' is not allowed for a launchable file (extension .sh): /w/x.sh`. Other refusals name the class the same way (`a binary file`, `a directory`, `a special file (device, fifo or socket)`).

### `:open-path`

```
:open-path <path>[:line[:col]] [default|editor|pager|app|with|reveal|here|copy|insert]
```

A final word from that list is read as the verb. Put quotes around a path that begins or ends with a space. `with` is [Open with…](#open-with). `here` opens a new pane in a directory. `reveal` shows the file in the file manager (on Linux it opens the containing directory).

### Editor and pager

The editor is `[links] editor`, else `$VISUAL`, else `$EDITOR`, else the built-in editor. The value `builtin` always uses the built-in editor. The pager is `[links] pager`, else `$PAGER`, else `less`.

An editor or pager pane runs the program directly, without a shell, in a new pane beside the current one, in the file's directory. The program is a name found in an absolute `PATH` entry, or an absolute path.

| Editor | Position passed as |
|--------|--------------------|
| `vi`, `vim`, `nvim`, `nano`, `micro`, `emacs`, `kak` | `+LINE file` |
| `hx` | `file:LINE:COL` |
| `code` | `-g file:LINE:COL` |
| built-in | cursor at line and column |
| any other | the file only |

The pager gets `+LINE` only when it is `less`.

Two more refusals protect the file name:

- A name that ends in `:<digits>` opens only in `vi`, `vim`, `nvim`, `nano`, `micro`, `emacs`, `kak` or the built-in editor. Other editors could read the digits as a line number and open a different file. Use the pager.
- On Windows, a `.cmd` or `.bat` editor or pager is run by `cmd.exe`, so a file name with any of `& | < > ^ % " ! ( ) , ; =` is refused. This applies when any word of the command ends in `.cmd` or `.bat`, or the program is `cmd`. Use the pager (if it is not a batch file) or copy the path.

### Insert

Insert types the path at the pane's prompt, or into its shell. It never presses Enter. A directory is inserted as `cd <path> `. A remote pane gets the path as written, without `cd`.

The path goes in bare when no shell reads anything into it, else quoted. A leading `~/` stays outside the quotes. Insert is refused when:

- the name cannot be quoted so that every likely shell reads it the same way. On Linux and macOS that means `'`, `\`, `!` or a curly quote. On Windows and in remote panes only letters, digits, spaces and a few punctuation marks are accepted.
- a full-screen program is running, because the keys would be commands to it.
- the pane is read only or at a password prompt.

Use Copy path in those cases.

### Remote panes

A pane on another machine offers only Copy path and Insert path, on the text as written.

### Keyboard hints

`F3`, `Alt+F` with an empty prompt, the leader key then `f`, or `:hints` puts a label on every URL, path, IPv4 address, git commit id and path-like word on the screen. No mouse and no new chord is needed.

| Key | Effect |
|-----|--------|
| a label | `OPEN` mode: a URL or path opens its link menu; anything else is inserted at the prompt and copied. `INSERT` mode: the text is inserted and copied |
| `Shift` + label | Copy only. A URL or path gives what the menu's Copy path or Copy row would give |
| `Tab`, `Shift+Tab` | Switch between `OPEN` and `INSERT` |
| `Up`, `Down` | Move the selection |
| `Enter` | Act on the selected hint in the current mode |
| `Backspace` | Take back a typed letter |
| `Esc`, `Ctrl+C`, `Ctrl+G`, or the key that opened hints | Leave hints |

Only a plain or `Shift` character is a label. Other `Ctrl` or `Alt` chords do nothing while hints are up.

`:hints open` and `:hints insert` start in that mode, or switch the mode of the hints shown. The default mode is `[links] hints_default`.

The status line shows the mode, the selected label and whether it is a `link` or `text`. A link hint is underlined with a yellow badge; a text hint has a grey badge and no underline. On a console that shows neither, read the status line.

`COPY` appears in the status line while a typed label holds an uppercase letter. A one-letter label acts at once, so `COPY` shows only for a letter that needs a second one. With more than 26 hints, a letter that also begins two-letter labels only selects its hint: press `Enter` to act on it.

A path is a link only if it exists (in a remote pane, or for an API caller without the write gate, it is taken as written). The scan is bounded: it looks up at most 256 paths, gives at most 702 labels, leaves a word after 64 characters that start no path, and probes at most 65,536 characters of one screen. A right click still finds a path past those limits.

### `[links]` settings

```toml
[links]
# Left click on a path: "select" (default), "open", "off".
path_click = "select"
# What a hint label does: "open" (default) or "insert".
hints_default = "open"
# Editor command. Empty: $VISUAL, $EDITOR, built-in. "builtin": built-in.
editor = ""
# Pager command. Empty: $PAGER, then less.
pager = ""
```

`editor` and `pager` values are split on whitespace. There is no quoting, so a program path or argument with a space cannot be given. You can change `[links]` with `:set` or in the config file. API and MCP callers can never change it.

## API and MCP callers

The same rules hold for keys sent with `pane.send_keys`: a typed command or a menu key opens nothing that the command itself could not.

| Request | Without `[api] allow_config_write` | With it |
|---------|------------------------------------|---------|
| `:open-path ... copy` / `insert` | Allowed, on the raw text. The path is not resolved or looked up. | Resolved and checked, as for you |
| `:open-path` with any other verb, or none | Refused | Allowed, same rules as for you |
| `:link-menu` (open), `next`, `prev` | Refused | Allowed |
| `:hints`, `:hints insert` | Allowed, always `INSERT` mode; every path counts as a link and none is looked up | Allowed, same rules as for you |
| `:hints open` | Refused | Allowed |
| Hint keys sent while hints it did not make are shown | Refused; `Esc` and the hints toggle leave hints | Allowed |
| `:link-menu close` | Allowed | Allowed |
| `:link-menu copy [target]` | Allowed, raw text | Allowed |
| `:link-menu pick` (every row, Copy too) | Refused | Allowed |
| `:open-url`, `:web external` | Refused | Allowed |
| `:set links.*` | Refused | Refused |

The built-in editor opens only files inside the workspace for API callers.

## Security

- The URL is always passed as a single argument to the opener; no shell is involved, so `&`, `;`, `$(...)` in a URL are just characters.
- A `file://` URL must name this machine (empty host, `localhost` or its host name). bilterm decodes it, checks the file as above, and passes the opener the URL of exactly that file. Launchable and special files are refused, and so is a `file://` URL from a remote pane. A thin client checks it again.
- No file reaches the system opener without this check.
- Only `http`, `https`, `file` and `mailto` URLs are opened. URLs with spaces, quotes or control characters, URLs starting with `-`, and URLs over 8 KiB are refused.
- A path with control, invisible or direction-changing characters (zero-width and bidirectional format characters, line and paragraph separators, the byte order mark, Unicode tag characters) is refused for every action. A `file://` URL that names such a path, also percent-encoded, is not opened; its link menu can only copy the URL. A URL that itself contains such a character is not opened, and no link menu is offered for it.
- The link menu closes when its pane is removed or its session is replaced or left.
- Program output alone never opens a browser or a file: an open needs your click, key, command, or an allowed API call.
- An API caller without `[api] allow_config_write` cannot open or steer the link menu, so it cannot put a link under your next `Enter`.
- A hint list made for such a caller stays in `INSERT` mode for everyone, so your next label key does not open a menu it arranged. Leave hints and enter them again to open links.
- Such a caller's hint keys (labels, `Up`, `Down`, `Enter`, `Tab`) are refused on a list it did not make. It can leave hints, and by command it can switch them to insert mode; neither opens anything.

## Limits

- Detection looks at the visible rows only. A URL that starts above the top of the view is found once it is scrolled fully into view.
- `OSC 8` hyperlinks: the VT engine (`vt100-ctt`) does not record which cells an `OSC 8` link covers, so clicking the link text opens it only when the text itself is a URL. `:links` still copies the most recent `OSC 8` target.
- Detected paths cannot contain spaces (the quoted file name of a Python traceback is the exception).
- A wrapped path whose first row has scrolled off is seen as its visible part.
- An `ssh` typed in a local pane is not seen as remote, so a relative path printed by the remote host resolves against the local directory.
- A file can be swapped between the safety check and the moment the system opener reads it.
- An editor or pager applies its own features to the file (vim modelines, `LESSOPEN`).
- On Windows, an editor or pager that is a batch file (`.cmd`, `.bat`) starts in the opened file's directory, and `cmd.exe` looks in the current directory before `PATH`. A batch file that calls a helper by bare name could run a file of that name from that directory. Prefer an `.exe` as the editor or pager.
- Insert types into whatever program is at the prompt on the normal screen.
- `PAGER=cat` on a short file gives a pane that closes at once.
- `OSC 8` hyperlinks and paths in remote panes (beyond copy and insert) are not covered yet.
