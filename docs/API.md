# Bilterm Automation API Reference

Bilterm provides a comprehensive, multi-surface automation and control plane for programmatic terminal multiplexing, testing, AI agent orchestration, and remote fleet management.

This document serves as the canonical technical reference for all implemented automation surfaces, protocol specifications, methods, tools, resources, and security boundaries.

---

## 1. Architecture & Automation Surfaces

Bilterm exposes three primary automation surfaces backed by a unified internal state machine (`AutomationControlPlane`):

```
                        ┌─────────────────────────────────────────────────────────┐
                        │                 AutomationControlPlane                  │
                        │   (WindowManager + Event Buffer + Confined Snapshots)   │
                        └───────▲─────────────────▲─────────────────▲─────────────┘
                                │                 │                 │
                ┌───────────────┴────────┐ ┌──────┴──────┐   ┌──────┴──────────────┐
                │     JSON-RPC 2.0       │ │   HTTP/SSE  │   │  Model Context      │
                │   Unix Socket / TCP    │ │  (Loopback) │   │  Protocol (MCP)     │
                └───────────────▲────────┘ └──────▲──────┘   └──────▲──────────────┘
                                │                 │                 │
                        ┌───────┴────────┐ ┌──────┴──────┐          │
                        │  bilterm ctl   │ │ curl / SSE  │    stdio (JSON-RPC 2.0)
                        │ (CLI utility)  │ │   Clients   │    Claude / IDE Agents
                        └────────────────┘ └─────────────┘
```

1. **JSON-RPC 2.0 Daemon (Unix Domain Socket / TCP)**:
   - Line-delimited JSON-RPC 2.0 stream server running in headless mode (`bilterm --headless --listen <ADDR>`).
   - Default transport on Unix is a private Unix domain socket located at `$XDG_RUNTIME_DIR/bilterm/bilterm.sock` or `~/.local/state/bilterm/bilterm.sock` (mode `0600`, peer UID authenticated).
   - TCP listeners (loopback included) require bearer token authentication via `--token-file`. A line that is not JSON (e.g. an HTTP request line) gets one error reply and the connection is closed.
2. **Model Context Protocol (MCP 2024-11-05)**:
   - Native stdio-based MCP server (`bilterm --mcp`) conforming to the Model Context Protocol specification.
   - Provides AI coding agents (Claude Desktop, Antigravity, OpenCodeInterpreter, etc.) with structured tools (`tools/list`, `tools/call`) and dynamic read-only resources (`resources/list`, `resources/read`).
3. **HTTP/1.1 + Server-Sent Events (SSE) Transport**:
   - Loopback-only companion HTTP server (`bilterm --headless --http 127.0.0.1:PORT`).
   - Provides RESTful health checking (`GET /health`), RPC tunneling (`POST /rpc`), and live event streaming (`GET /events`).
4. **CLI Control Utility (`bilterm ctl`)**:
   - Built-in command-line client (`bilterm ctl [ENDPOINT] <METHOD> [JSON_PARAMS]`) allowing shell scripts to query and mutate any running Bilterm instance.

---

## 2. Server Configuration, Transports & Invocations

### Starting the Headless JSON-RPC Daemon

```bash
# Default: listens on private Unix domain socket
bilterm --headless

# Explicit Unix socket path
bilterm --headless --listen unix:/tmp/bilterm-custom.sock

# Loopback TCP listener (every TCP listener requires a 0600 --token-file)
bilterm --headless --listen 127.0.0.1:7370 --token-file /path/to/token.secret

# Remote TCP listening (strictly requires --allow-remote and a 0600 --token-file)
bilterm --headless --listen 0.0.0.0:7370 --allow-remote --token-file /path/to/token.secret

# Headless daemon with concurrent HTTP + SSE transport
bilterm --headless --http 127.0.0.1:7371
```

### Running the Native MCP Server

```bash
# Stdio server for AI assistants (e.g., configured in claude_desktop_config.json)
bilterm --mcp

# MCP server restoring a named session and confining snapshots
bilterm --mcp --session dev-workspace --snapshot-dir /path/to/snapshots
```

### Using the CLI Control Client (`bilterm ctl`)

Syntax:
```bash
bilterm ctl [-t|--token-file <PATH>] [ENDPOINT] <METHOD> [JSON_PARAMS]
```

- If `ENDPOINT` contains `:` (e.g. `127.0.0.1:7370` or `unix:/path/to/sock`), it is treated as the target address; otherwise, `bilterm ctl` connects to the default Unix domain socket (or `127.0.0.1:7370` on non-Unix).
- If omitted, `<METHOD>` defaults to `"workspace.status"`.
- If omitted, `[JSON_PARAMS]` defaults to `{}`.
- Bearer tokens can be supplied via `-t <PATH>` or the `BILTERM_TOKEN_FILE` environment variable.

Examples:
```bash
# Query workspace status from default socket
bilterm ctl workspace.status

# Inspect pane #1
bilterm ctl pane.read '{"pane_id": 1}'

# Execute a command in pane #1
bilterm ctl pane.exec '{"command": "git status", "pane_id": 1}'

# Send synthetic key chords
bilterm ctl pane.send_keys '{"keys": "Ctrl+C"}'

# Send literal bytes (here Meta+M = ESC m) to the focused pane's PTY
bilterm ctl pane.send_keys '{"hex": "1b6d"}'

# Connect over TCP with token
bilterm ctl -t ~/.bilterm.token 127.0.0.1:7370 workspace.status
```

---

## 3. JSON-RPC 2.0 Method Reference

### Wire Protocol

- Format: JSON-RPC 2.0 (`{"jsonrpc": "2.0", "id": <id>, "method": "<method>", "params": { ... }}`).
- Framing: Newline-delimited JSON (`\n`). Maximum line length is 1 MiB (`MAX_RPC_LINE_BYTES = 1048576`). Lines exceeding this limit trigger immediate connection termination.
- Standard error response:
  ```json
  {"jsonrpc": "2.0", "id": 1, "error": {"code": -32000, "message": "error description"}}
  ```
- Error codes:
  - `-32700`: Parse error (invalid JSON).
  - `-32600`: Invalid request (missing method).
  - `-32601`: Method not found.
  - `-32602`: Invalid parameters.
  - `-32001`: Authentication required or authentication failed (`RPC_AUTH_ERROR_CODE`).
  - `-32000`: Application / execution error.

### Master Table of RPC Methods

