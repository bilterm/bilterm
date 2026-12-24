# Chapter 15: Attaching to a Session Host

A *session host* is a headless Bilterm that owns the shells and keeps them alive. `bilterm attach`
connects a terminal to it, shows the host's panes and forwards your keys. Close the terminal and the
shells keep running; attach again later. Unix only (Linux, macOS); Windows is not supported yet.

## Start a host

```bash
bilterm --headless --host-ptys --attach --name work
```

`--attach` is off by default and requires `--host-ptys`. The host prints
`bilterm: attach listening on unix:<runtime dir>/host-work.attach.sock`. The host never starts
automatically; nothing spawns it for you.

## Attach

```bash
bilterm attach work              # by host name
bilterm attach /path/to/host-work.attach.sock
bilterm attach work --ro         # read-only: you can watch and switch panes, not type
```

`bilterm attach <name>` means "attach to a host" only if that host's attach socket exists;
otherwise it keeps its older meaning (restore a saved layout session). A path or `*.sock` argument
always means a host socket. `bilterm attach-host <name>` is the unambiguous spelling.

## Keys

The prefix is `Ctrl-]`.

| Keys | Action |
|---|---|
| `Ctrl-]` then `d` (or `q`) | Detach (exit 0). The host and its shells keep running |
| `Ctrl-]` then `n` / `p` | Next / previous pane |
| `Ctrl-]` then `Ctrl-]` | Send a literal `Ctrl-]` to the pane |
| anything else | Sent to the selected pane (not in `--ro`) |

## Exit codes

| Code | Meaning |
|---|---|
| 0 | Detached normally |
| 1 | Cannot connect, not a terminal, or the connection was lost after bounded reconnects |
| 2 | Usage error (bad arguments, unknown host name) |
| 3 | Handshake refused (version mismatch, host full, ...) |
| 4 | Host closed you: kicked, too slow to keep up, or idle timeout |
| 5 | Protocol error |
| 6 | The host shut down |

## Who controls the size

With several `rw` clients, the most recently active one decides the pane size (150 ms debounce).
`--ro` clients never resize. Focus and the active pane are shared by all clients.

## Limits

Caps live in one place, `src/attach/limits.rs`:

| Limit | Value |
|---|---|
| Clients per host | 16 |
| Terminal size accepted | at most 500 x 200 cells |
| Host -> client frame | 4 MiB; client -> host frame 64 KiB |
| One input message | 8 KiB |
| Input rate | 1 MiB/s, 256 KiB burst |
| Handshake | 5 s, 4 KiB before it completes |
| Slow client | resynced after 5 s without acks, closed after 30 s |
| Liveness | ping every 15 s, closed after 3 missed |
| Colon commands from a client | 100 per second, 4096 bytes each |

## Security model

- The attach socket is `host-<name>.attach.sock` in the private runtime directory (directory
  `0700`, socket `0600`), separate from the JSON-RPC/`ctl` socket.
- On accept, the host checks the peer's uid with `SO_PEERCRED`/`LOCAL_PEERCRED` and drops any
  connection from a different user.
- The client refuses a socket that is a symlink, is not owned by you, or is group/other accessible.
- Frames are bounded before anything is allocated; sizes from the peer are validated first.
- There is no token or resume: every connection is a new client. Anyone with your uid can attach
  as `rw`; use `--ro` for watching.

## Inspecting clients

- Colon command: `:daemon attach`
- RPC: `bilterm ctl attach.clients` (MCP tool `attach_clients`); `workspace.status` also reports it.

All three are read-only and report `disabled` when the host runs without `--attach`.

## Kicking a client

- Colon command: `:daemon attach kick <client-id>` or `:daemon attach kick --ro` (every read-only client)
- RPC: `bilterm ctl attach.kick '{"client_id":3}'` or `'{"ro":true}'`
- MCP: `bilterm_daemon` with `action="attach_kick"` and `client_id` or `ro=true`

The kicked client receives `Bye{kicked}` and exits with code 4 ("kicked by the host"); its entry
disappears from `attach.clients` as the connection closes. Other clients are unaffected. An unknown
id is an error (`unknown attach client N`); `--ro` with no read-only clients kicks none and succeeds.
Kicking needs the same access as other daemon-changing commands (the local control socket, same
uid, or the TCP token). An attach client can never kick another: an `Act` containing
`:daemon attach kick` is refused with `bad_request`. A kicked client may reconnect (there is no ban
list); the host logs every kick at `warn` level (`attach.kick`).

