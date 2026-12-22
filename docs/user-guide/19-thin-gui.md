# Chapter 19: The Thin GUI (`--thin-gui`, `gui_ui_mode`)

The thin GUI is a native window that is a **thin client of the per-user host `main`**, the same
host the terminal thin client attaches to (chapter 15, "Thin mode"). The window owns no shells:
close it, `kill -9` it or log out of the desktop session that drew it, and every terminal keeps
running in the host; open the window again (or run `bilterm` in a terminal) and you are back on the
same screen with the same processes.

The in-process GUI (`bilterm -G`, desktop launchers) is still the default. The thin GUI is opt-in
while it soaks; the default for GUI launches flips only after that soak, and `--in-process` stays
available as the fallback for at least two releases after the flip.

## 1. Starting it

| Launch | GUI |
|---|---|
| `bilterm --thin-gui` (alone or with `-c FILE`, any `gui_ui_mode`) | thin GUI |
| `bilterm -G`, `bilterm --gui`, `bilterm -G -c FILE`, `BILTERM_GUI=1 bilterm`, a desktop launcher (bare GUI launch) | `gui_ui_mode` from `config.toml`: `"thin"` = thin GUI, `"in-process"` = in-process GUI; empty, missing or any other value = the in-process GUI (today's default), with no warning |
| `bilterm -G --in-process`, `bilterm --thin-gui --in-process` | in-process GUI, whatever `gui_ui_mode` says (`--in-process` always wins) |
| `bilterm --thin-gui` with `--socket PATH`, `--session NAME`, `--window wN:SESSION`, `--pane LIST` and/or `--ro` | thin GUI attached to that host socket and limited to that scope (section 1.1) |
| `bilterm -G` with a session flag or subcommand (`-s NAME`, `new`, `-n`, `-B`, `-a`, `--fresh`, ...) or with `--remote` / `--socket` (without `--thin-gui`) | in-process GUI, as before |
| `bilterm`, `bilterm --tui` | the terminal UI (`ui_mode`, chapter 15); `gui_ui_mode` never changes it |

To make the thin GUI permanent for desktop launches and `-G`, put this in `config.toml`:

```toml
gui_ui_mode = "thin"     # "" (default) or "in-process" keep the in-process GUI
```

`gui_ui_mode` and `ui_mode` are independent: `ui_mode` picks the terminal UI of a bare `bilterm`,
`gui_ui_mode` picks the GUI of a bare GUI launch. Values ignore case and surrounding blanks.

**Fallback.** If the thin GUI misbehaves, start `bilterm -G --in-process` (one launch) or set
`gui_ui_mode = "in-process"` (or remove the line). The thin GUI never starts an in-process GUI on
its own: when it cannot reach the host, finds a host that is too old, or cannot open its window, it
says why on stderr and exits non-zero (1, or 3 for a host that is too old or refuses the client).
When the thin GUI was picked by `gui_ui_mode`, that message also names the `--in-process` fallback.
A desktop launcher has no visible stderr; run the same command from a terminal to read it.

### 1.1 Scoped and read-only windows

With `--thin-gui`, the scope flags of `bilterm attach` and the terminal thin client (chapter 15)
work in the window too: `--session NAME` shows one session, `--window wN:SESSION` one window,
`--pane LIST` (with `--session`) only those panes, and `--ro` attaches read-only. The host checks
the scope, so the window cannot reach anything outside it. `--socket PATH` attaches to that host
socket instead of finding or starting host `main` (nothing is started for you).

```sh
bilterm --thin-gui --session ops            # one session in its own window
bilterm --thin-gui --window w1:ops --ro     # watch one window, no input
```

A bad combination (`--pane` with `--window`, a missing value) and `--remote` are usage errors (exit
2); for a remote host use the terminal thin client.

## 2. Platforms

- **Linux (X11).** Needs an X display (`DISPLAY`; XWayland works). Fonts come from this machine's
  `config.toml`, rasterized at the display's `Xft.dpi` (96 when unset). The window waits on the X
  connection and the host link together, so it uses no CPU while nothing changes.
- **macOS.** A native AppKit window with the in-process GUI's CoreText renderer. The Retina backing
  scale is the DPI (72 x scale). Manual QA on Apple silicon and Intel Macs is still pending; please
  report anything odd (and use `--in-process` meanwhile).
- **Windows.** Not available yet: the attach link needs a named-pipe transport first. On Windows
  `gui_ui_mode` is ignored and every GUI launch is the in-process GUI.

## 3. Keys that stay in the window

Everything you type goes to the host, exactly as in the in-process GUI, except these chords, which
the window handles itself and never sends:

| Action | Linux (X11) | macOS |
|---|---|---|
| Font zoom in | `Ctrl+=` / `Ctrl++` | `Cmd+=` |
| Font zoom out | `Ctrl+-` | `Cmd+-` |
| Reset zoom | `Ctrl+0` | `Cmd+0` |
| Zoom with the wheel | `Ctrl+wheel` | `Cmd+wheel` or `Ctrl+wheel` |
| Paste this machine's clipboard text | (keys go to the host as in the in-process GUI) | `Cmd+V` |
| Detach (close the window) | close the window | `Cmd+Q` or close the window |

Font zoom is **client-local**: 10 % steps between 50 % and 300 % of the configured size, for this
window only. Another window or terminal attached to the same host keeps its own size. After a zoom
the window tells the host its new cell size and grid, and the host re-lays out panes for it.

Closing the window asks first (`confirm_quit`); a host older than this window closes without asking. Detaching never stops the host. `:quit` detaches too; `:quit --end` ends the host and every
terminal (same as the terminal thin client).

## 4. `:font` and `:fontsize` typed at the host

`:font FAMILY` and `:fontsize +|-|reset` change the host's font. A thin GUI window receives
them as a **font notice** and applies the new family, base size and zoom to its own font, so typing
`:fontsize +` in the window behaves like it does in the in-process GUI. A later local zoom
(`Ctrl`/`Cmd` chord or wheel) adjusts the window again until the next notice. Terminal thin clients
ignore the notice (their font belongs to your terminal emulator).

Not in this version: per-pane and per-panel font scale. In the thin GUI the whole window uses one
font size.

## 5. Pixel surfaces

Scenes that the in-process GUI paints in pixels are rendered by the host and sent to the window as
**pixel surfaces**, at the window's own cell size in pixels (so they stay sharp after a zoom):

- canvas scenes (`:browser`, `:video` and other canvas panes), Tektronix graphics, and the agent
  traffic textures;
- clipped cell by cell under floating windows, dialogs and drawers (the host sends the covered
  rectangles), instead of hiding every picture while an overlay is open;
- offset while a pane smooth-scrolls, so pictures move with their rows.

Images from programs (Kitty graphics) reach the window the same way. A scene that does not fit the
limits below is shown as cells instead, with no error.

Limits per window (a `gui_pixels` link; both the host and the window enforce them):

| Limit | Thin GUI | Terminal thin client |
|---|---|---|
| One surface | 32 MiB and 4096 px per side | 1 MiB and 2048 px per side |
| Surface data in one frame | 32 MiB | 2 MiB |
| Pixels referenced by one placement list | 64 MiB | 16 MiB |
| One frame | 48 MiB | 4 MiB |
| Rate | 64 MiB/s, 32 MiB burst | 8 MiB/s, 4 MiB burst |
| Surfaces on screen | 16 | 16 |

A full-screen pane on a 4K display at 2x (3840 x 2160 backing pixels) is about 31.6 MiB, so it
fits. The host renders each scene once per distinct window cell size (at most 4 at a time) and
composes the screen once per kind of client (terminal and GUI), so mixing terminal and GUI clients
on one host costs at most two composes per frame.

## 6. Everything else works like the terminal thin client

Reconnect after a host restart (with the "host restarted" notice and bell), the version-skew notice,
window title and bell, OSC 52 clipboard writes to the native clipboard (reads are never answered),
image paste from the local clipboard (uploaded to the host, limits from `[clipboard.images]`), and
clickable URLs opened on this machine. See chapter 15, "Thin mode", for the details. The live
host-upgrade prompt is not shown in the thin GUI yet; it shows the plain skew notice, and
`bilterm daemon restart --live` upgrades the host.

## 7. Known gaps

- **Windows**: waits for the named-pipe transport (see section 2).
- **macOS**: manual QA still pending (section 2).
- **Live resize**: on macOS the window does not repaint while you drag its edge (AppKit's resize
  loop holds the event loop); the picture catches up when you let go. A follow-up is in progress.
- **Per-pane and per-panel font scale**: one font size per window (section 4).
- **No `--remote`**: the thin GUI attaches to a host on this machine only (`main`, or another one
  with `--socket`). For a remote host use the terminal thin client (`bilterm --remote HOST`).
- On macOS the `Option` key follows this machine's key profile, not the host's.
- The default for GUI launches is still the in-process GUI. It flips only after the opt-in soak and
  with the maintainer's approval; `--in-process` stays for at least two releases after that.