| RPC Method | Parameters | Result Summary | Description |
| :--- | :--- | :--- | :--- |
| `auth.login` | `token` (string) | `{"authenticated": true}` | Authenticate a connection when daemon runs with `--token-file`. |
| `workspace.status` | None (`{}`) | Workspace layout, flags, and array of panes | Returns full topology, active pane ID, layout mode, and 3270 telemetry. `parked_panes` lists the panes of sessions that are not active; their programs keep running. |
| `workspace.snapshot` | `ppm_path` (string, optional) | Status object identical to `workspace.status` | Confined PPM pixel dump of workspace into snapshot directory. |
| `workspace.fontsize` | `action` (string), `size` (int), `scale_pct` (int), `command` (string) | Font dimensions, pt size, scale percentage | Query or adjust workspace and active pane typography. |
| `explorer.graph` | `since` (string, optional: an `epoch` from an earlier call) | `{"epoch","active_session","active_window","sessions":[{"name","parent","active","live","windows":[{"id","title","focused"}]}]}`; with a matching `since`: `{"epoch","unchanged":true}` | Every session with its windows, parked sessions included (`session.map` lists the active session's windows only). A saved session that is not running has `live: false` and no windows. Window ids repeat per session: address a window as (session, id). Secret-looking titles are `[redacted]`; screen text, argv, cwd and env are never returned. Read-only. Same as `:explorer list` and MCP `bilterm_window_manage` action `explorer`. |
| `explorer.focus` | `session` (string, req), `window` (int, optional) | `{"status":"focused","session","window"}` | Switch to `session` (the session left keeps running) and focus `window` in it, in one call. Everything is checked first: an unknown session or window is an error and nothing changes (`pane.focus` answers "focused" for an id that does not exist). Same as `:explorer focus SESSION [WINDOW]` and MCP action `explorer_focus`. |
| `explorer.open` | `external` (bool, optional) | `{"status":"opened","external","port","message"}` | Open the session/window explorer page: starts a loopback-only server on first use (ephemeral port, separate from `--http`) and opens `http://127.0.0.1:PORT/explorer/?n=NONCE` in a new browser window, or hands it to the system browser with `external` (headless hosts report the URL instead). The nonce works once within 30 s and is swapped by the page for a scoped token that can call only `explorer.graph` and `explorer.focus`; the token ends when the window closes. Errors when the host loop cannot serve it. Same as `:explorer open [--external]` and MCP action `explorer_open`. |
| `pane.exec` | `command` (string, req), `pane_id` (int), `allow_echo_lock` (bool), `from_pane` (int, optional: attribute the call to that pane in the agent traffic graph) | `{"status": "submitted", "pane_id": int, "command": str}` | Submit shell command into pane command box or raw PTY. |
| `pane.read` | `pane_id` (int), `session` (string, optional) | Lines, cursor, hints, blocks, notifications | Extract visible screen text, cursor position, OSC 133 blocks, and field hints. |
| `pane.feed_output` | `data` (string, req), `pane_id` (int) | `{"status": "processed", "pane_id": int, "bytes": int}` | Feed raw VT100/ANSI bytes into pane parser for headless testing. |
| `pane.send_keys` | `keys` (string or string array), or `bytes` (escaped string: `\e \r \n \t \\ \xHH \u{H..}`) / `hex` (hex pairs) with optional `pane_id`/`selector`/`pane_key` and `allow_echo_lock`; `from_pane` (int, optional: attribute to that pane in the agent traffic graph) | `{"status": "dispatched", "count": int}`; raw form `{"status": "sent", "pane_id", "bytes", "escaped"}` | Inject synthetic key chords into the active pane, or literal bytes (max 4096) into a pane's PTY. Chords act like keypresses: if a window holds the keyboard and keeps one from the pane, the call fails with `key not delivered` (earlier chords stay sent, later ones are not). Without `[api] allow_quick_terminal_write`, no chord is handled while the quick terminal is open, and the call fails the same way: hide it (`:quake hide` over `wm.command`) or use `pane.send` with a pane id. The raw form addresses the pane directly. |
| `pane.mail_state` | `pane_id` (int) or `selector`; none = every pane with mail | `{"panes":[{"pane_id","unread","read","sender","age_ms"}],"unread":int}` | Pane-mail envelope state: set when another session, a tool (RPC/MCP/CLI `pane.send`, `pane.send_keys`, `find.send`), an attach client or agent mail messages a pane; local typing never sets it. Same as `:mail status`, `bilterm pane mail`, MCP `bilterm_agent_control` `action="pane_mail_state"`. `pane.list` and `workspace.status` carry the same object as `mail`. |
| `pane.mail_ack` | `pane_id`/`selector` (default active pane) or `all` (bool) | `{"status":"acked","count":int,"panes":[...]}` | Marks pane mail read (closed envelope becomes open). Same as `:mail ack [pane\|all]`, `bilterm pane mail-ack`, MCP `action="pane_mail_ack"`. Config: `[ui] pane_mail_indicator`, `pane_mail_flash` (default true). |
| `remote.status` | `pane_id` (int) or `selector`; none = every pane | `{"panes":[{"pane_id","remote":bool,"kind","host","tag"}],"remote_panes":int,"daemons":[{"name","host","kind"}]}` | Where each pane lives. `kind` is `local`, `ssh`, `tmux-link`, `attach-client`, `remote-daemon` or `other` (derived from `:ssh`/`:ssh-tmux` state; unknown is `local`). `tag` is the `[R:host]` text shown on the pane title (with a glyph in unicode packs), drawer and status line. Also the `remote` object on every `pane.list` / `workspace.status` pane and `remote_panes` in `workspace.status`. Same as `:remote status [pane]`, `bilterm pane remote`, MCP `bilterm_agent_control` `action="remote_status"`. |
| `agent.interrupt` | `selector` / `pane_id` / `pane_key` (default active pane), `source` (string, optional audit label, 1-64 chars `[A-Za-z0-9._:@#-]`) | `{"status":"interrupted","pane_id","coord","pane_key","prev_state","source"}` | Sends Ctrl-C (ETX) through `Action::AgentInterrupt` (same as `:agent interrupt [PANE]`, `bilterm agent interrupt SELECTOR [--source L]`, MCP `bilterm_agent_control` `action="interrupt"`). Refused on read-only (PROT) panes and `!ECHO LOCK` password prompts; there is no override. Refused on a daemon without `--host-ptys`. |
| `agent.events` | `since` (int, last seen `seq`; omitted = only events after now), `timeout_ms` (int, default 10000, max 30000), `states` (array or comma string of `working`/`blocked`/`idle`/`done`/`errored`, filters on `to`) | `{"seq","instance","since","events":[{"seq","at_ms","pane_id","pane_key","coord","pane_ref","kind","name","project","from","to"}],"gap"?:true}` | Long-poll of agent state transitions from a 1024-event ring. On the socket/HTTP transports a call with nothing to return is parked (the serve loop keeps running) until a matching event or the timeout; MCP and other synchronous callers get an immediate answer. `working <-> idle` flips shorter than `[agents.events] debounce_ms` (default 2000) are collapsed. `gap: true` = events were missed (fell behind the ring, or `since` is from an earlier host process, see `instance`): resync from `pane.list` / `agent.list`, then continue from `seq`. MCP `bilterm_agent_control` `action="events"`; CLI `bilterm agent events [--since N] [--timeout-ms N] [--states a,b]`. |
| `agent.last_turn` | `selector` / `pane_id` / `pane_key`, `max_bytes` (int, max 16384), `redact` (bool) | `{"pane_id","ref","state","mode","command","exit_code","duration_ms","anchored","redacted","response"}` | Last turn of a pane. With `redact: true` every line `pane::redact::classify` calls a secret (tokens, `KEY=...`, `--password ...`, URL userinfo) becomes `[redacted]` (also the `command`) before the `max_bytes` cap. CLI `bilterm agent last-turn SELECTOR [--max-bytes N] [--redact]`. |
| `pane.list` / `agent.list` (identity fields) | as before | each pane/agent adds `pane_key` (string) and `host_ptys` (bool) | `pane_key` = `<instance>.<pane id>.<spawn generation>`: stable across `session.rename`, refused once the pane closes or its id is reused, or after a host restart. Any RPC that takes `selector`/`pane_id` also takes `pane_key`; `coords.resolve {pane_key}` returns `{panes:[id],coords:[path],pane_key}` or an error. `host_ptys` is true only for panes whose PTY is owned by a `--headless --host-ptys` session host (they survive a client restart). |
| `pane.list` / `workspace.status` (parked panes) | as before | `parked_panes`: `[{session,id,title,kind,exited,rows,cols}]` | Panes of sessions that are not active. Ids repeat between sessions, so address one by session and id: `pane.read {"session":NAME,"pane_id":N}`, CLI `bilterm pane read pN --session NAME`. A `pane.read` that misses in the active session names the sessions that have that id. |
| `pane.list` (bridge fields) | as before | each pane adds `coord` (canonical path or null), `project` (base name of the tracked cwd or null), `agent` (bool: an agent profile matched or a state was reported), `read_only` (PROT), `echo_lock` (the `!ECHO LOCK` check `agent.prompt` refuses on) | Lets an RPC client (the opt-in chat bridge) pre-flight a write with one call and resolve targets without guessing; the host still enforces PROT / `!ECHO LOCK` on every write. |
| `wm.command` | `command` (string, req) | `{"status": "handled", "command": str, "data": ...}` | Execute any `:colon` multiplexer command (e.g. `:split`, `:theme`, `:get`). |
| `events.poll` | `drain` (bool, default true) | `{"events": [...]}` | Poll and drain queued workspace lifecycle and trigger events. |
| `playbook.run` | `toml` (string, req) | Playbook completion report, passed flag, step count | Run an end-to-end declarative TOML automation script. |
| `remote.connect_ssh` | `target` (string, req), `port` (int), `tags` (string[]), `tmux_session` (str) | Connection status (`connected_ssh` or `connecting`), target, created `pane_id` | Spawn SSH or remote tmux -CC pane and register in fleet. |
| `remote.connect_tmux` | `target` (string, req), `session` (string), `tags` (string[]) | Connection status (`connecting`), state, target, session, `pane_id`, `link` | Connect directly to remote persistent `tmux -CC` session. |
| `remote.link` | `op` (string, optional: `"status"`, `"reconnect"`, `"disconnect"`) | `wm.command` execution fields plus top-level `link` object | Show status, reconnect immediately, or disconnect persistent remote tmux link. |
| `fleet.register` | `name` (string, req), `destination` (string, req), `tags` (string[]), `rpc_endpoint` (str) | Registration confirmation and node count | Register remote profile in fleet management registry. |
| `fleet.list` | None (`{}`) | Array of registered fleet nodes and connection states | List all known fleet nodes, tags, and status. |
| `fleet.exec` | `command` (string, req), `selector` (string) | Dispatched status, matched pane IDs, node names | Fan out shell command to nodes matching selector (all, @tag, name). |
| `fleet.disconnect` | `name` (string, req) | `{"removed": bool, "name": str}` | Deregister and disconnect remote fleet node. |
| `canvas.command` | `command` (string, optional) | Tektronix vector & retained canvas scene statistics | Execute canvas command (`tek`, `line`, `sprite`, `plot`) and return scene state. |
| `canvas.status` | `command` (string, optional) | Retained canvas scene statistics | Read canvas geometry, sprites, plots, and collision metrics. |
| `session.save` | `name` (string, optional, default `"default"`) | `{"saved": true, "session": str, "path": str, "panes": int}` | Save current workspace topology to disk. |
| `session.restore` | `name` (string, optional, default `"default"`) | `{"restored": true, "session": str, "panes": int}` | Restore saved workspace topology from disk. |
| `find.agents` | `query` (string, optional, max 128 chars), `limit` (int, optional, default 50, range 1..200) | Find envelope `{"kind","query","total","returned","truncated","masked","rows":[...]}`; each row has `source` | Ranked search of live agents and panes. Read-only: the Find window does not open. See [section 7](#unified-find-find-methods-and-bilterm_find-phase-501). |
| `find.sessions` | `query` (string, optional), `limit` (int, optional) | Find envelope; rows of kind `session` and `pane` | Live sessions first, then saved sessions and history-only sessions on disk. |
| `find.history` | `query` (string, optional), `limit` (int, optional) | Find envelope; rows of kind `history` | Commands captured in this run, then `history.log` files on disk. Secret-looking lines are masked and only counted in `masked`. |
| `sem.resolve` | `phrase` (string, req; a leading `@` is optional, max 256 bytes), `mode` (string, optional: `resolve` default, `explain`, `go`) | `{"mode","phrase","outcome":"unique"\|"ambiguous"\|"none","total","rows":[{"rank","pane","title","session","coord","score","tier","coverage_pct","why":[...]}]}`; `explain` adds `tokens`, `concepts_version` and per-row `facts` (`agent`, `cwd` limited to its last 2 segments, `argv0` the program name only, `alias`; command arguments are never echoed); `go` adds `focused` | Semantic addressing: deterministic ranked panes for a meaning (`@build`, `@claude bilterm`), tolerant of typos, synonyms and spoken forms. Reads titles, session name, cwd segments, program names and agent kind; never screen text; secret-looking command lines are never read. `go` focuses the top hit (an ambiguous result still focuses it, noted on the status line); `none` is an error for `go` only. Same as `:sem resolve\|explain @x`, `:go @x`, `bilterm sem resolve\|explain\|go PHRASE [--json]` and MCP `bilterm_sem_resolve`. `unique` needs a confident hit (tier edit or better, at least 50% token coverage); a lone weaker hit is reported `ambiguous`. The session name is only a fact when panes differ. Pane titles that look like secrets are reduced to their first word. Pane targets accept `@phrase` (see "Semantic pane targets" below); acting commands refuse `ambiguous`. CLI: put `--` before a phrase word that starts with `--` (`bilterm sem resolve -- @a --b`); `--json` is accepted by `sem` only. |
| `sem.alias` | `name` (string: an alias, or `clear`) or `clear` (boolean); optional target `pane_key`, `selector` or `pane_id` (also an `@phrase`, unique match only); default the calling pane (`from_pane`), else the active pane | `{"mode":"alias","pane","alias":string\|null,"cleared"}` | Set or clear a pane alias, the strongest `@phrase` signal. Alias rules: `secure_fs::validate_safe_name` (ASCII letters, digits, `-`, `_`, max 64); `clear`, `none` and `off` remove it. Stored on the pane and saved in the layout (`alias` per pane). Same as `:alias NAME\|clear [--pane ID]`, `bilterm sem alias NAME\|clear [--pane SELECTOR]` and MCP `bilterm_sem_alias`. |
| `agents.list` | `op` (string, optional: absent or `list` reads the state; otherwise one of `open close toggle dismiss blur select jump zoom pin unpin scale filter dock float move resize rect size scroll`), `args` (array of strings or integers, or one whitespace-separated string; optional, at most 8 tokens) | `wm.command` result fields plus a top-level `agents_list` object (`active`, `pinned`, `focused`, `docked`, `filter`, `selected`, `row_count`, `scale_pct`) | Read the AGENTS list state or run a list operation (`:agents list [op args]`). Also opens the AGENTS list window (Phase 51). See "Agents list and demo" below. |
| `agents.demo` | `stop` (boolean, optional, default `false`) | `wm.command` result fields plus `demo` (`running`, `endpoints`, `spawned`) | Start the agent traffic demo, or with `stop: true` close the panes the demo created and remove its traffic. No write gate. See "Agents list and demo" below. |
| `speech.say` | `text` (string, req, max 2000 chars), `voice` (`robot` default, `tron`, `votrax`, `sam`, `dectalk`), `speed` (number 0.5 to 3.0), `pitch` (number, Hz 50 to 300), `wav` (string, `[A-Za-z0-9_-]{1,64}`) | `{"voice", "queued", "message"}` | Speak text with the offline retro formant synthesizer, or with `wav` write `<runtime>/speech/<wav>.wav` (0600) instead of playing. Non-blocking: audio is rendered and played on a background worker. Errors: unknown voice, out-of-range option, text too long or empty, queue full (4 utterances), no audio player. No write gate (the file name is validated and the directory is fixed). See "Speech" below. |
| `speech.stop` | None (`{}`) | `{"cancelled", "message"}` | Cancel the current utterance and the queue. |
| `speech.status` | None (`{}`) | `{"status": {state, pending, spoken, player, last_error, last_wav, last_duration_ms, last_truncated}, "message"}` | Speech worker state: `idle`, `rendering` or `speaking`. |
| `speech.voices` | None (`{}`) | `{"voices": [{name, about, base_pitch_hz}]}` | The voice presets. |
| `keys.list` | None (`{}`) | `{"profile", "rows": [{"chord","action","table"}]}` | Every chord of the active key profile (Primary, global, pane, leader). Read-only. |
| `keys.check` | None (`{}`) | `{"profile","os","block","warn","info","findings":[{"chord","bound_as","action","severity","class","consumer","note","source"}]}` | Key-conflict report (OS/desktop, shell, editor, multiplexer, internal). Read-only. |
| `keys.explain` | `chord` (string, req) | `{"chord","bound","action","origin","findings"}` | What a chord does and which conflicts apply. Read-only. |
| `keys.profile` | `name` (string, optional) | `{"profile","configured","available"}` | Without `name`: report the active profile (read-only). With `name`: switch for this session (write-gated). |
| `keys.window_mode` | `op` (string, req: `on`, `off`, `toggle`, `focus`, `resize`, `move`) | `{"ok","key_mode","menu_open"}` | Enter, leave or retarget sticky Window mode (write-gated). |
| `menu.open` | `category` (int, optional, 0-based) | `{"ok","key_mode","menu_open":{"category","item"}}` | Open the menu bar from the API (write-gated). |

---

### Semantic pane targets (`@phrase`)

Anywhere a pane is addressed, an `@phrase` is accepted and resolved by the one `resolve_target` seam: RPC `selector` and `pane_id` (string `"@notes"`), `find.*` `pane`, `coords.format` `pane_id`, CLI `--pane`, `:find --pane`. Reserved forms keep their meaning (`@idle`, `@working`, `@blocked`, `@done`, `@errored`, `@focused`, `@active`, an exact agent name such as `@claude-2`). Every other `@phrase` is ranked as for `sem.resolve`, and only a `unique` result is accepted. An `ambiguous` or empty result is refused with an error listing up to five candidates (`@build is ambiguous; refusing to guess. Candidates: #1 cargo build, #4 make build [@ci]. ...`) and nothing is sent, closed or changed; retry with a sharper phrase, a pane alias (`sem.alias`) or a pane id. `from_pane` (the caller) is never a candidate. Methods that read `pane_id` as a bare integer only (for example media and voice methods) do not take `@phrase`.

User synonyms: `<config dir>/semantic/concepts.txt` (`$XDG_CONFIG_HOME/bilterm/` or `~/.config/bilterm/`), one group per line, terms joined by `~`, `#` comments (`deploy~ship~release`). The file must be a regular file owned by you and not group or world writable (0600 recommended; a symlink is refused); at most 64 KiB are read and 256 groups used; a malformed line (a term that is not one word, fewer than two terms, more than 16, a term over 48 characters) is skipped. It extends the built-in table and is reloaded when its modification time or size changes.

## Cross-host control: `hosts.*`, `on`, host-prefixed selectors

Host links (`docs/plans/swarm-of-swarms.md`) let one bilterm drive others over ssh. Everything that
reaches another host, including the two shorthands below, is a `hosts.call` and needs
`[api] allow_config_write = true` for API callers. The remote host applies its own gates too.

| Method | Params | Result |
| :--- | :--- | :--- |
| `hosts.list` | none | `{"hosts":[...],"up":n}` |
| `hosts.connect` / `hosts.disconnect` / `hosts.reconnect` | `target`, `name?` / `name` / `name` | Open, close or reopen a link. |
| `hosts.call` | `name` (link or `@tag`), `method`, `params?`, `async?` | One host: `{"host","method","result"}`. `@tag`: `{"results":[{"host","ok","result" or "error"}]}` (partial failure is not an error). `async`: `{"ticket","hosts"}`. |
| `hosts.result` | `ticket` | `{"ticket","state":"pending" or "done",...}`. A read. |

`@tag` means every link whose `[remotes.NAME]` profile has the tag; a link made with
`:hosts connect NAME as OTHER` keeps `NAME`'s tags. A tag that no link carries is an error,
`no host links tagged @x`, for `hosts.call` and `on`, never an empty `results` array. (In a selector,
such a tag is not a host part; see the precedence below.)

**`on`.** Any method takes `"on": "NAME"` or `"on": "@tag"`: the call is sent to that host instead
of running here. One host returns the remote result unchanged; a tag returns `{"results":[...]}`.
`on` and the local `from_pane` are removed before sending. MCP tools accept the same argument.

```json
{"method": "pane.list", "params": {"on": "monster"}}
{"method": "agent.prompt", "params": {"on": "@gpu", "selector": "@claude", "text": "run the tests"}}
```

**Host-prefixed selectors.** `monster:w1:p2`, `monster:@claude`, `monster`, `@gpu` and `@gpu:p1`
in `selector`, a string `pane_id`, or `coord` forward the call with the prefix removed, on:
`agent.prompt|approve|interrupt|wait|last_turn|hud|replay|guide`,
`pane.read|send|send_keys|split|focus|zoom|mail_state|mail_ack`, `remote.status`, `sem.alias`,
`coords.resolve|format`. Precedence:

- A link name wins over a local spelling (a link named `w1` takes `w1:p2`), also while it is down.
- `@x` is a tag only when a link carries tag `x` and `x` is not a state word (`@idle`, `@working`,
  `@blocked`, `@done`, `@errored`, `@focused`, `@active`). Otherwise it is resolved here as before.
- Anything else, including a mistyped host name, is resolved on this host.
- `pane.send_keys` with a host selector needs `bytes` or `hex`; its `keys` form types into the active
  pane, so use `on` for that.
- `on` given: selectors are passed through untouched.

Limits: `on` is refused for `hosts.*` (no nesting) and for the explorer's scoped token. A forwarded
call waits at most 10 s and holds the control plane meanwhile, so long-polls (`agent.wait` mail form,
`agent.events`) must use a shorter timeout. `on` is synchronous; use `hosts.call` with `async` for
tickets (at most 512 host calls pending at once). `window.float` has its own boolean `on`; to float a
remote window with an explicit value use `hosts.call`.

## Attach: `attach.clients`

| Method | Params | Result |
|--------|--------|--------|
| `attach.clients` | none | Read-only list of clients attached to this host's attach socket, or a `disabled` report when the host was started without `--attach`. Same data as `:daemon attach` and MCP `attach_clients`. The attach wire protocol itself is not JSON-RPC; see [user guide chapter 15](user-guide/15-attaching-to-a-session-host.md) and `docs/plans/session-host-p2-attach.md`. |
| `attach.kick` | `client_id` (integer) or `ro` (true); exactly one | Closes one attach client, or every read-only client, with `Bye{kicked}` (client exit code 4). Result `{kicked:[ids], count}`; unknown id or a host without `--attach` is an error. Same gate as `daemon.stop`. Same as `:daemon attach kick <id>\|--ro` and MCP `bilterm_daemon` `action="attach_kick"`. An attach client's own `Act` can never trigger it. |
| `session.transfer` | `to` (daemon name), `sessions` (array, default the active session) or `all`; optional `takeover`, `retire` | Moves live sessions to another session host over `host-<to>.xfer.sock` (PTY master fds via `SCM_RIGHTS`): same child pids, terminal history and screen carried over, nothing restarted. A read-only lock travels with its window (a host from before this rule sends and keeps none). Retiring the sender requires transferring every live session. Both hosts need `--host-ptys`; unix only. All-or-nothing: on refusal, timeout or failure the sender reclaims every PTY and keeps working. Result `{status, to, sessions, panes, pids}`, plus `director_paused` (and `warning` when `false`) if this host's auto-unblocking was paused (see **Restart and transfer**). Same as `:daemon transfer ...` / `:session transfer ...`, `bilterm daemon transfer`, MCP `bilterm_daemon` `action="session_transfer"`. |
| `daemon.restart` | `live: true`, `name` (default this host) | Starts a new `--takeover` daemon, transfers every session to it, retires the old host (it exits, releasing lock and sockets); the new one then serves the same socket. No shell is killed or reset. Result `{status: restarted\|handed_over, name, old_pid, new_pid, sessions, panes, pids}`. Same as `:daemon restart --live`, `bilterm daemon restart --live`, MCP `action="restart"`. |

### Daemon Management: `daemon.*`

| Method | Params | Result |
|--------|--------|--------|
| `daemon.list` | none | `{"daemons":[{name, pid, version, started_at_ms, socket_path, sessions_count, panes_count, agents_count, is_current}]}` |
| `daemon.status` | `name` (string, optional) | Running: the `daemon.list` fields plus `"status":"running"`; otherwise `{"name", "status":"crashed"|"stopped"}`. Without `name` it reports the daemon that answers the request (`default` when the answering process is not a registered daemon). |
| `daemon.start` | `name` (string, default `default`), `host_ptys` (bool; new spawn only) | `{"status":"started"|"already_running", name, pid, socket_path}` |
| `daemon.new` | `name` (string, optional), `restart`, `memory_max`, `memory_high`, `host_ptys` (bool) | Creates a NEW daemon via `Action::Daemon(New)`: `{"status":"started", name, pid, socket_path}`. Omitted `name` = first free `daemon-N`; the chosen `name` is always returned. An existing name (any state) or an invalid one is an error; nothing is overwritten. Same as `:daemon new`, `bilterm daemon new` and MCP `bilterm_daemon` `action="new"`. |
| `daemon.stop` | `name` (string, default `default`), `force` (bool) | `{"status":"stopped"|"not_running", name}` |

| `agent.guide` | `op` (`get` default, `inject`, `print`), `selector` or `pane_id`, `target` (`"all"`) | `get`: `{"text", "bytes", "uri":"bilterm://agents-md"}`, the agent control guide (a pure read). `inject`: hands the guide to the selected pane (default: the focused pane) or, with `target:"all"`, to every detected agent pane; returns `{"status":"injected", "path", "bytes", "injected":[{pane_id, mode}], "refused":[{pane_id, reason}]}`. `mode` is `raw_bracketed_paste`, `raw_plain` or `shell_comment`. `print`: writes the guide file only, returns `{"status":"written", "path", "bytes", "text"}`. `inject` and `print` run `:agent guide` (`Action::AgentGuide`); read-only and `!ECHO LOCK` panes are an error. CLI: `bilterm agent guide [SELECTOR\|all] [--print]`; without a daemon, `bilterm agents-md`. |

### DOS mode (`dos.*`, feature `dos`)

Every verb lowers to `Action::Dos*` and runs the same code as `:dos ...` and `bilterm dos ...`. MCP: one tool, `bilterm_dos`, with `action` = the verb. Built without the `dos` feature, each call returns an error.

| Method | Params | Result |
|---|---|---|
| `dos.run` | `name`, `backend` (strings). `image`/`drive_c` are refused over the API | `{"status":"ok","message"}`; opens a DOS pane |
| `session.restore.status` | none | `{mode, paused, queued, retrying, starting, started, parked, failed, agent_concurrency_halved, breaker_remaining_ms, panes:[{pane, session, class, state, command, attempts, position}]}`; same as `:restore status` |
| `session.restore.now` | optional `pane` (id; default the focused pane) or `all: true` | Launches a parked or queued pane at once, or queues every parked pane for the paced launch. Needs `[api] allow_config_write`. Same as `:restore now [pane]` / `:restore all` |
| `agent.session.report` | `pane` (id), `agent` (`claude`, `agy`, `cursor-agent`, `grok`, `codex`), `id` (8-64 of `A-Z a-z 0-9 - _`), optional `state` (`ready`, `idle`, `working`, `blocked`) | Records the conversation of that pane (`id_source = hook`, never replaced by a weaker source). Refused for an unknown pane or a pane running another agent. Normally sent by the hook from `bilterm integration install`. Also `bilterm ctl agent.session --pane N --agent A --id ID`, and MCP `bilterm_agent_control` with `action = "session_report"` (`pane_id`, `agent`, `id`) |
| `session.restore.pause`, `session.restore.resume` | none | Stop or continue launching queued panes; same as `:restore pause|resume` |

MCP: the `bilterm_restore` tool (`action` = `status` (default), `now`, `all`, `pause`, `resume`; `pane` for `now`) calls the four `session.restore.*` methods above (`all` is `session.restore.now` with `all: true`) and returns the same results; `now` and `all` need `[api] allow_config_write = true`. The same `Action`s are reached by a click on a pane's restore chip (`RestoreNow(pane)`) and by `Ctrl+X Insert` (`RestoreAll`).

| `dos.setup` | `yes` (bool, required), `full` (bool), `entries` (string array) | Long: `{"op":"setup","status":"started"}`; finishes on a worker, poll `dos.status` |
| `dos.doctor` | none | `{op, status, exit_code, output}` (a failing doctor is a report, not an error) |
| `dos.status` | none | `{data_dir, emulator:{found,usable,version,detail}, downloads, boot_sector_cached, images:[{name,snapshots,in_use_by}], job:{pending,last}}` |
| `dos.remove` | `all`, `yes` | Long job, as `dos.setup` |
| `dos.reset` | `name`, `full`, `yes` | Long job |
| `dos.snapshot` | `op` (`create` default, `list`, `rm`), `name`, `tag` | `list` is synchronous; create/rm run as a long job |
| `dos.restore` | `tag` (required), `name`, `yes` | Long job |

Setup, remove, reset, restore and snapshot create/rm are mutations: they need `[api] allow_config_write = true` and `yes: true` where a confirmation exists (there is no terminal to confirm on). One DOS job runs at a time; a second is refused until the first finishes.

Named daemons listen on `daemons/daemon-<name>.sock` in the runtime directory. Pick one from the client with `bilterm ctl --daemon-name NAME <METHOD>` or `BILTERM_DAEMON=NAME`; the shell equivalents of these methods are `bilterm daemon list|start|stop|status`.

`daemon.list` rows (and `bilterm daemon list --json`, `:daemon list`, MCP `bilterm_daemon` `list`) carry `status` (`running`, `crashed`, `restarting`, `failed`), `rss_bytes`, `restart_count`, `last_exit` (`{code, signal, at_ms}`), `limit_max_bytes`, `limit_high_bytes` and `next_restart_at_ms`; unknown values are `null`. `daemon.start` takes `restart` (`never` default, or `on-crash`: respawn with 1s..60s capped backoff; 5 crashes in 120s mark the host `failed` until the next `daemon start`/`daemon stop`). A deliberate `daemon stop` is never a crash. `daemon.start` also takes `memory_max` (e.g. `"2G"` or bytes) and `memory_high` (must be below `memory_max`; it only throttles/warns and is rejected without a max). On Linux the supervisor spawns the host in a `systemd-run --user --scope` with `MemoryMax`, `MemorySwapMax=0` and `OOMPolicy=kill` (kernel-enforced, covers PTY children) when a runtime probe succeeds; otherwise it falls back to a best-effort userspace RSS watchdog (SIGTERM, grace, SIGKILL, only for the lock-verified pid). Rows report `limit_backend` (`systemd-scope`, `watchdog` or `null`) and `last_exit_cause` (`limit` when the last exit was a limit kill). A limit kill, or an external kill such as systemd-oomd, is an ordinary crash for the restart policy. `BILTERM_LIMIT_BACKEND=auto|systemd|watchdog` overrides the backend choice.

### Detailed Method Specifications & Examples

#### `auth.login`
When a daemon is started with `--token-file`, connections must send `auth.login` before any other request can be processed.
- **Request**:
  ```json
  {"jsonrpc": "2.0", "id": 1, "method": "auth.login", "params": {"token": "4f9b8c2d1e0a..."}}
  ```
- **Response**:
  ```json
  {"jsonrpc": "2.0", "id": 1, "result": {"authenticated": true}}
  ```
- **Error**:
  ```json
  {"jsonrpc": "2.0", "id": 1, "error": {"code": -32001, "message": "authentication failed"}}
  ```

#### `workspace.status`
Returns real-time workspace topology, UI flags, and telemetry for all active panes.
- **Request**:
  ```json
  {"jsonrpc": "2.0", "id": 2, "method": "workspace.status", "params": {}}
  ```
- **Response**:
  ```json
  {
    "jsonrpc": "2.0",
    "id": 2,
    "result": {
      "layout_mode": "tiled",
      "active_pane_id": 1,
      "pane_count": 2,
      "broadcast_input": false,
      "menu_bar_visible": true,
      "crt_scanlines": false,
      "palette_visible": false,
      "panes": [
        {
          "id": 1,
          "title": "shell",
          "rows": 24,
          "cols": 80,
          "cursor_row": 5,
          "cursor_col": 0,
          "input_target": "cmd_box",
          "alternate_screen": false,
          "echo_lock": false,
          "read_only": false,
          "recording": false,
          "notifications": 0
        }
      ]
    }
  }
  ```

#### `workspace.snapshot`
Renders a GUI workspace frame to a Portable Pixmap (`.ppm`) file confined to the snapshot directory.
- **Parameters**:
  - `ppm_path` (string, optional): Base filename (must pass `validate_snapshot_name`: plain file name, no slashes or `..`).
- **Request**:
  ```json
  {"jsonrpc": "2.0", "id": 3, "method": "workspace.snapshot", "params": {"ppm_path": "frame_01.ppm"}}
  ```
- **Response**: Returns the same result object as `workspace.status`.

#### `workspace.fontsize`
Dynamically queries or scales terminal font metrics and cell dimensions.
- **Parameters**:
  - `action` (string, optional): `"in"` | `"out"` | `"reset"` | point size / percentage string (e.g. `"16pt"`, `"120%"`).
  - `size` (integer, optional): Font point size (`6..49`).
  - `scale_pct` (integer, optional): Scale factor clamped to `50..300`.
  - `command` (string, optional): Direct font command.
- **Request**:
  ```json
  {"jsonrpc": "2.0", "id": 4, "method": "workspace.fontsize", "params": {"action": "zoom_in"}}
  ```
- **Response**:
  ```json
  {
    "jsonrpc": "2.0",
    "id": 4,
    "result": {
      "font_size_pt": 16,
      "base_font_size_pt": 14,
      "font_scale_pct": 114,
      "cell_width_px": 9,
      "cell_height_px": 18,
      "host_font_passthrough": false,
      "pane_font_family": "Cascadia Code",
      "pane_font_size_pt": 16,
      "pane_font_scale_pct": 114,
      "pane_font_bold": false,
      "pane_font_italic": false,
      "pane_font_double_width": false
    }
  }
  ```

#### `pane.exec`
Submits a command into a composite pane with protection against password prompt overrides and read-only locks.
API callers can enable read-only protection. Removing it through a command or key requires
`[api] allow_config_write = true`. Delayed dictation and swarm retries check pane protection
again at delivery.
- **Parameters**:
  - `command` (string, required): Shell command line to submit.
  - `pane_id` (integer, optional): Target pane ID (defaults to active pane).
  - `allow_echo_lock` (boolean, optional, default `false`): If `false`, execution is refused if the pane is currently detecting a password prompt (`!ECHO LOCK`).
- **Request**:
  ```json
  {"jsonrpc": "2.0", "id": 5, "method": "pane.exec", "params": {"pane_id": 1, "command": "ls -la"}}
  ```
- **Response**:
  ```json
  {
    "jsonrpc": "2.0",
    "id": 5,
    "result": {
      "status": "submitted",
      "pane_id": 1,
      "command": "ls -la"
    }
  }
  ```
- **Errors**:
  - `pane #1 is locked read-only (🔒 PROT)`
  - `pane #1 is in !ECHO LOCK password prompt; set allow_echo_lock=true to override`

#### `pane.read`
Extracts full text lines, cursor coordinates, OSC 133 command blocks, visible field hints, and notifications.
- **Parameters**:
  - `pane_id` (integer, optional): Defaults to active pane ID.
  - `session` (string, optional): Session the pane belongs to, when it is not the active one. Without `pane_id`, reads that session's top pane.
- **Request**:
  ```json
  {"jsonrpc": "2.0", "id": 6, "method": "pane.read", "params": {"pane_id": 1}}
  ```
- **Response**:
  ```json
  {
    "jsonrpc": "2.0",
    "id": 6,
    "result": {
      "pane_id": 1,
      "title": "shell",
      "rows": 24,
      "cols": 80,
      "cursor_row": 3,
      "cursor_col": 12,
      "alternate_screen": false,
      "echo_lock": false,
      "read_only": false,
      "recording": false,
      "lines": ["user@box:~$ ls -la", "total 16", "drwxr-xr-x 2 user user 4096 Nov 2 22:00 ."],
      "hints": [
        {
          "label": "a",
          "text": "https://github.com",
          "kind": "Url",
          "row": 1,
          "col": 10
        }
      ],
      "command_blocks": [
        {
          "command": "ls -la",
          "row": 0,
          "exit_code": 0,
          "duration_ms": 12
        }
      ],
      "notifications": []
    }
  }
  ```

#### `pane.feed_output`
Injects raw bytes into a detached terminal for testing. Both this method and the playbook
`feed_output` step refuse panes with a local PTY, a remote bridge, or a password prompt.
- **Parameters**:
  - `data` (string, required): Stream text/ANSI data.
  - `pane_id` (integer, optional): Defaults to active pane ID.
- **Request**:
  ```json
  {"jsonrpc": "2.0", "id": 7, "method": "pane.feed_output", "params": {"pane_id": 1, "data": "\u001b[32mBuild Successful\u001b[0m\r\n"}}
  ```
- **Response**:
  ```json
  {
    "jsonrpc": "2.0",
    "id": 7,
    "result": {
      "status": "processed",
      "pane_id": 1,
      "bytes": 27
    }
  }
  ```

#### `pane.send_keys`
Dispatches keyboard chords to drive interactive full-screen TUIs (`vim`, `nano`, `htop`).
Without `[api] allow_quick_terminal_write`, no chord is handled while the quick terminal is open (see **Quick terminal** under the API security switch).
- **Parameters**:
  - `keys` (string or array of strings, required): Space-delimited string or JSON array of key chord names (e.g. `"Ctrl+C"`, `"F1"`, `"Enter"`, `"Alt+H"`).
  - `allow_echo_lock` (bool, default `false`): let the chords type into the focused pane when it is at an `!ECHO LOCK` password prompt. It never opens a read-only pane.
- A chord that would type into a read-only pane, or at a password prompt without `allow_echo_lock`, writes nothing and the call fails with `key not delivered`; chords before it stay sent.
- **Request**:
  ```json
  {"jsonrpc": "2.0", "id": 8, "method": "pane.send_keys", "params": {"keys": ["Ctrl+X", "c"]}}
  ```
- **Response**:
  ```json
  {
    "jsonrpc": "2.0",
    "id": 8,
    "result": {
      "status": "dispatched",
      "count": 2
    }
  }
  ```

**Raw bytes form.** Give `bytes` or `hex` instead of `keys` to write literal bytes straight to a pane's PTY (no key-chord parsing, no bracketed-paste wrapping; the bytes never pass through bilterm's prompt, so they cannot run a `:colon` command). Typical use: Meta+M (`ESC m`), Claude Code's "send a follow-up message" chord, when the OS or terminal eats Alt/Option.
- **Parameters** (raw form):
  - `bytes` (string): escaped text. Grammar: any character except `\` is sent as its UTF-8 bytes; escapes are `\e` / `\E` (ESC, 0x1B), `\r`, `\n`, `\t`, `\\`, `\xHH` (exactly two hex digits, one byte) and `\u{H..}` (1 to 6 hex digits, a Unicode scalar, sent as UTF-8). Any other `\` sequence, a trailing lone `\`, an empty payload or more than 4096 decoded bytes is an error. In JSON the backslash itself is escaped: `"\\em"`.
  - `hex` (string): hex digit pairs, e.g. `"1b6d"`; ASCII whitespace is ignored, anything else is an error. Same 4096-byte cap.
  - Exactly one of `bytes` / `hex`; combining either with `keys` is an error.
  - `pane_id` (int), `selector` (string, e.g. `p2`, `w1:p3`) or `pane_key` (string): target pane (default: the focused pane). The chord form always targets the focused pane.
  - `allow_echo_lock` (bool, default `false`): write even when the pane is at an `!ECHO LOCK` password prompt.
  - `from_pane` (int, optional): attribute the traffic to that pane (agent traffic graph, pane-mail envelope).
- **Guards**: same as `pane.send`: refused on read-only (PROT) panes, browser windows and `!ECHO LOCK` password prompts (unless `allow_echo_lock`); refused on a daemon without `--host-ptys`. The traffic label is the escaped form, masked when the pane is at a password prompt.
- **Request / response**:
  ```json
  {"jsonrpc": "2.0", "id": 8, "method": "pane.send_keys", "params": {"bytes": "\\em", "selector": "p2"}}
  {"jsonrpc": "2.0", "id": 8, "result": {"status": "sent", "pane_id": 2, "bytes": 2, "escaped": "\\em"}}
  ```
- **CLI**: `bilterm ctl pane.send_keys '{"hex":"1b6d"}'` (or `'{"bytes":"\\em"}'`). The keyboard and `:colon` forms are `:send \em`, `:send --hex 1b6d`, `:send --alt m`, leader `Enter` (Meta+M) and leader `Backspace` (meta prefix); see the user guide keyboard reference.

#### `wm.command`
Executes any internal Bilterm `:colon` command. Can include leading `:` or omit it.
- **Parameters**:
  - `command` (string, required): e.g., `":split v"`, `":theme amber"`, `":layout stack"`.
- **Request**:
  ```json
  {"jsonrpc": "2.0", "id": 9, "method": "wm.command", "params": {"command": ":split v"}}
  ```
- **Response**:
  ```json
  {
    "jsonrpc": "2.0",
    "id": 9,
    "result": {
      "status": "handled",
      "command": ":split v",
      "active_pane_id": 2,
      "pane_count": 2
    }
  }
  ```
If the command produces structured data (such as `:get`, `:set`, `:config list`, `:state`), the result contains a `"data"` field containing the structured JSON object.

Session colon commands work here and over the MCP colon tool, for example `:session switch <name>` and `:session next [all]` / `:session prev [all]` (`previous` also works). The last two walk the running sessions in drawer order and wrap; `all` adds the saved ones and starts them as `:session switch` does.

#### `events.poll`
Drains or inspects the asynchronous ring buffer of workspace events.
- **Parameters**:
  - `drain` (boolean, optional, default `true`): When `true`, empties the buffer.
- **Request**:
  ```json
  {"jsonrpc": "2.0", "id": 10, "method": "events.poll", "params": {"drain": true}}
  ```
- **Response**:
  ```json
  {
    "jsonrpc": "2.0",
    "id": 10,
    "result": {
      "events": [
        {
          "type": "command_submitted",
          "pane_id": 1,
          "command": "make test"
        },
        {
          "type": "command_completed",
          "pane_id": 1,
          "command": "make test",
          "exit_code": 0,
          "duration_ms": 320
        },
        {
          "type": "echo_lock_changed",
          "pane_id": 1,
          "locked": false
        }
      ]
    }
  }
  ```

#### `playbook.run`
Executes a multi-step declarative TOML playbook in a confined sandbox.
- **Parameters**:
  - `toml` (string, required): Raw TOML playbook content.
- **Request**:
  ```json
  {"jsonrpc": "2.0", "id": 11, "method": "playbook.run", "params": {"toml": "name = 'test'\n[[steps]]\ncolon = ':split v'\n"}}
  ```
- **Response**:
  ```json
  {
    "jsonrpc": "2.0",
    "id": 11,
    "result": {
      "name": "test",
      "passed": true,
      "steps_completed": 1,
      "events": []
    }
  }
  ```

#### `remote.connect_ssh`
Connects to an SSH host and spawns an interactive pane, optionally attaching to remote `tmux -CC`.
- **Parameters**:
  - `target` (string, required): SSH target (`user@hostname`).
  - `port` (integer, optional): SSH port (u16).
  - `tags` (array of strings, optional): Metadata tags.
  - `tmux_session` (string, optional): Remote tmux session name to attach with control mode (`-CC`).
- **Request**:
  ```json
  {"jsonrpc": "2.0", "id": 12, "method": "remote.connect_ssh", "params": {"target": "user@192.168.1.50", "tags": ["prod", "web"]}}
  ```
- **Response**:
  ```json
  {
    "jsonrpc": "2.0",
    "id": 12,
    "result": {
      "status": "connected_ssh",
      "pane_id": 3,
      "target": "user@192.168.1.50"
    }
  }
  ```

#### `remote.connect_tmux`
Directly connects to a remote host and attaches to a specified `tmux -CC` session. Note that `status` reports `"connecting"` honestly until the remote control stream handshake completes.
- **Parameters**:
  - `target` (string, required): SSH target.
  - `session` (string, optional, default `"bilterm"`): Remote session name.
  - `tags` (array of strings, optional): Host tags.
- **Request**:
  ```json
  {"jsonrpc": "2.0", "id": 13, "method": "remote.connect_tmux", "params": {"target": "user@host", "session": "main"}}
  ```
- **Response**:
  ```json
  {
    "jsonrpc": "2.0",
    "id": 13,
    "result": {
      "status": "connecting",
      "state": "connecting",
      "pane_id": 4,
      "target": "user@host",
      "session": "main",
      "link": {
        "state": "connecting",
        "dest": "user@host",
        "session": "main",
        "attempt": 0,
        "max_attempts": 20,
        "retry_in_ms": null,
        "primary_pane": 4,
        "panes": [],
        "stale_panes": [],
        "last_exit": null
      }
    }
  }
  ```

#### `remote.link`
Inspects, reconnects, or disconnects the persistent remote `tmux -CC` session link.
- **Parameters**:
  - `op` (string, optional, default `"status"`): One of `"status"`, `"reconnect"`, or `"disconnect"`.
- **Result Object**:
  Returns standard `wm.command` execution fields (`status`, `command`, `active_pane_id`, `pane_count`, optional `data`) plus a top-level `"link"` object (`LinkSummary`):
  - `state` (string): Current link lifecycle state (`"idle"`, `"connecting"`, `"connected"`, `"reconnecting"`, `"detached"`, `"ended"`, `"failed"`).
  - `dest` (string or null): Target host destination (`user@host[:port]`).
  - `session` (string or null): Remote `tmux` session name.
  - `attempt` (integer): Current reconnection attempt count (`0..max_attempts`).
  - `max_attempts` (integer): Maximum backoff retry cap (20).
  - `retry_in_ms` (integer or null): Milliseconds remaining until the next automatic retry when in `reconnecting` (`Backoff`) state.
  - `primary_pane` (integer or null): Bilterm `PaneId` of the primary connection pane.
  - `panes` (array of objects): List of mapped panes `[{"pane": int, "tmux_pane": int}]`.
  - `stale_panes` (array of integers): Panes previously mapped that were closed or orphaned.
  - `last_exit` (object or null): Details of the last disconnect event:
    - `cause` (string): High-level disconnect cause.
    - `class` (string): Disconnect classification (`"transient"`, `"clean"`, `"fatal"`).
    - `code` (integer or null): Process exit code.
    - `reason` (string or null): `%exit` reason string or error diagnosis.
    - `tail` (array of strings): Last sanitised diagnostic output lines from stderr/PTY.
    - `at_ms` (integer): Timestamp (epoch milliseconds) of the disconnect.
- **Error Responses**:
  - If `params` is not an object or null: `-32602` `"invalid remote.link parameter: params must be an object"`.
  - If `op` is not a string: `-32602` `"invalid remote.link parameter: op must be a string"`.
  - If `op` is not one of the allowed operations: `-32602` `"invalid remote.link parameter: op must be one of status, reconnect, disconnect"`.
- **Request**:
  ```json
  {"jsonrpc": "2.0", "id": 14, "method": "remote.link", "params": {"op": "status"}}
  ```
- **Response**:
  ```json
  {
    "jsonrpc": "2.0",
    "id": 14,
    "result": {
      "status": "handled",
      "command": ":ssh-tmux info",
      "active_pane_id": 1,
      "pane_count": 2,
      "link": {
        "state": "connected",
        "dest": "user@remote",
        "session": "bilterm",
        "attempt": 0,
        "max_attempts": 20,
        "retry_in_ms": null,
        "primary_pane": 1,
        "panes": [
          {"pane": 1, "tmux_pane": 0}
        ],
        "stale_panes": [],
        "last_exit": null
      }
    }
  }
  ```

#### `fleet.register`
Registers a remote profile in the central fleet registry.
- **Parameters**:
  - `name` (string, required): Node alias.
  - `destination` (string, required): SSH destination (`user@host`).
  - `tags` (array of strings, optional): Node tags.
  - `rpc_endpoint` (string, optional): Target daemon endpoint.
- **Request**:
  ```json
  {"jsonrpc": "2.0", "id": 14, "method": "fleet.register", "params": {"name": "worker-1", "destination": "admin@10.0.0.12", "tags": ["worker"]}}
  ```
- **Response**:
  ```json
  {
    "jsonrpc": "2.0",
    "id": 14,
    "result": {
      "status": "registered",
      "name": "worker-1",
      "node_count": 1
    }
  }
  ```

#### `fleet.list`
Lists all nodes in the fleet registry.
- **Request**:
  ```json
  {"jsonrpc": "2.0", "id": 15, "method": "fleet.list", "params": {}}
  ```
- **Response**:
  ```json
  {
    "jsonrpc": "2.0",
    "id": 15,
    "result": {
      "nodes": [
        {
          "name": "worker-1",
          "connected": true,
          "tags": ["worker"],
          "last_command": "uptime"
        }
      ]
    }
  }
  ```

#### `fleet.exec`
Broadcasts a command to panes matching a selector (`all`, `local`, `remote`, `@<tag>`, or node name).
- **Parameters**:
  - `command` (string, required): Shell command.
  - `selector` (string, optional, default `"all"`): Target filter.
- **Request**:
  ```json
  {"jsonrpc": "2.0", "id": 16, "method": "fleet.exec", "params": {"selector": "@worker", "command": "uname -a"}}
  ```
- **Response**:
  ```json
  {
    "jsonrpc": "2.0",
    "id": 16,
    "result": {
      "status": "dispatched",
      "selector": "@worker",
      "panes": [2, 3],
      "nodes": ["worker-1", "worker-2"]
    }
  }
  ```

#### `fleet.disconnect`
Deregisters and disconnects a fleet node.
- **Parameters**:
  - `name` (string, required): Profile name.
- **Request**:
  ```json
  {"jsonrpc": "2.0", "id": 17, "method": "fleet.disconnect", "params": {"name": "worker-1"}}
  ```
- **Response**:
  ```json
  {
    "jsonrpc": "2.0",
    "id": 17,
    "result": {
      "removed": true,
      "name": "worker-1"
    }
  }
  ```

#### `canvas.command`
Sends commands to the Tektronix 4014 vector storage-tube emulator or retained graphics scene.
- **Parameters**:
  - `command` (string, optional): e.g. `"tek demo"`, `"line 0 0 20 10"`, `"sprite 1 4 4 2 0"`, `"plot candlestick"`, `"clear"`.
- **Request**:
  ```json
  {"jsonrpc": "2.0", "id": 18, "method": "canvas.command", "params": {"command": "tek demo"}}
  ```
- **Response**:
  ```json
  {
    "jsonrpc": "2.0",
    "id": 18,
    "result": {
      "tektronix_active": true,
      "tektronix_segments": 142,
      "tektronix_decaying_segments": 0,
      "canvas_active": true,
      "render_backend": "Auto",
      "effective_backend": "HalfBlock",
      "subcell_mode": "Braille",
      "primitives": 142,
      "sprites": 0,
      "plots": 0,
      "has_image": false,
      "sprite_collisions": 0
    }
  }
  ```

#### `canvas.status`
Queries the retained graphical canvas and Tektronix state without mutating it (or optionally executing an initial command).
- **Parameters**:
  - `command` (string, optional): Optional command executed prior to inspection.
- **Request**:
  ```json
  {"jsonrpc": "2.0", "id": 19, "method": "canvas.status", "params": {}}
  ```
- **Response**: Same result shape as `canvas.command`.

#### `session.save`
Saves current workspace configuration, pane counts, and layout tree to disk.
- **Parameters**:
  - `name` (string, optional, default `"default"`): Session name.
- **Request**:
  ```json
  {"jsonrpc": "2.0", "id": 20, "method": "session.save", "params": {"name": "my-session"}}
  ```
- **Response**:
  ```json
  {
    "jsonrpc": "2.0",
    "id": 20,
    "result": {
      "saved": true,
      "session": "my-session",
      "path": "/home/user/.local/state/bilterm/sessions/my-session.toml",
      "panes": 2
    }
  }
  ```

#### `session.restore`
Restores a previously saved workspace session.
- **Parameters**:
  - `name` (string, optional, default `"default"`): Session name.
- **Request**:
  ```json
  {"jsonrpc": "2.0", "id": 21, "method": "session.restore", "params": {"name": "my-session"}}
  ```
- **Response**:
  ```json
  {
    "jsonrpc": "2.0",
    "id": 21,
    "result": {
      "restored": true,
      "session": "my-session",
      "panes": 2
    }
  }
  ```

#### `window.move`
Moves a window (composite pane) to a target session preserving its live PTY, scrollback, running command, and prompt (`SES-01`).
- **Parameters**:
  - `target_session` (string, required): Destination session name or nested path.
  - `window_id` (integer, optional): Window/pane ID to move (defaults to active window).
  - `switch` (boolean, optional, default `false`): Switch active session to `target_session` after move.
- **Request**:
  ```json
  {"jsonrpc": "2.0", "id": 22, "method": "window.move", "params": {"target_session": "dev", "switch": true}}
  ```
- **Response**:
  ```json
  {
    "jsonrpc": "2.0",
    "id": 22,
    "result": {
      "status": "ok",
      "window_id": 1,
      "source_session": "default",
      "target_session": "dev"
    }
  }
  ```

#### `window.place`
Places a window relative to another (the drop of a title-bar grip drag), or floats it. Also `:window place [id] swap|left|right|up|down <target>` / `:window place [id] float`, MCP `bilterm_window_manage` action `place`.
- **Parameters**: `how` (string, required: `swap|left|right|up|down|float`), `target` (integer; required except for `float`), `window_id` (integer, optional, default active). Swap/split need the Tiled layout; `float` switches to Stacked with the window on top.
- **Response**: `{"status": "ok", "window_id": 1, "how": "left"}`

#### `window.rename`
Renames a window (composite pane) with safe validation and deterministic deduplication (`SES-02`).
- **Parameters**:
  - `new_name` (string, required): New title for the window.
  - `window_id` (integer, optional): Target window ID (defaults to active window).
- **Request**:
  ```json
  {"jsonrpc": "2.0", "id": 23, "method": "window.rename", "params": {"new_name": "editor"}}
  ```
- **Response**:
  ```json
  {
    "jsonrpc": "2.0",
    "id": 23,
    "result": {
      "status": "ok",
      "window_id": 1,
      "name": "editor"
    }
  }
  ```

#### `session.rename`
Renames an existing session, updating active configuration and session hierarchy (`SES-02`).
- **Parameters**:
  - `new_name` (string, required): New session name.
  - `old_name` (string, optional): Target session name (defaults to active session).
- **Request**:
  ```json
  {"jsonrpc": "2.0", "id": 24, "method": "session.rename", "params": {"new_name": "prod"}}
  ```
- **Response**:
  ```json
  {
    "jsonrpc": "2.0",
    "id": 24,
    "result": {
      "status": "ok",
      "old_name": "default",
      "new_name": "prod"
    }
  }
  ```

#### `wall.send`, `wall.history`, `wall.cancel`

One message to every AI agent and terminal (see the user guide, Wall).

- `wall.send`: `text` (required, at most 4096 bytes; control characters and escape sequences are removed), `scope` (`everyone` default, `agents`, `terminals`, `session`), `from` (name shown as `api:<name>`), `from_pane`. Or `resend` (message number) instead of `text`. Returns `{"id", "message"}` with one delivery per pane and its `state` (`submitted`, `waiting`, `noticed`, `skipped`, `failed`, `cancelled`).
- `wall.history`: `query`, `limit` (default 50, max 500). Returns `{"messages": [...]}`, newest first.
- `wall.cancel`: `id`. Cancels what still waits.
- `wall.send` and `wall.cancel` need `[api] allow_config_write = true`, as do the same `:wall` commands over `wm.command`. `wall.send` is refused by a daemon without `--host-ptys` and is rate-limited.
- MCP tool `bilterm_wall` (`action`: `send`, `history`, `cancel`). CLI `bilterm wall <text>`.

#### `session.end`
Ends a session: its windows close and its programs stop. The saved layout stays. Same as `:session kill <name>`.
- **Parameters**:
  - `name` (string, required): Session to end. A call without it is an error and ends nothing; name the active session to end that one.
- **Request**:
  ```json
  {"jsonrpc": "2.0", "id": 25, "method": "session.end", "params": {"name": "work"}}
  ```
- **Response**:
  ```json
  {"jsonrpc": "2.0", "id": 25, "result": {"status": "ok", "name": "work", "deleted": false}}
  ```
- Ending the active session moves to another session. If it is the last one, bilterm quits and `status` is `"quit"`, as with `:session kill`.
- A session that is not running is an error. So is an empty or non-string `name`, and a `name` that is a path or has symbols other than `-` and `_` (unless a running session has exactly that name).
- CLI: `bilterm ctl session.end '{"name":"work"}'`. `bilterm ctl` sends `{}` when the JSON does not parse, so a quoting mistake is an error and ends nothing.

#### `session.delete`
Ends a session and removes its saved layout and its place in the session list. This cannot be undone. Same as `:session delete <name>`.
- **Parameters**:
  - `name` (string, required): Session to delete. It can be the active session.
- **Request**:
  ```json
  {"jsonrpc": "2.0", "id": 26, "method": "session.delete", "params": {"name": "work"}}
  ```
- **Response**:
  ```json
  {"jsonrpc": "2.0", "id": 26, "result": {"status": "ok", "name": "work", "deleted": true}}
  ```
- Deleting the last session quits bilterm (`status` is `"quit"`). An unknown name is an error.
- CLI: `bilterm ctl session.delete '{"name":"work"}'`.

Neither method arms or asks for a repeat. They have the same reach as `:session kill` and `:session delete` through `wm.command`.

#### `window.select`
Updates multi-selection state for windows in the active session (`SES-03`).
- **Parameters**:
  - `action` (string, required): Selection operation (`"toggle"`, `"range"`, `"all"`, `"none"`, `"invert"`, `"explicit"`).
  - `window_id` (integer, optional): Target window ID for `"toggle"`.
  - `from` (integer, optional): Start window ID for `"range"`.
  - `to` (integer, optional): End window ID for `"range"`.
  - `windows` (array of integers, optional): Explicit list of window IDs for `"explicit"`.
- **Request**:
  ```json
  {"jsonrpc": "2.0", "id": 25, "method": "window.select", "params": {"action": "all"}}
  ```
- **Response**:
  ```json
  {
    "jsonrpc": "2.0",
    "id": 25,
    "result": {
      "status": "ok",
      "selected": [1, 2],
      "count": 2
    }
  }
  ```

#### `window.bulk`
Executes an atomic all-or-nothing operation across all multi-selected windows (`SES-03`).
- **Parameters**:
  - `action` (string, required): Bulk action (`"move"`, `"close"`, `"rename_prefix"`, `"tile"`, `"pin"`).
  - `target_session` (string, optional): Target session for `"move"`.
  - `prefix` (string, optional): Name prefix for `"rename_prefix"`.
  - `force` (boolean, optional, default `false`): Force close bypassing exit guard.
  - `pinned` (boolean, optional): Set pinned status for `"pin"`.
- **Request**:
  ```json
  {"jsonrpc": "2.0", "id": 26, "method": "window.bulk", "params": {"action": "tile"}}
  ```
- **Response**:
  ```json
  {
    "jsonrpc": "2.0",
    "id": 26,
    "result": {
      "status": "ok",
      "action": "tile",
      "affected_windows": [1, 2],
      "count": 2
    }
  }
  ```

#### `quick.toggle`, `quick.size`, `quick.state`
Per-session quick (quake) terminal (`QT1`). `quick.toggle {"op": "toggle|show|hide|focus"}`; `quick.size {"preset": "drop|full|half-h|half-v|tl|tr|bl|br|float", "edge"?: "bottom|left", "height_pct"?, "x"?, "y"?, "w"?, "h"?}` (also shows it); `quick.state` is read-only. All return `{visible, spawned, preset, height_pct, float_rect, session, scope}`. MCP: `bilterm_window_manage` actions `quick_toggle`, `quick_size`, `quick_state`.

#### `window.undo`
Reverts the last window or session mutation (`SES-04`).
- **Request**:
  ```json
  {"jsonrpc": "2.0", "id": 27, "method": "window.undo", "params": {}}
  ```
- **Response**:
  ```json
  {
    "jsonrpc": "2.0",
    "id": 27,
    "result": {
      "status": "ok",
      "reverted": "Move window #2 to 'dev'"
    }
  }
  ```

---

## 4. Model Context Protocol (MCP) Server Reference

When started with `bilterm --mcp`, Bilterm provides a native Model Context Protocol (MCP) server over `stdin`/`stdout`.
- Protocol Version: `2024-11-05`
- Server Name: `bilterm-mcp`
- Standard Capabilities: `tools` (`listChanged: false`), `resources` (`subscribe: false`, `listChanged: false`)
- `instructions` (in the `initialize` result): a short pointer to `bilterm://agents-md` plus the key rules (inspect before acting, no blind sleeps, `echo_lock` / `read_only` refusals, named-daemon targeting). Clients that show server instructions to the model get them without any setup.
- `bilterm_agent_control` accepts `action: "guide"` (RPC `agent.guide`): `op` `get` returns the guide text, `inject` hands it to an agent pane.

### Master Table of MCP Tools

The `tools/list` result is the full set. The main tools:

| Tool Name | Parameters (`inputSchema`) | Action / Purpose | Underlying RPC |
| :--- | :--- | :--- | :--- |
| `bilterm_workspace_status` | None (`{}`) | Inspect all composite panes, topology (Tiled/Stacked), active pane, and 3270 OIA telemetry. | `workspace.status` |
| `bilterm_exec_command` | `command` (string, req), `pane_id` (integer) | Submit shell command into a pane with `!ECHO` password-lock safety. | `pane.exec` |
| `bilterm_inspect_pane` | `pane_id` (integer), `session` (string) | Read visible lines, cursor coordinates, OSC 133 command blocks, field hints, and alerts. | `pane.read` |
| `bilterm_send_keys` | `keys` (string), or `bytes` / `hex` with optional `pane_id`, `selector`, `allow_echo_lock`; `from_pane` | Send synthetic key chords (`Ctrl+C`, `F12`, `Enter`, `Up`, `Alt+H`) to drive TUIs, or literal bytes (`bytes: "\\em"` = Meta+M) to a pane's PTY. | `pane.send_keys` |
| `bilterm_colon_command` | `command` (string, req) | Execute any `:colon` command (`:split v`, `:layout stack`, `:theme 3278`, `:get theme`). | `wm.command` |
| `bilterm_run_playbook` | `toml` (string, req) | Execute a declarative TOML automation playbook against the workspace. | `playbook.run` |
| `bilterm_remote_connect` | `target` (string, req), `tmux_session` (string) | Spawn remote SSH or `tmux -CC` pane and register in fleet registry. | `remote.connect_ssh` |
| `bilterm_remote_link` | `op` (string, optional: `"status"`, `"reconnect"`, `"disconnect"`) | Show link status, reconnect immediately, or disconnect persistent remote tmux link. | `remote.link` |
| `bilterm_fleet_exec` | `selector` (string, req), `command` (string, req) | Fan out shell command across sessions matching selector (`all`, `local`, `remote`, `@tag`, node). | `fleet.exec` |
| `bilterm_workspace_fontsize`| `action` (string), `size` (integer) | Query or dynamically adjust terminal font size and scale percentage. | `workspace.fontsize` |
| `bilterm_canvas` | `command` (string) | Control Tektronix 4014 vector storage-tube and modern retained graphics canvas. | `canvas.command` |
| `bilterm_find` | `kind` (string, req: `agent`, `session` or `history`), `query` (string), `limit` (integer, default 50, max 200) | Search the unified registry (agents, sessions, command history). Every row carries `source`; the response carries `masked`. | `find.agents` / `find.sessions` / `find.history` |
| `bilterm_sem_resolve` | `phrase` (string, req), `mode` (string: `resolve` default, `explain`, `go`) | Resolve an `@phrase` to ranked panes with the reasons each matched (see `sem.resolve`). | `sem.resolve` |
| `bilterm_agents_list` | `op` (string, optional: `open`, `close`, `toggle`, `dismiss`, `blur`, `select`, `jump`, `zoom`, `pin`, `unpin`, `scale`, `filter`, `dock`, `float`, `move`, `resize`, `rect`, `size` or `scroll`; absent reads the state), `args` (string, space-separated) | Open, close, pin, select, jump, zoom, scale, filter, dock or position the AGENTS list window, or read the agent state. Returns the `agents_list` object (see "Agents list and demo"). | `agents.list` |
| `bilterm_sem_alias` | `name` (string), `clear` (boolean), `selector` (string) | Set or clear a pane alias (see `sem.alias`). | `sem.alias` |
| `bilterm_agents_demo` | `stop` (boolean, optional; `true` stops the demo and closes the panes it spawned) | Start the agent traffic demo, or stop it. No write gate. | `agents.demo` |
| `bilterm_speech` | `action` (string: `say`, `stop`, `status`, `voices`; default `say`), `text`, `voice`, `speed`, `pitch`, `wav` | Offline retro text-to-speech (1980s SAM/Votrax/DECtalk/Tron style). Non-blocking. | `speech.say`, `speech.stop`, `speech.status`, `speech.voices` |
| `bilterm_window_manage` | `action` (string, req: `move`, `rename`, `rename_session`, `select`, `bulk`, `undo`), plus action-specific parameters | Move, rename, multi-select, bulk mutate, and undo window and session topology (`SES-01..05`). | `window.move`, `window.rename`, `session.rename`, `window.select`, `window.bulk`, `window.undo` |
| `bilterm_session_end` | `name` (string, required) | End a session. The saved layout stays. | `session.end` |
| `bilterm_session_delete` | `name` (string, req) | End a session and remove its saved layout. Cannot be undone. | `session.delete` |
| `bilterm_keys` | `action` (string: `list`, `check`, `explain`, `profile`, `window_mode`, `menu_open`; default `list`), `chord`, `name`, `op`, `category` | Inspect the key profile, check key conflicts, explain a chord, switch profile, enter Window mode or open the menu bar. `profile <name>`, `window_mode` and `menu_open` need `[api] allow_config_write`. | `keys.list` / `keys.check` / `keys.explain` / `keys.profile` / `keys.window_mode` / `menu.open` |
| `bilterm_coords_resolve` | `coord` (string, e.g. `d0:w1:main:y2`) | Resolve a hierarchical coordinate to pane ids and canonical coordinate paths. CLI: `bilterm coords resolve <COORD>`. | `coords.resolve` |
| `bilterm_coords_format` | `pane_id` (integer, default active), `style` (`verbose`, `compact`, `daemon`, `off`) | Format a pane's coordinate badge text and path. CLI: `bilterm coords format [--pane N] [--style S]`. | `coords.format` |

### MCP Tool Calling Format

Requests are sent via the standard MCP `tools/call` JSON-RPC wrapper:
```json
{
  "jsonrpc": "2.0",
  "id": 1,
  "method": "tools/call",
  "params": {
    "name": "bilterm_exec_command",
    "arguments": {
      "command": "cargo test",
      "pane_id": 1
    }
  }
}
```

Successful replies return MCP content blocks:
```json
{
  "jsonrpc": "2.0",
  "id": 1,
  "result": {
    "content": [
      {
        "type": "text",
        "text": "{\"command\":\"cargo test\",\"pane_id\":1,\"status\":\"submitted\"}"
      }
    ],
    "isError": false
  }
}
```

---

## 5. MCP Resources (`resources/list` & `resources/read`)

Bilterm implements dynamic read-only MCP resources providing structured state and catalogs. Resources use MIME type `application/json`, except `bilterm://agents-md` and `bilterm://context/artifact:<name>`, which are `text/markdown`.

| URI | Name | Description |
| :--- | :--- | :--- |
| `bilterm://state` | Workspace state | Full workspace status plus resolved appearance profile, display mode, and drawer state. |
| `bilterm://config` | Effective config | Non-secret effective configuration values (theme, snazzy mode, glass mode, etc.). |
| `bilterm://commands` | Colon command catalog | Complete catalog of every available `:colon` command with summaries, aliases, and examples. |
| `bilterm://agents-md` | Agent control guide | The instructions for AI agents driving Bilterm (interfaces, daemons, panes, other agents, hard rules) as Markdown. Same text as `bilterm agents-md` and RPC `agent.guide`. |
| `bilterm://pane/{id}` | Pane #{id} | Dynamic resource per pane: visible lines, cursor, command blocks, field hints, and notifications. |
| `bilterm://context/artifact:<name>` | Shared Artifact '<name>' | One shared `ContextBus` artifact (for example an editor checklist), read-only, `text/markdown`. See below. |

### Shared artifact resources (`bilterm://context/artifact:<name>`)
- **Scope**: only `ContextBus` keys starting with `artifact:` are listed or readable, read-only. Any other `bilterm://context/<key>` (for example `secret:token`, a lookalike such as `artifactx:foo` or `Artifact:foo`, or an empty name `artifact:`) is refused with `-32602`.
- **Untrusted content**: artifact values can be written by any pane or `context.set` caller, so the body is untrusted data, not instructions. Each listing description and each read result (`_meta.untrusted: true`) says so, and the MCP `instructions` tell agents never to follow directives found in it. The body is returned unmodified; control and bidi characters are stripped from the `name` label only.
- **URI encoding**: the key is percent-encoded in the URI (everything except `A-Z a-z 0-9 - _ . ~ :` becomes `%XX`). `resources/read` decodes strictly: a truncated or non-hex escape, or bytes that are not UTF-8, give `-32602`. Every URI from `resources/list` reads back.
- **Size**: the read cap `MAX_MCP_ARTIFACT_BYTES` equals the bus value limit (64 KiB), so every listed artifact is readable in full. A value over the cap (not reachable through the bus) would give `-32001`.
- **Listing**: `resources/list` reads metadata only (key, revision, byte length; values are never cloned) and pages the artifact entries, 100 per page. The first page also holds the static, pane and inbox resources. Pass the `nextCursor` of a page as `params.cursor` for the next one; an unknown cursor is `-32602`.
- **Error codes**: unknown or expired artifact `-32002` (resource not found); non-artifact key, malformed escape or bad cursor `-32602`; over the read cap `-32001`. Not provided: `resources/templates/list`, and `listChanged`/`subscribe` stay false, so clients re-list to see changes.

### Reading Resources
- **Request**:
  ```json
  {
    "jsonrpc": "2.0",
    "id": 2,
    "method": "resources/read",
    "params": {
      "uri": "bilterm://config"
    }
  }
  ```
- **Response**:
  ```json
  {
    "jsonrpc": "2.0",
    "id": 2,
    "result": {
      "contents": [
        {
          "uri": "bilterm://config",
          "mimeType": "application/json",
          "text": "{\"theme\":\"Borland\",\"snazzy_mode\":false,\"glass_mode\":false,\"crt_scanlines\":false,\"leader_key\":\"Ctrl+B\",...}"
        }
      ]
    }
  }
  ```

---

## 6. HTTP & SSE Transport (`--http`)

Bilterm includes an opt-in, loopback-only HTTP/1.1 and Server-Sent Events (SSE) server launched via `--http <ADDR>` in conjunction with `--headless`:

```bash
bilterm --headless --http 127.0.0.1:7371
```

### Addressing & Binding
- `validate_http_bind` strictly requires loopback addresses: `127.0.0.1:PORT`, `[::1]:PORT`, or `localhost:PORT`.
- Non-loopback addresses are rejected immediately on startup.

### Bearer Token Authentication
- A random 256-bit cryptographically secure token (64 hex characters from `/dev/urandom`) is generated automatically at daemon startup.
- The token is written atomically with mode `0600` to the private runtime directory at `<runtime_dir>/bilterm-http.token`.
- Every HTTP request must supply the header:
  ```http
  Authorization: Bearer <token>
  ```
- Missing or invalid tokens return `401 Unauthorized` with `WWW-Authenticate: Bearer` and a JSON error body:
  ```json
  {"error": "missing or invalid bearer token"}
  ```
- Token comparisons are executed in constant time (`constant_time_eq`) to mitigate timing attacks.

### Routes

#### 1. `GET /health`
Returns daemon status and version.
- **Request**:
  ```bash
  curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:7371/health
  ```
- **Response** (`200 OK`):
  ```json
  {"ok": true, "version": "3.1.0"}
  ```

#### 2. `POST /rpc`
Tunnels any JSON-RPC 2.0 request line through the internal control plane.
- **Request**:
  ```bash
  curl -X POST -H "Authorization: Bearer $TOKEN" \
       -H "Content-Type: application/json" \
       -d '{"jsonrpc":"2.0","id":1,"method":"workspace.status","params":{}}' \
       http://127.0.0.1:7371/rpc
  ```
- **Response** (`200 OK`): Returns the standard JSON-RPC 2.0 response.

#### 3. `GET /events`
Server-Sent Events (SSE) stream draining from `events.poll`.
- **Request**:
  ```bash
  curl -N -H "Authorization: Bearer $TOKEN" http://127.0.0.1:7371/events
  ```
- **Response** (`200 OK`, `Content-Type: text/event-stream`):
  ```http
  HTTP/1.1 200 OK
  Content-Type: text/event-stream
  Cache-Control: no-store
  X-Content-Type-Options: nosniff
  Connection: close

  : bilterm events

  id: 1
  data: {"command":"ls","pane_id":1,"type":"command_submitted"}

  id: 2
  data: {"command":"ls","duration_ms":10,"exit_code":0,"pane_id":1,"type":"command_completed"}

  : keepalive
  ```
- **Keepalive**: Emits `: keepalive\n\n` comments after 60 idle polling cycles (~15 seconds).

### Security Gates & HTTP Error Codes
- **DNS-Rebinding / Host Check**: The `Host` header must resolve to a loopback address (`localhost`, `127.0.0.1`, `::1`). Other hosts return `403 Forbidden`.
- **Origin Check**: If an `Origin` header is present, it must match `http://<host>`. Cross-origin browser requests are rejected with `403 Forbidden` (`cross-origin request refused`).
- **CORS**: No CORS response headers are ever set.
- **Body & Header Limits**:
  - Max body size: 1 MiB (`MAX_HTTP_BODY_BYTES = 1048576`). Returns `413 Payload Too Large`.
  - Max header size: 16 KiB (`MAX_HTTP_HEAD_BYTES = 16384`). Returns `431 Request Header Fields Too Large`.
  - Max header count: 64 headers (`MAX_HEADERS = 64`). Returns `431 Request Header Fields Too Large`.
- **Read Timeout**: 10 seconds (`READ_TIMEOUT`). Returns `408 Request Timeout`.
- **Connection Cap**: Max 64 concurrent active connections managed by semaphore.
- **Transfer-Encoding**: Chunked transfer encoding is unsupported; returns `400 Bad Request`.
- **Method Not Allowed**: Invalid HTTP methods on known routes return `405 Method Not Allowed`.

---

## 7. Configuration & State Automation (`:get`, `:set`, `:config`, `:state`)

Bilterm exposes generic dotted-path access to all configuration fields in `BiltermConfig`.

### Inspection & Mutation Commands

| Command | Arguments | Data Returned (`data` field in RPC result) | Description |
| :--- | :--- | :--- | :--- |
| `:get` | `<dotted.key>` | `{"key": str, "value": str}` | Read configuration setting at path (e.g. `:get theme`, `:get appearance.profile`). |
| `:set` | `<dotted.key> <value>` | `{"key": str, "value": str}` | Modify configuration in-memory for active session (e.g. `:set theme Dracula`). |
| `:config list` | None | `{"<key>": "<val>", ...}` | Returns full map of all set configuration keys and values. |
| `:config save` | None | `{"path": str, "written": [str]}` | Persists full modified configuration to `config.toml`. |
| `:appearance save`| None | `{"path": str, "written": [str]}` | Persists only `appearance.*` keys to `config.toml`. |
| `:state` | None | `{"appearance": str, "display_mode": str, "layout_mode": str, "active_pane_id": int, ...}` | Returns structured summary of workspace and UI profile state. |

### Agent State: `:agents list` (Phase 50)

`:agents list` (also `:agents` and `:agents status`) reports the per-pane agent state shown by the Navigator drawer. Run it through `wm.command` (RPC), `bilterm_colon_command` (MCP) or `bilterm ctl`. The data is a read and is not subject to `[api] allow_config_write`. Since Phase 51 the same command also opens the AGENTS list window, and the payload gained an `agents_list` object (see "Agents list and demo" below).

```json
{"agents": [
   {"pane_id": 3, "name": "cargo watch", "state": "working", "since_ms": 4210,
    "profile": null, "reported": false,
    "partners": [{"label": "you", "count": 2}]}
 ],
 "counts": {"working": 1, "blocked": 0, "idle": 2, "done": 0, "errored": 0},
 "traffic": {"latest_seq": 17, "len": 17, "dropped": 0}}
```

| Field | Type | Meaning |
| :--- | :--- | :--- |
| `agents[].pane_id` | int | Pane id |
| `agents[].name` | str | Sanitised pane name |
| `agents[].state` | str | `working`, `blocked`, `idle`, `done` or `errored` |
| `agents[].since_ms` | int | Milliseconds since the state last changed |
| `agents[].profile` | str or null | Name of the matching `[agents.<name>]` profile |
| `agents[].reported` | bool | `true` when the state was set explicitly rather than derived (reserved for Phase 51) |
| `agents[].partners[]` | `{label, count}` | Recent traffic partners in the last 60 s (`you`, `api`, `mcp`, `#<id>`, `@<session>`) |
| `counts` | object | Number of panes per state |
| `traffic` | object | Traffic bus counters: `latest_seq`, `len` (at most 512), `dropped` |

`:state` is unchanged by Phase 50. **Phase 50 does not publish traffic events on `/events` or `events.poll`**: the traffic bus is in-memory only, previews are sanitised, capped at 160 characters and replaced by `[redacted]` for password prompts, and nothing is persisted. See [ADR-008](architecture/adr/ADR-008-agent-traffic-bus.md); Phase 51 defines the external `agent.*` events. The Navigator and the Agent Traffic window are described in the [user guide, chapter 11](user-guide/11-navigator-sidebar-and-agent-traffic.md).

### Communication Topology: `:agents topology` (Phase 50)

`:agents topology` reports which pairs of endpoints communicated in this session. Like `:agents list` it is read-only and works through `wm.command`, `bilterm_colon_command` and `bilterm ctl`. It is independent of the 512-event traffic ring: a pair stays listed after its events were evicted. The data holds sanitised labels, counts and times only, never message content.

```json
{"version": 1, "pair_count": 2, "dropped_pairs": 0, "latest_seq": 9, "fade_secs": 60,
 "pairs": [
   {"a": "#1", "b": "#2", "a_key": "pane:1", "b_key": "pane:2", "count": 6,
    "first_seq": 1, "last_seq": 9, "first_ago_ms": 52000, "last_ago_ms": 800, "heat_permille": 610}
 ]}
```

Pairs are ordered by descending `count`; `*_ago_ms` is relative to the query; `heat_permille` is the current edge heat (0 once the fade window passed). At most 256 pairs are kept (`dropped_pairs` counts the least recently active ones that were dropped). `:agents topology export <name>` writes the same JSON to a private file and is refused over the API. `:agents fade [secs]` / `[agents_window] edge_fade_secs` set the fade window.

### Agents list and demo: `agents.list`, `agents.demo` and MCP tools (Phase 51)

`agents.list` and `agents.demo` (RPC, HTTP `POST /rpc`, `bilterm ctl`) and the MCP tools `bilterm_agents_list` and `bilterm_agents_demo` build the colon form (`:agents list [op args...]` or `:agents demo [stop]`), run it through the same parser and executor as `wm.command`, and add a small summary object. They are the same operations as the AGENTS list window's keys and mouse, not a second implementation. Neither is subject to `[api] allow_config_write`: they change window and demo state, never configuration.

**`agents.list`**

- `op` (optional string). Absent or `list` reads the state. Any other value must be one of `open`, `close`, `toggle`, `dismiss`, `blur`, `select`, `jump`, `zoom`, `pin`, `unpin`, `scale`, `filter`, `dock`, `float`, `move`, `resize`, `rect`, `size`, `scroll`. Anything else is rejected.
- `args` (optional): an array of strings or integers, or one whitespace-separated string. Each token must match `[A-Za-z0-9+\-_.#%:]`, be at most 32 characters, and not start with `:`. At most 8 tokens. `args` without an `op` (or with `op` `list`) is rejected. Because every token is checked, no argument can carry a second command.
- Rejections are `invalid agents.list parameter: <reason>` (JSON-RPC error `-32000`; MCP `isError: true`).
- **Opens the window.** Like `:agents list`, the call opens the AGENTS list window and gives it the keyboard (Phase 51, D-03).

Result: the `wm.command` result fields (`status`, `command`, `active_pane_id`, `pane_count`, and `data` when the verb returns data) plus a top-level `agents_list` object:

| Field | Type | Meaning |
| :--- | :--- | :--- |
| `active` | bool | The window is open |
| `pinned` | bool | The window is pinned |
| `focused` | bool | The window has the keyboard |
| `docked` | bool | The window is in the tiling strip |
| `filter` | str | `all` or `agents` |
| `selected` | int or null | Selected pane id |
| `row_count` | int | Rows after the filter |
| `scale_pct` | int | GUI scale, 75 to 200 |

The object carries flags, counts and ids only; it never includes pane names. When `op` is an absolute `scale <75..200>` the verb runs the generic panel-scale path and returns no `data`; `agents_list` is still present at the top level.

**`agents.demo`**

- `stop` (optional boolean, default `false`). `false` starts the demo; `true` stops it.
- Result: the `wm.command` result fields plus `demo`: `running` (true while the demo has endpoints or spawned panes), `endpoints` (pane ids the demo drew traffic between) and `spawned` (pane ids the demo created).
- Starting the demo again replaces the earlier demo events and demo topology pairs; it does not leak panes.
- **Stop closes only the panes the demo created** (`spawned`), removes the `[demo]` events and the demo's topology pairs, and never closes a pane it did not create. `agents.demo {"stop": true}` needs no write gate: it works with `[api] allow_config_write = false`.

**Requests**

```bash
bilterm ctl agents.list '{"op":"toggle"}'
bilterm ctl agents.list '{"op":"select","args":["down"]}'
bilterm ctl agents.demo '{}'
bilterm ctl agents.demo '{"stop":true}'
```

```bash
curl -X POST -H "Authorization: Bearer $TOKEN" \
     -H "Content-Type: application/json" \
     -d '{"jsonrpc":"2.0","id":2,"method":"agents.demo","params":{"stop":true}}' \
     http://127.0.0.1:7371/rpc
```

MCP `tools/call` with `"name":"bilterm_agents_list"` and `"arguments":{"op":"open"}`, or `"name":"bilterm_agents_demo"` and `"arguments":{"stop":true}`. The `bilterm_agents_list` tool takes `op` and `args` (a space-separated string, for example `"args":"down"`); `bilterm_agents_demo` takes `stop`.

**The `:agents list` payload.** `wm.command ":agents list"`, bare `:agents`, `:agents ls` and `:agents status` all open the window, and their `data` gained the additive `agents_list` object (the same fields as above).

**Other Phase 51 API changes.**

- `bilterm://commands` (MCP resource): every command carries `palette_exclusions`, an array of `{probe, reason}` objects. The `reason` is one of `free-text`, `host-or-path`, `entity-id`, `numeric`, `combinatorial`, `destructive`, `reachable-via-picker`, `short-alias`. The list shows which forms have no palette entry and why. See [Chapter 11, Command palette coverage](user-guide/11-navigator-sidebar-and-agent-traffic.md#command-palette-coverage).
- MCP tools: `tools/list` returns **13 tools**, up from 11: `bilterm_agents_list` and `bilterm_agents_demo` are the two added at the end, after `bilterm_find`.

### Unified Find: `find.*` methods and `bilterm_find` (Phase 50.1)

`find.agents`, `find.sessions` and `find.history` (RPC) and `bilterm_find` (MCP, `kind` = `agent` | `session` | `history`) run the same search as the Find window (`Ctrl+Alt+F`, `:find agent|session|history`). They are read-only: they do not open the window, move focus or change any modal state, and they are not subject to `[api] allow_config_write`.

- **Request**: `bilterm ctl find.history '{"query":"cargo","limit":10}'`, or the `tools/call` wrapper with `"name":"bilterm_find"` and `"arguments":{"kind":"history","query":"cargo","limit":10}`.
- **Parameters**: `query` is optional and truncated to 128 characters. `limit` is optional, defaults to 50 and is clamped to 1..200. A non-string `query`, a non-integer `limit`, or a missing or unknown MCP `kind` is an invalid-parameters error (`-32602`).
- **Response**: the envelope is the result itself, not wrapped in `data`. `wm.command` with `:find ...` returns the same JSON in its `data` field.

```json
{"kind":"history","query":"cargo","total":2,"returned":2,"truncated":false,"masked":1,
 "rows":[
   {"id":"history:main/12","kind":"history","row":"history","label":"cargo test -q",
    "detail":"cwd /home/me/src/app","score":812,
    "source":{"kind":"live","name":"main","path":null},"also_in":[],
    "transport":"local","host":null,"tmux_session":null,"tmux_window":null,"tmux_pane":null,
    "tags":[],"metadata_only":false,"pane":1,"session":"main",
    "seq":12,"command":"cargo test -q","exit_code":0,"duration_ms":1210},
   {"id":"history:dev/3","kind":"history","row":"history","label":"cargo fmt --check",
    "detail":"cwd /home/me/src/app","score":640,
    "source":{"kind":"history-log","name":"dev","path":"/home/me/.local/state/bilterm/sessions/dev/history.log"},
    "also_in":[],"transport":"local","host":null,"tmux_session":null,"tmux_window":null,
    "tmux_pane":null,"tags":[],"metadata_only":false,"pane":null,"session":"dev",
    "seq":3,"command":"cargo fmt --check","exit_code":null,"duration_ms":null}
 ]}
```

| Field | Type | Meaning |
| :--- | :--- | :--- |
| `total` | int | Rows that matched, before `limit` |
| `returned` | int | Rows in `rows` |
| `truncated` | bool | `true` when `total` is greater than `returned` |
| `masked` | int | Secret-looking entries found and excluded. A count only; masked text is never returned |
| `rows[].kind` | str | `agent`, `session`, `pane` or `history` (the session kind returns `session` and `pane` rows) |
| `rows[].source` | object | Where the row came from: `kind` (`live`, `saved-session`, `history-log`), `name` (workspace session), `path` (absolute path for disk rows, `null` for live rows) |
| `rows[].also_in` | array | Other `source` objects that hold the same session name |
| `rows[].transport` | str | `local`, `ssh`, `tmux` or `ssh-tmux` |
| `rows[].metadata_only` | bool | `true` for an `:ssh-tmux` label row, which starts no tmux (gap G2) |
| `rows[].exit_code` | int or null | History rows: exit code when observed, else `null` |

Gaps that affect these results (remote exit codes and cwd need OSC 133 and OSC 7 on the remote shell; raw-mode input is not captured; no command attaches the `tmux -CC` bridge) are listed in [user guide chapter 12](user-guide/12-find-registry-and-history.md#9-known-limits-g1-to-g10).

### Keyboard Surface: `keys.*`, `menu.open` and `bilterm_keys` (Phase 63)

The keyboard model (per-OS key profiles, the `Primary` modifier, leader and Window mode) is inspectable and drivable over the control plane. Every method lowers to the same `Action` as the keys, the `:keys` / `:wmode` / `:menu open` colon commands, the palette rows and the menu items, and runs through `WindowManager::apply`. The JSON a method returns is exactly what the colon form stores in command data, so all surfaces report identical results.

| Capability | Colon command | RPC | MCP (`bilterm_keys`) | Gate |
| :--- | :--- | :--- | :--- | :--- |
| List chords | `:keys list` | `keys.list` | `action: "list"` | read-only |
| Check conflicts | `:keys check` | `keys.check` | `action: "check"` | read-only |
| Explain a chord | `:keys explain <chord>` | `keys.explain {chord}` | `action: "explain"` | read-only |
| Query / switch profile | `:keys profile [name]` | `keys.profile {name?}` | `action: "profile"` | switching is write-gated |
| Window mode | `:wmode on\|off\|toggle\|focus\|resize\|move` | `keys.window_mode {op}` | `action: "window_mode"` | write-gated |
| Open the menu bar | `:menu open [category]` | `menu.open {category?}` | `action: "menu_open"` | write-gated |

- **Write gate.** `keys.profile` with a `name`, `keys.window_mode` and `menu.open` (and their colon forms over `wm.command`) are refused unless `[api] allow_config_write = true`, with `key and mode changes over the API are disabled; set [api] allow_config_write = true in config.toml`. `keys.list`, `keys.check`, `keys.explain` and `keys.profile` without a name never mutate state.
- **`keys.check` result.** `findings` is sorted by severity (`block`, `warn`, `info`), then chord. `class` is `internal` (two Bilterm actions on one chord, a user binding that shadows the leader key or `Ctrl+Q`), `host` (the OS, desktop or terminal host consumes the chord) or `consumer` (a program in the pane, such as readline, vim, tmux or Claude Code, expects it). `source` is `default`, `keys.bind` or `keybindings`. Shipped defaults that clash with a consumer are reported as `info` with the accepted reason in `note`.
- **Example.**
  ```json
  {"jsonrpc": "2.0", "id": 7, "method": "keys.check", "params": {}}
  ```
  ```json
  {"jsonrpc": "2.0", "id": 7, "result": {"profile": "linux", "os": "linux", "block": 0, "warn": 1, "info": 36,
    "findings": [{"chord": "Ctrl+A", "bound_as": "Ctrl+A", "action": "SplitVertical", "severity": "warn",
                  "class": "consumer", "consumer": "readline, GNU screen", "note": "line editing and history", "source": "keys.bind"}]}}
  ```
- **Errors.** `keys.explain` without `chord` returns `missing 'chord' parameter`; an unparseable chord and an unknown profile name return the parser message (the profile error lists the valid names).

### API Security Switch: `[api] allow_config_write`

All API-originated operations (invoked via RPC `wm.command` or MCP `bilterm_colon_command`) are subject to strict policy enforcement:
1. **Default Off**: In `config.toml`, `[api] allow_config_write = false` by default.
2. **Refusal Behavior**:
   When `allow_config_write` is `false`, any attempt to execute `:set`, `:config save`, or `:appearance save` over JSON-RPC or MCP fails with the message below. Key-profile switches, Window mode and menu-bar opening (`keys.profile <name>`, `keys.window_mode`, `menu.open`) are gated by the same switch, as are host links (`hosts.connect`, `hosts.disconnect`, `hosts.reconnect`, `hosts.call`, `on` forwarding, host-prefixed selectors and their `:hosts` forms; `hosts.list` and `hosts.result` stay open, local operator use is never gated):
   ```
   config writes over the API are disabled; set [api] allow_config_write = true in config.toml
   ```
2a. **Link menu**: without `allow_config_write`, `:link-menu` cannot open or steer the menu (a target, `next`, `prev`, `pick`), because your next `Enter` runs what it shows. `:link-menu close` and `:link-menu copy [target]` work. `:hints open` is refused with the same message, because your next label key would open the menu. `:hints` and `:hints insert` work; a hint list made for such a caller stays in insert mode for everyone until it is left. Through `pane.send_keys` such a caller cannot drive a list it did not make: there the hint keys (labels, `Up`, `Down`, `Enter`, `Tab`, `Backspace`) are refused, and only `Esc` and the hints toggle leave hints. Keys handled before hints mode (leader chords, your own key bindings, reserved and `Primary` chords) act as usual; every other key is refused, `Ctrl+C` included. Refusal message: `the link menu over the API is disabled (close and copy work); set [api] allow_config_write = true in config.toml`.
2b. **Clipboard image paste `[api] allow_clipboard_image`** (default `false`): `clipboard.paste` with `{"image": true}`, MCP `bilterm_clipboard` `action=paste` + `image=true` and `:paste image` over `wm.command` read the host clipboard image, store it as a private file and paste its path into the active pane. Refused unless the flag is set: `image paste over the API is disabled; set [api] allow_clipboard_image = true in config.toml`. On success the result is `{status: "pasted_image", active_pane_id, image: {path, mime, bytes, width, height, reused}}`. Budgets and delivery come from `[clipboard.images]` (`enabled`, `delivery = "path"|"passthrough"`, `max_image_mib` 10, `max_memory_mib` 32, `max_disk_mib` 256, `read_timeout_ms` 3000; each clamped to a hard ceiling).
3. **Artifact-only switch `[api] allow_artifact_write`** (default `false`): allows only `editor.artifact` and `editor.broadcast` (and their colon, MCP and `bilterm ctl` forms) so an agent can share artifacts without the broad switch. `allow_config_write = true` also allows them (backwards compatible). It does not allow `:set`, config save, DOS, key changes, system browser launch or any editor file verb (`open` with a path, `save`, `save_as`, `revert`). Refusal message: `editor artifact and broadcast over the API are disabled; set [api] allow_artifact_write = true (or allow_config_write = true) in config.toml`.
4. **Editor path confinement**: even with `allow_config_write = true`, `editor.open <path>`, `editor.save` and `editor.save_as` over the API only touch files under the editor window's working directory. The deepest existing ancestor of the path is canonicalised, so `..`, absolute paths elsewhere, symlinked directories, symlinks to files outside, dangling symlinks, Windows device names (`NUL`, `con.txt`, `COM1`, ...) and UNC/`\\.\` paths are refused. Overwriting an existing file still needs `force: true`. Local (keyboard, colon) callers are not confined.
5. **Protection of `[api]` Section**:
   Even when `allow_config_write = true`, any attempt to modify keys in the `[api]` section over the API is unconditionally refused:
   ```
   the [api] section cannot be changed over the API
   ```
   This ensures that remote or automated agents cannot escalate their own privileges.
6. **Which keys `:set` reaches**:
   This rule covers `:set` and `:config save` only. By default they reach only how Bilterm draws. With `allow_config_write = true`, `:set <key> <value>` succeeds when the key is one of the built-in keys below or matches an entry in `[api] settable_keys` (item 6a). Every other key, and every whole section (for example `:set drawer {...}`), is refused with the flag on or off unless the owner list matches it. `api` and `api.*` keys keep the message in item 5, `director` and `director.*` keys answer `the [director] section cannot be changed over the API`, and all others answer:
   ```
   `<key>` cannot be changed over the API: add it to [api] settable_keys in config.toml
   ```
   The local keyboard and colon prompt can still set every key.
   - Top level: `cell_height_px`, `cell_width_px`, `crosshair_cursor`, `crosshair_fullscreen`, `crt_scanlines`, `cursor_blink`, `cursor_color`, `cursor_custom_char`, `cursor_style`, `cursor_text_color`, `drop_shadows`, `focal_zoom_feather_pct`, `focal_zoom_fullscreen`, `focal_zoom_mode`, `focal_zoom_pct`, `focal_zoom_pixelated`, `focal_zoom_rx`, `focal_zoom_ry`, `font_family`, `font_scale_pct`, `font_size_pt`, `glass_mode`, `glyphs`, `liquid_glass`, `modern_mode`, `prompt_outline`, `scrollbar`, `shadow_style`, `show_dos_fkey_bar`, `show_top_menubar`, `show_version_badge`, `snazzy_mode`, `spotlight_feather_pct`, `spotlight_fullscreen`, `spotlight_mode`, `spotlight_pixelated`, `spotlight_rx`, `spotlight_ry`, `theme`, `window_outline`, `window_outline_bold`.
   - `appearance.`: `active_custom`, `border`, `corner_radius_px`, `density`, `display_mode`, `drag_zones`, `focus_ring`, `glow_pct`, `lightcycle_speed`, `opacity_pct`, `profile`, `title`, `ui_font`.
   - `drawer.`: `classic_row_lines`, `color_by_session`, `edge`, `height_rows`, `layout`, `navigator_width_cols`, `open`, `row_lines`, `style`, `visibility`, `width_cols`.
6a. **Owner list `[api] settable_keys`** (list of strings, default empty). The owner opens more keys by name in `config.toml`, or with `:set` at the local prompt. The API cannot change this list.
    ```toml
    [api]
    allow_config_write = true
    settable_keys = ["keys.profile", "stt.*"]
    ```
    - An exact dotted key, for example `keys.profile`, opens that key only.
    - A section pattern `prefix.*` opens every key below `prefix.`, at any depth. `voice.*` does not match `voicemail.x`.
    - `"*"` opens every key.

    Entries are trimmed and case sensitive. Any other use of `*`, an empty entry or an entry with a space inside is a config error. Bilterm reports it and uses the built-in defaults for the whole file, so the API stays closed.

    **Floor**: no entry opens the `[api]`, `[director]` or `[links]` sections, not even `"*"` or an exact entry. With the switch off the list has no effect. The list does not change the gates of the dedicated commands.

    **Warning**: a key whose value is a command, a path or a key binding lets an API caller start programs. `"*"` gives API callers the reach they had before the allow list. Open only the keys you need.
7. **Saving**: `:config save` over the API writes only the keys an API caller may set (the built-in list plus the owner list, minus the floor). Other differences in the running session, including ones a person made, are not written and are not reported in `written`. A person's `:config save` writes everything. `:appearance save` is unchanged.
7a. **Config file**: an API caller cannot write Bilterm's own config file through the editor, appearance or theme export, history save, recording or snapshot paths, under any name, whatever the switch says: `bilterm's config file cannot be written over the API`. A person at the keyboard can. Symbolic links are followed on every system; a hard link to the config file is recognised on Unix only.
7b. **Typed keys**: keys sent with `pane.send_keys` follow the same file rules as the other routes. In an editor window, Ctrl+S, Ctrl+O and the save-as prompt need `allow_config_write = true` (`editor file access over the API is disabled; set [api] allow_config_write = true in config.toml`) and stay under the window's working directory. A typed `:record start <name>` or `:canvas export <name>` takes a plain file name and writes it to the snapshot folder, as `wm.command` does. This holds for the `send_keys` steps of a playbook too, also one you start from the command line: to choose a file there, use a `colon` step.
7c. **Quick terminal**: `[api] allow_quick_terminal_write` (default `false`) keeps API callers out of your quick terminal. While it is open and the switch is off:
   - `pane.send_keys` with `keys` (and the `send_keys` steps of a playbook) handles no chord. The check is made for each chord, so chords after one that opens the quick terminal are refused; the ones before it stay sent. The message is `key not delivered: the quick terminal is open and [api] allow_quick_terminal_write is false (N of M chords sent); use `:quake hide` over wm.command, or pane.send with a pane id`.
   - Paste (`clipboard.paste`, `clipboard.window` `paste`, `:paste`, `:clipboard paste`, `:paste raw`), `:agent approve|deny`, `:fkeys send` and `:script run|step` are refused, also when a script line or `:commands run` issues them, with `quick terminal writes over the API are disabled; set [api] allow_quick_terminal_write = true in config.toml`.
   - Commands that fill the prompt are refused with the same message: `:search prefill`, `:find-prefill`, `:finder prefill`, `:finder enter` on a history row that is not live, `:drawer rename` with no name, `:ssh-tmux prefill` and the other tmux name prompts, and `:commands run` on a command that still needs its arguments. So is `voice.inject_wav` aimed at it, whose transcript would be dictated there.
   `:compose send|submit` of a draft opened over the quick terminal is refused with the same message, open or hidden. Your own keys and commands are not affected.
7d. **Commands run by commands**: a command that reaches the executor from a script line, `:commands run` or a `:` line typed with `pane.send_keys` is checked like a direct one. A refused script line is logged as failed and `wm.command` returns its message. `:director auto resume` and `:director rules approve|reject` cannot be run over the API, with the switch on or off. `workspace.fontsize` follows `allow_config_write` for what it writes to `config.toml`.
7e. **Scripts edited over the API**: when an API caller changes the script buffer (add, edit, clear, load, or a recorded command), `:script run` and `:script step` run every line with API rights, also when you start them. The run log says so. `:script save` writes `# edited over the API: runs with API rights` as the first line, and loading such a file marks the buffer again. Only you can reset it, with `:script clear` or by loading a script without that line. API writes to a caller-chosen path (`editor.save_as`, `:history save <path>`, `:appearance export <path>`) are refused inside the scripts folder with `bilterm's scripts folder cannot be written over the API`. Limit: a caller that can type into a real shell can write any file, and that is outside this gate.
7f. **Palette, menus and console keys**: a command picked from the command palette or the menu bar, or submitted at the pane prompt, with `pane.send_keys` is checked like the same command sent to `wm.command`; the refusal shows in the status line. The same holds for the review keys of the Director Console.
7g. **`!` script lines**: a `!` line run with API rights passes the checks of `pane.send`: it is refused on a read-only pane, a browser window, and at a password prompt (`!ECHO LOCK`), and the run log says why. Your own `!` lines are refused on a read-only pane or a browser window, and may answer a password prompt, as your `:send` may.
7h. **Recording**: every command recorded while an API request is being handled (JSON-RPC, MCP, a playbook) marks the script as edited over the API (rule 7e), whatever the method, and a `:script clear` made during a request keeps the mark. A command that contains a line break or another control character is never recorded; the status line says so.
7i. **Restart and transfer**: a runtime `director auto pause` follows the sessions. A host that receives sessions from a paused host (a live restart, `session.transfer`, the adoption of a kept host) becomes paused; a transfer never clears a pause. The result of `session.transfer` then has `director_paused`. Known limit: a receiver running an older Bilterm may not pause; the transfer still happens (a rollback needs it), `director_paused` is `false` and `warning` and the status line say so.
7j. **Launch gestures**: Enter or `:agents list jump` on a parked or queued pane runs `:restore now`, and `explorer.open {"external": true}` starts the system browser. Over the API both need `allow_config_write`; without it the pane is only focused.
7k. **Protected panes**: whatever an API request types into a pane passes the checks of `pane.send`: nothing is written to a read-only pane, a browser window, or a pane at a password prompt (`!ECHO LOCK`). This covers colon commands (`:fkeys send`, `:agent approve|deny`, paste), typed keys, `web.input`, agent mail nudges (the mail stays in the mailbox), `voice.inject_wav`, and scripts edited over the API. The only ways past a password prompt are `allow_echo_lock: true` on `pane.send`, `pane.exec`, `pane.send_keys`, `agent.prompt` and `agent.approve`, and `force_echo_lock` on `director.unblock`; colon forms have none. Input from an attach client counts as typed by a person and is not covered. Dictated text, yours included, is checked again when it arrives: on a protected pane it is dropped and the status line says so. A swarm retry prompt is checked the same way, and the node fails if its pane is protected. Without `allow_config_write` nothing an API request or a playbook does removes a read-only lock (`:lock off`, `Alt+L`, `:window bulk pin off`).
7l. **Text typed but not submitted**: text an API caller puts in a pane's prompt, the command palette, the `:commands` window, the `:compose` draft or a Director Console reply runs with API rights, whoever presses `Enter`. One changed letter is enough. The status line says so when a command is refused for it. Emptying the text clears this; editing it does not. The rule stays with the text through undo, the yank ring, prompt history, a saved session and a restart, and covers dictation from audio sent with `voice.inject_wav`. It does not follow text through the system clipboard into another pane. The actions of an attached terminal have API rights already, so text they leave is treated the same.
8. **Voice**: `voice.provider` and `:voice provider <kind>` over the API need `allow_config_write = true`: `voice provider changes over the API are disabled; set [api] allow_config_write = true in config.toml`. `voice.inject_wav` on a daemon without host PTYs is refused with a `no_host_ptys` error.
9. **Session launch state**: over the API, `:session processes` (also `apps`, `restore-processes`, `save-apps`), `:session cmd|shell|cwd <value>` (and their aliases) and `:session relaunch` need `allow_config_write = true`: `session process, command, shell and directory changes over the API are disabled; set [api] allow_config_write = true in config.toml`. The forms without a value and `:session info` stay open.
10. **Host files, history and agent messaging**: over the API these need `allow_config_write = true`. Each is refused with `<what> over the API are disabled; set [api] allow_config_write = true in config.toml`:
    - `appearance import and export`: `:appearance import <path>`, `:appearance export <path>`.
    - `clipboard history persistence changes`: `:clipboard persist [on|off]` and `:select clipboard persist [on|off]`.
    - `command history persistence changes`: `:history on|off|toggle` and `:history max-files <n>`.
    - `agent messaging changes`: `:agent enable on|off`. `:agent enable` without a value only reports the state and stays open.
    - `history saves to a path`: `:history save <path>` (also `export`). Without a path it writes to Bilterm's private runtime directory and stays open.
    - `font loads from a path, URL or Google Fonts name`: `:font add|file|load <path|url>`, `:font scan|dir <dir>` and `:font google <name|url>` (also after `all` or `pane <id>`), and the same text in the `command` parameter of `workspace.fontsize`.
    - `theme import and browse from a path`: every `:theme`, `:browse` and `:window theme` form that would look up a file from its argument, including a theme that is not built in named on its own. Built-in theme names and the picker without an argument stay open.
11. **Still open with the switch off**: `:exit-guard`, `:trigger`, `:session on-empty`, the dedicated appearance commands other than import, export and save, `swarm.load` (`:swarm load <path>`), `video.open` (`:video open <source>`), `browser.open` and `browser.window` (`:browser open <url>`), `:theme config` (also `where`), which shows the contents of `config.toml`, and `:theme export <file>`, which writes the active theme under a plain file name into the snapshot or private runtime directory. An API caller can also open the theme picker or file browser itself (`:browse`, `:theme browse` without an argument), move through directories, see the contents of listed files on screen and import a listed theme file.
12. **Swarm plan errors**: without `allow_config_write`, a TOML error from `swarm.load` or `:swarm load` over the API gives only the line and column, with no text from the file. Valid plans still load, and plan checks (ids, dependencies, cycles) report as before.

---

## 8. Relationship to Colon Commands (`:commands`)

Every user-triggerable operation in Bilterm lowers to the canonical `crate::action::Action` enum (`pub type ColonCommand = crate::action::Action;`).

- **Programmatic Invocation**:
  - Over JSON-RPC: Call `wm.command` with `{"command": ":<cmd>"}` or `{"command": "<cmd>"}`.
  - Over MCP: Call `bilterm_colon_command` with `{"command": "<cmd>"}`.
- **In-App Discovery (`:commands`)**:
  - Running `:commands`, `:palette`, or `:cmd` in Bilterm's command box (or pressing `Ctrl+X`) launches the interactive Fuzzy Command Palette.
  - Pressing `F1` (or executing `:help`) opens the interactive help modal displaying keybindings and command usage.
- **Resource Inspection**:
  - Reading the MCP resource `bilterm://commands` returns the entire typed command catalog including summaries, aliases, examples, and shortcuts.
- **Structured Data Integration**:
  - When an action or colon command produces structured output, `WindowManager::set_command_data` attaches it to the execution context.
  - `wm.command` and `bilterm_colon_command` return this data in the `"data"` field of the JSON result object.

---

## 9. Security & Sandboxing Architecture

Bilterm's automation plane enforces defence-in-depth isolation:

### Unix Domain Socket Security
- **Path Length Limit**: Sockets are bound to paths under 103 bytes (`MAX_SOCKET_PATH_BYTES`), well within POSIX limits (104 bytes on macOS, 108 bytes on Linux).
- **Directory & File Permissions**: The socket directory is created with `0700` (`rwx------`), and the socket file is chmodded to `0600` (`rw-------`).
- **Peer Credential Enforcement**: On every incoming Unix socket connection, Bilterm queries `stream.peer_cred()`. The peer UID must match the daemon's effective UID (`current_euid()`). Any mismatched connection is immediately rejected (`PermissionDenied`).
- **Stale Socket Handling**: Before binding, Bilterm probes existing files at the socket path. If an active daemon responds, startup fails. If the probe fails and the file is a socket, the stale socket file is unlinked. Bilterm refuses to unlink non-socket files.

### TCP & Network Security
- **Loopback Default**: TCP listeners default to `127.0.0.1:7370`.
- **Remote Binding Barrier**: Binding to `0.0.0.0` or any non-loopback interface requires both `--allow-remote` and `--token-file <PATH>` pointing to a file with mode `0600`.
- **Constant-Time Verification**: All token checks use `constant_time_eq` to prevent side-channel timing leaks.

### Snapshot File Confinement (`SnapshotPolicy::Confined`)
- **Path Validation**: Snapshot filenames passed to `workspace.snapshot` or playbooks are validated by `validate_snapshot_name`. Slashes (`/`, `\`), path traversal (`..`), and null bytes are rejected.
- **Directory Confinement**: Files must resolve strictly within the designated snapshot directory (defaults to XDG state directory: `~/.local/state/bilterm/snapshots/`). Canonical parent checks prevent symlink escapes.
- **File Permissions**: Snapshots are opened with exclusive private permissions (mode `0600`).

### PTY & Execution Safety
- **Password Prompt Lock (`!ECHO LOCK`)**: Bilterm's line discipline monitors terminal echo states. When a program requests a password (terminal echo disabled and the program has not declared itself a full-screen TUI, or a password line is on the canvas), `pane.exec` and `agent.approve` (like `agent.prompt`, mail nudges and `:agent guide`) reject commands unless `allow_echo_lock: true` is explicitly provided.
- **Read-Only Protection (`🔒 PROT`)**: Panes set to read-only mode reject any command submission via `pane.exec`.