## Moving sessions between hosts and live restart (unix)

- `bilterm daemon transfer [SESSION...|--all] --to DEST [--from NAME]`, `:daemon transfer ...` / `:session transfer ...`, RPC `session.transfer`, MCP `bilterm_daemon` `action="session_transfer"`: move live sessions to another `--host-ptys` host. The shells keep their PIDs; the PTY master fds travel over a `0600` same-uid unix socket (`SCM_RIGHTS`); history, screen, colours and cursor are replayed on the other side. The sender keeps everything open until the receiver confirms adoption; any refusal, timeout or failure gives every PTY back (no byte lost or duplicated), so the old session keeps working.
- `bilterm daemon restart --live [NAME]`, `:daemon restart --live`, RPC `daemon.restart {live:true}`, MCP `action="restart"`: a new process of the current binary takes over every session of host NAME, then the old process exits. No terminal is killed or reset.
- Not carried over: a partially received escape sequence, alt-screen contents (apps are nudged to repaint with a one-column resize), scroll regions/tab stops/charsets, per-window chrome overrides, attach clients (they must reconnect; there is a short moment without a public socket), the supervisor restart policy of the new process when the old one was not supervised (a supervised host, such as `main`, is replaced by a supervised one). A child's exit status is unknown to a host that did not spawn it (the pane still shows it exited). Windows is not supported (ConPTY handles cannot be passed).
- Residual risk: if the receiver adopted but its confirmation is lost after `Commit`, the sender (which then reclaims) and the receiver can briefly both read the PTY.

## Quit keeps terminals running; starting reattaches (unix, in-process UI)

This section describes the in-process UI (`bilterm --in-process`, `ui_mode = "in-process"`, and the default on Windows). The default on Linux and macOS is thin mode, below.

Quitting the UI (`Ctrl+Q`, `:quit`, window close) never ends a terminal: every live session is handed to a background `kept-<pid>` host (same shells, same PIDs, nothing signalled). The next in-process start (`bilterm --in-process`, or the GUI) finds that host in the daemon registry (dead entries are pruned; only a private same-uid control socket is trusted), asks it to transfer every session back, and shows the same sessions and windows with the same shells and screen content. The consumed keeper then exits, so after any quit/start cycle there is at most one keeper.

- `bilterm --fresh`: start a new workspace this once and leave the keeper running (`bilterm attach kept-<pid>` still reaches it). `auto_reattach = false` in `config.toml` (or `:set auto_reattach false`) turns reattach off permanently. `-n`, `-B` and `-a` starts never reattach.
- `:quit --end` (RPC `wm.command {":quit --end"}`, MCP `bilterm_colon_command`): quit AND end every terminal; nothing is kept. `bilterm daemon stop kept-<pid>` ends a keeper you do not want; `bilterm daemon list` shows them.
- Several keepers (after `--fresh`, an opt-out, or a crash): all are adopted, newest first. Every keeper calls its session `default`, so later ones become `default-2`, `default-3`, ... (the status line lists the renames). A keeper that cannot be adopted is left running untouched and named in the status line; `bilterm attach <name>` still reaches it.
- `bilterm ctl` inside an old shell: shells keep the `BILTERM_SOCKET` they were started with, so it is a stable path (`<runtime>/stable/<id>.sock`, a symlink) that whichever UI owns the shells re-points at its live socket. It survives any number of quit/reattach cycles, including shells started by a pre-upgrade UI (`instances/<pid>.sock`). It is private (`0700` directory, `0600` alias record, same-uid socket) and only ever links paths under the runtime directory.
- `:ssh` panes are kept like any other: the `ssh` process keeps running and the connection stays up. A GUI window ended by SIGHUP, SIGTERM or SIGINT quits the same way.
- Not kept, as before: sessions that contain an exited window (including a dropped `:ssh` connection held on screen) or an `:ssh-tmux` window close on quit (tracked in #211; the remote tmux session itself keeps running). Quit names each such session and how many running programs close with it. Windows has no handoff. Shells keep the `BILTERM_SOCKET` of the UI that started them, so `bilterm ctl` from inside an old shell needs `--daemon-name` or a new shell.

## Thin mode (the default on Linux and macOS)

A plain `bilterm` (no arguments, or only `-c FILE` and/or `--tui`) runs the terminal UI as a thin client of one background host per user, named `main`. `bilterm --thin` does the same explicitly. The first launch starts the host (supervised, restarted on crash, detached from your terminal); later launches, including simultaneous ones, share it and show the same workspace. Terminals kept by an earlier in-process quit are adopted into `main` on its first start (see "Sessions kept by the in-process UI" in the user guide).

Which UI a launch gets:

| Launch | UI |
|---|---|
| `bilterm`, `bilterm -c FILE`, `bilterm --tui` (also the terminal UI started after a failed GUI start) | `ui_mode` from `config.toml`: `"thin"` = thin client, `"in-process"` = in-process UI; empty, missing or any other value = the platform default (thin on Linux/macOS, in-process on Windows), with no warning |
| `bilterm --thin` | thin client (Windows: a clear "Unix-only" error, exit 1) |
| `bilterm --in-process` | in-process UI, whatever `ui_mode` says |
| `bilterm --remote HOST`, `bilterm --socket PATH` | thin client (always) |
| any other start (`new`, `-n`, `-B`, `-a`, `--fresh`, `-s NAME`, ..., also combined with `--tui`) | in-process UI, as before |
| `-G` / `--gui`, a desktop launcher | the in-process GUI, unless `gui_ui_mode = "thin"` (chapter 19) |
| `bilterm --thin-gui` (opt-in, Linux/X11 and macOS) | a GUI window that is a thin client of host `main`, see below |

To keep the old behavior, put `ui_mode = "in-process"` in `config.toml` or start `bilterm --in-process`. The in-process UI stays available for at least two releases after the switch. Windows stays in-process by default until the attach link has a named-pipe transport.

`bilterm --thin-gui` (opt-in; Linux/X11 and macOS) opens a native window that attaches to host `main` like `--thin` does, so killing or closing the window leaves every terminal running and the next `--thin-gui` (or `bilterm`) shows the same screen. `gui_ui_mode = "thin"` in `config.toml` makes `-G` and desktop launches open it too; `--in-process` is the fallback. Font zoom (`Ctrl`/`Cmd` chords and wheel) stays in the window, the host's `:font` / `:fontsize` reach it as a notice, and canvas, Tektronix and agents scenes arrive as pixel surfaces. Details, limits and known gaps: [chapter 19](19-thin-gui.md).

- The client owns no shells. `kill -9` it, close the terminal or lose the SSH link: the host and every terminal keep running; run `bilterm` again and you are back, same screen, same processes.
- `:quit` (or Ctrl-Q and "quit client") only detaches. `:quit --end` ends the host and every terminal. `bilterm daemon stop main` does the same from outside.
- If the host restarts after a crash the client shows "reconnecting", re-attaches by itself, rings the bell and shows the "host restarted" notice (programs that were running in the old host are gone; the new host starts with fresh shells and restored layout and scrollback).
- Clipboard (OSC 52), window title and bell are applied on your real terminal. On Linux the client raises its own `oom_score_adj` so an out-of-memory kill takes the UI, not the host.
- A host that is too old (protocol 1) or was started without `--attach` is reported with a clear message and exit code 3 or 1; thin mode never starts a second UI of its own.
- Version skew: if the host is a different build than the client (for example after you upgraded the binary while the host kept running), the client attaches anyway and shows a notice with the options: `bilterm daemon restart --live` (upgrade the host in place, every shell keeps running), `bilterm daemon stop main` (end it and every terminal), or just keep going. Nothing is restarted or killed for you.
- Live upgrade from the notice: when the local host is older (or another build), the notice also asks `Upgrade it live to this client's build now?`. Press `y` then `Enter` to accept: the client runs the same hand-over as `bilterm daemon restart --live main` with its own binary, shows `upgrading host 'main' live...`, reconnects to the new host, and reports `upgraded live to vX: pid A -> B, N terminal(s) kept their shells`. Every shell keeps its PID and its screen; other attached clients reconnect too. `Esc`, any other key (it goes to the shell as usual, so typing blind never upgrades) or letting the notice time out (25 s) keeps the host as it is, and this client does not ask again. `bilterm --upgrade-host` does the same without asking (scripts, or a host too old to serve the thin client at all).
  - The new host is supervised like the old one (a fresh `bilterm supervisor` with the same restart policy and limits, its output in the same host log), so crash restarts keep working after the upgrade.
  - If anything fails before the new host confirms it adopted every terminal, the hand-over is rolled back: the old host keeps serving with every pane, the new process is killed, and the notice says `host upgrade failed and was rolled back` with the reason.
  - A newer host is never offered (update the client instead), and neither is a `--remote` or `--socket` host (the binary that would run is on this machine; run `bilterm daemon restart --live main` over there). Hosts older than 3.4 have no live transfer: they keep running and the client says how to stop them.
- Host log: the host writes `<runtime dir>/logs/host-main.log` (private, rotated at 4 MiB, 3 old files kept). Read it with `bilterm daemon logs` (`main` by default; `-n 500` for more lines, `-f` to follow). Start the host with `RUST_LOG=bilterm=debug` in the environment for more detail.
- Memory: a host started by the thin client has a soft 8 GiB limit (throttling under systemd, a log warning elsewhere); it is never killed for it. Change it with `BILTERM_HOST_MEMORY_SOFT=4G` or turn it off with `BILTERM_HOST_MEMORY_SOFT=off` (applies when the host starts).
- `bilterm ctl`, `bilterm agent`, `bilterm pane`, ... with no `--daemon-name` and no `BILTERM_SOCKET` talk to the running `main` host.
- New terminals started from a thin client get your client's `DISPLAY`, `WAYLAND_DISPLAY`, `SSH_AUTH_SOCK`, `TERM_PROGRAM`, `COLORTERM` and `XDG_*` (existing shells are never changed).
- Logging out ends the host with the rest of your session. To keep it running after logout, enable lingering yourself: `loginctl enable-linger $USER` (Bilterm does not do this for you).
- Images from programs (Kitty graphics, Sixel) and `:browser`/`:video` canvases always show as half-block cells. To get real pixels on a terminal that speaks the Kitty graphics protocol (kitty, Ghostty, WezTerm), start the client with `BILTERM_BROWSER_GFX=kitty` (or `auto`), the same switch as the in-process UI. Pixels are hidden while a dialog, drawer or floating panel is open and whenever the picture does not fit your terminal; the cells are shown instead. Other terminals, iTerm2 and tmux without passthrough keep the cells.
- Image paste: with an image on your desktop clipboard, `Ctrl+V` in the thin client reads it on your machine (the background host usually has no desktop), uploads it to the host and pastes its private file path into the focused window, exactly like the in-process paste. Limits from your `[clipboard.images]` (default 10 MiB per image, 32 MiB of upload buffers, 256 MiB on disk, nothing kept after the host ends). An image over the limit is refused with a notice and nothing is pasted. With text on the clipboard `Ctrl+V` behaves as before. `:paste image` and the leader chord still read the host's clipboard.
- Clipboard: programs that write the clipboard with OSC 52 reach your real terminal's clipboard; OSC 52 read requests are never answered (a program cannot read your clipboard), as in the in-process UI.

## Thin client on another machine: `--remote` and `--socket` (unix)

Your terminals can live on one machine (a workstation, a server) while the UI runs on another (your laptop). There are three ways to do it:

| Command (run on your laptop) | What runs where | Use it when |
|---|---|---|
| `ssh -t server bilterm --thin` | The thin client itself runs on the server, inside the ssh session; your laptop only runs `ssh`. | Simplest; nothing to install on the laptop. Local clipboard images and the local `DISPLAY` are the server's, not the laptop's. |
| `bilterm --thin --remote [user@]server` (or just `bilterm --remote server`) | The thin client runs on the laptop; it spawns `ssh -T ... -- server bilterm attach-proxy`, which finds or starts the host `main` on the server and relays the attach protocol over the ssh channel. | You want the laptop's clipboard (image paste uploads the pixels), terminal graphics, `oom_score_adj` and environment, and a client that reconnects by itself when the link drops. |
| `ssh -N -L "$HOME/.bt-main.sock:/run/user/1000/bilterm/host-main.attach.sock" server` then `bilterm --socket "$HOME/.bt-main.sock"` (the server path is `$XDG_RUNTIME_DIR/bilterm/host-main.attach.sock` there) | ssh forwards the server's attach socket to a local unix socket; the thin client connects to it. | You already keep an ssh tunnel open, or want one long-lived forward shared by several launches. The host must already be running on the server (`--socket` never starts one). |

### Named machines: `[remotes.NAME]` and `bilterm remote`

Give a machine a name once, then connect with `bilterm --remote NAME`:

```sh
bilterm remote add monster me@monster.lan --port 2222 --identity ~/.ssh/id_ed25519
bilterm remote check monster     # ssh reachable? bilterm installed? same version? says how to fix each
bilterm --remote monster         # attach
bilterm remote list              # profiles, then the Host aliases in ~/.ssh/config
```

`add` appends a `[remotes.monster]` table to `config.toml` (it never rewrites the file; it refuses a name that exists). The keys `--remote NAME` uses are `destination`, `port`, `identity_file` and `bilterm_path`. A `--remote` value that is not a profile name is used as the ssh destination, as before (your `~/.ssh/config` aliases, `ProxyJump` and so on keep working). If the config file exists but does not load, `--remote` reports the error and stops. `bilterm remote` takes `-c FILE` / `--config FILE` to read and add profiles in another config file.

`bilterm` does not have to be on the remote `PATH` of a non-interactive ssh session any more: the default remote command also searches `~/.cargo/bin`, `~/.local/bin`, `/usr/local/bin` and `/opt/homebrew/bin`. For any other location set `bilterm_path` (no spaces, quotes or shell characters). `BILTERM_REMOTE_COMMAND` still overrides everything.

`--remote` and `--socket` select the thin client by themselves (no `--thin` needed) and cannot be combined.

- **`bilterm` must be installed and on the remote `PATH`** of a non-interactive ssh session (`ssh server bilterm --version` must work). If it lives elsewhere, override the remote command: `BILTERM_REMOTE_COMMAND="ssh -p 2222 {dest} /opt/bilterm/bin/bilterm attach-proxy"`. The value is split on whitespace into an argv (never run through a shell) and the token `{dest}` becomes the `--remote` argument; without `{dest}` the destination is not added. When the command runs `attach-proxy`, reconnects append `--no-start` to it.
- On the server, `bilterm attach-proxy [--host NAME] [--no-start]` does the relaying: it finds or starts host `NAME` (default `main`) exactly like `--thin` and copies bytes between its stdin/stdout and that host's attach socket. Its stdout carries only protocol bytes (messages go to stderr) and it needs no terminal. It exits 0 when either side closes, 1 on an I/O error or when `--no-start` finds no host serving attach, and 2 on bad arguments. Ending the proxy (or losing the ssh link) never stops the host or any terminal.
- The first connection is made before the UI takes over the terminal, so ssh can ask for a passphrase, a password or a host-key confirmation as usual. Reconnects run in the background with `BatchMode=yes` and `attach-proxy --no-start` (they never prompt and never start a new remote host): use an ssh agent or keys for unattended reconnects.
- The status line says `attached to host main on server`. If the link drops (laptop sleeps, Wi-Fi changes), the last frame stays on screen with `connection to server lost (...); reconnecting... Ctrl-C to quit`, and the client keeps trying for 60 s, like the local client. When ssh fails, its own last stderr lines (`Could not resolve hostname`, `Permission denied`, ...) are shown in that line and in the final error.
- `:quit` (Ctrl-Q, "quit client") detaches: the ssh process ends and the remote host keeps every terminal running. `:quit --end` ends the remote host and its terminals.
- Image paste works over `--remote`: the laptop reads its clipboard and uploads the pixels through the attach link; nothing assumes a shared filesystem. The version-skew notice compares your laptop's build with the remote host's.
- Destination check: the `--remote` value must be non-empty, must not start with `-` (it could otherwise be read as an ssh option) and must not contain whitespace or control characters. ssh gets it after `--`.

Security: `--remote` adds no listener and no network port. It relies entirely on ssh for authentication and encryption; on the server, the attach socket stays `0600` in your private runtime directory and the host still checks that every peer has your uid, so only you (via ssh as yourself) can attach. `--socket PATH` likewise checks that the process listening on `PATH` runs as your uid; for an `ssh -L` forward that is your own ssh client. Keep forwarded sockets in a private directory.

## Known gaps

- No Windows client or host attach (named pipes deferred).
- A kicked client can reconnect immediately (no ban list); a host that is over its cap refuses new clients.
- `bilterm attach` (protocol v1) shows no graphics and proxies no clipboard; thin mode does (pixels opt-in, see above). The GUI attach client is the thin GUI (chapter 19).
- A `bilterm attach` client does not start a host; start it yourself.
- Not yet verified on macOS (the peer-uid call is the same code path as the JSON-RPC socket).
- Smoke test: `scripts/attach_smoke.py` drives a real host and client over a PTY.
