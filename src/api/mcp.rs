//! Native Model Context Protocol (MCP) Server (`bilterm --mcp` over `stdio` JSON-RPC 2.0).

use std::collections::BTreeMap;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::json::JsonValue;
use super::rpc::AutomationControlPlane;
use crate::error::Result;

impl AutomationControlPlane {
    /// Handles a single Model Context Protocol (MCP) JSON-RPC 2.0 message line (`bilterm --mcp`).
    /// Returns `Some(response_json_line)` for requests, or `None` for notifications.
    pub fn handle_mcp_line(&mut self, line: &str) -> Option<String> {
        let req = JsonValue::parse(line)?;
        let id = req.get("id").cloned();
        let method = req.get("method").and_then(JsonValue::as_str)?;
        let params = req
            .get("params")
            .cloned()
            .unwrap_or_else(|| JsonValue::Object(BTreeMap::new()));

        let id = id?;

        let result: std::result::Result<JsonValue, (i64, String)> = match method {
            "initialize" => Ok(JsonValue::obj([
                (
                    "protocolVersion",
                    JsonValue::String("2024-11-05".to_string()),
                ),
                (
                    "capabilities",
                    JsonValue::obj([
                        (
                            "tools",
                            JsonValue::obj([("listChanged", JsonValue::Bool(false))]),
                        ),
                        (
                            "resources",
                            JsonValue::obj([
                                ("subscribe", JsonValue::Bool(false)),
                                ("listChanged", JsonValue::Bool(false)),
                            ]),
                        ),
                    ]),
                ),
                (
                    "serverInfo",
                    JsonValue::obj([
                        ("name", JsonValue::String("bilterm-mcp".to_string())),
                        (
                            "version",
                            JsonValue::String(crate::version_info::VERSION.to_string()),
                        ),
                    ]),
                ),
                ("instructions", JsonValue::String(crate::agent_guide::MCP_INSTRUCTIONS.to_string())),
            ])),
            "ping" => Ok(JsonValue::Object(BTreeMap::new())),
            "tools/list" => Ok(Self::mcp_tools_list()),
            "resources/list" => self.mcp_resources_list_page(&params),
            "resources/read" => self.mcp_resources_read(&params),
            "tools/call" => {
                if !matches!(params.get("arguments"), None | Some(JsonValue::Object(_))) {
                    return Some(
                        Self::error_response(
                            id,
                            -32602,
                            "Invalid params: 'arguments' must be an object",
                        )
                        .to_json_string(),
                    );
                }
                let tool_name = params.get("name").and_then(JsonValue::as_str).unwrap_or("");
                let args = params
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| JsonValue::Object(BTreeMap::new()));
                let mapped_method = match tool_name {
                    "bilterm_workspace_status" => Some("workspace.status"),
                    "bilterm_exec_command" => Some("pane.exec"),
                    "bilterm_inspect_pane" => Some("pane.read"),
                    "bilterm_send_keys" => Some("pane.send_keys"),
                    "bilterm_colon_command" => Some("wm.command"),
                    "bilterm_run_playbook" => Some("playbook.run"),
                    "bilterm_remote_connect" => Some("remote.connect_ssh"),
                    "bilterm_fleet_exec" => Some("fleet.exec"),
                    "bilterm_workspace_fontsize" => Some("workspace.fontsize"),
                    "bilterm_canvas" => Some("canvas.command"),
                    "bilterm_find" => Some(Self::find_method_for_kind(&args).unwrap_or("")),
                    "bilterm_session_find" => Some(Self::session_find_method(&args).unwrap_or("")),
                    "bilterm_sem_resolve" => Some("sem.resolve"),
                    "bilterm_sem_alias" => Some("sem.alias"),
                    "bilterm_agents_list" => Some(Self::agents_list_method(&args).unwrap_or("")),
                    "bilterm_agents_demo" => Some("agents.demo"),
                    "bilterm_session_map" => Some("session.map"),
                    "bilterm_session_end" => Some("session.end"),
                    "bilterm_session_delete" => Some("session.delete"),
                    "bilterm_remote_link" => Some("remote.link"),
                    "bilterm_tmux" => Some(Self::tmux_method(&args).unwrap_or("")),
                    "bilterm_agent_mail" => Some(Self::agent_mail_method(&args).unwrap_or("")),
                    "bilterm_window_manage" => Some(Self::window_manage_method(&args).unwrap_or("")),
                    "bilterm_daemon" => Some(Self::daemon_method(&args).unwrap_or("")),
                    "bilterm_dos" => Some(Self::dos_method(&args).unwrap_or("")),
                    "bilterm_editor" => Some(Self::editor_method(&args).unwrap_or("")),
                    "bilterm_web_surface" => Some(Self::web_surface_method(&args).unwrap_or("")),
                    "bilterm_drawer_preview" => Some("drawer.preview"),
                    "bilterm_clipboard" => Some(Self::clipboard_method(&args).unwrap_or("")),
                    "bilterm_traffic" => Some(Self::traffic_method(&args).unwrap_or("")),
                    "bilterm_wall" => Some(Self::wall_method(&args).unwrap_or("")),
                    "bilterm_voice" => Some(Self::voice_method(&args).unwrap_or("")),
                    "bilterm_speech" => Some(Self::speech_method(&args).unwrap_or("")),
                    "bilterm_browser" => Some(Self::browser_method(&args).unwrap_or("")),
                    "bilterm_video" => Some(Self::video_method(&args).unwrap_or("")),
                    "bilterm_keys" => Some(Self::keys_method(&args).unwrap_or("")),
                    "bilterm_agent_control" => Some(Self::agent_control_method(&args).unwrap_or("")),
                    "bilterm_tool_registry" => Some(Self::tool_registry_method(&args).unwrap_or("")),
                    "bilterm_director" => Some(Self::director_method(&args).unwrap_or("")),
                    "bilterm_dispatch" => Some(super::rpc_dispatch_jobs::mcp_dispatch_method(&args).unwrap_or("")),
                    "bilterm_restore" => Some(Self::restore_method(&args).unwrap_or("")),
                    "bilterm_coords_resolve" => Some("coords.resolve"),
                    "bilterm_repaint" => Some("ui.repaint"),
                    "bilterm_coords_format" => Some("coords.format"),
                    _ => None,
                };
                match mapped_method {
                    Some(rpc_method) => match if rpc_method.is_empty() {
                        if tool_name == "bilterm_agent_mail" {
                            Err("missing or invalid 'action' parameter: send, broadcast, inbox, ack, list, name or wait".to_string())
                        } else if tool_name == "bilterm_window_manage" {
                            Err("missing or invalid 'action' parameter: list, move, reorder, place, float, session_move, session_reorder, rename, rename_session, select, bulk, undo, quick_toggle, quick_size, quick_state, quick_cwds, quick_cd, minimize, restore, tray_close, tray_move, tray_list, shade, explorer, explorer_open or explorer_focus".to_string())
                        } else if tool_name == "bilterm_daemon" {
                            Err("missing or invalid 'action' parameter: list, status, start, new, stop, switch, host_state, attach_clients, attach_kick, session_transfer, restart, migrate".to_string())
                        } else if tool_name == "bilterm_dos" {
                            Err("missing or invalid 'action' parameter: run, setup, doctor, remove, status, reset, snapshot, restore".to_string())
                        } else if tool_name == "bilterm_editor" {
                            Err("missing or invalid 'action' parameter: open, scratch, artifact, board, save, save_as, wrap, render, check, broadcast, preview, find, undo, redo, goto, revert, insert, text, status, close or menu".to_string())
                        } else if tool_name == "bilterm_web_surface" {
                            Err("invalid 'action' parameter: status, open, external, port or stop".to_string())
                        } else if tool_name == "bilterm_clipboard" {
                            Err("missing or invalid 'action' parameter: list, get, copy, paste, pin, delete, clear, or window".to_string())
                        } else if tool_name == "bilterm_agent_control" {
                            Err("missing or invalid 'action' parameter: hud, replay, watchdog, approve, prompt, last_turn, interrupt, events, wait, guide, pane_list, window_list, pane_split, pane_focus, pane_zoom, pane_send, pane_mail_state, pane_mail_ack, remote_status, workspace_list, workspace_select, workspace_new, workspace_rename or session_report".to_string())
                        } else if tool_name == "bilterm_tool_registry" {
                            Err("invalid 'action' parameter: register, unregister, list, bind, unbind or status".to_string())
                        } else if tool_name == "bilterm_director" {
                            Err("invalid 'action' parameter: queue, inspect, unblock, batch_unblock, snooze, advice, advice_set, advice_clear, advice_request, policy, policy_pause, policy_resume, auto_eval, history, rules, rules_approve or rules_reject".to_string())
                        } else if tool_name == "bilterm_dispatch" {
                            Err("missing or invalid 'action' parameter: spawn, batch, list, status or cancel".to_string())
                        } else if tool_name == "bilterm_keys" {
                            Err("invalid 'action' parameter: list, check, explain, profile, window_mode or menu_open".to_string())
                        } else if tool_name == "bilterm_tmux" {
                            Err("invalid 'action' parameter: list, refresh, new_window, split, new_session, attach, detach, kill_session, kill_window, rename_session, rename_window, select_window or manager".to_string())
                        } else if tool_name == "bilterm_agents_list" {
                            Err("invalid 'view' parameter: tree".to_string())
                        } else if tool_name == "bilterm_traffic" {
                            Err("missing or invalid 'action' parameter: snapshot, history, window, reset, or config".to_string())
                        } else if tool_name == "bilterm_wall" {
                            Err("invalid 'action' parameter: send, history or cancel".to_string())
                        } else if tool_name == "bilterm_session_find" {
                            Err("invalid 'action' parameter: locate, focus, send, beep, flash or select".to_string())
                        } else if tool_name == "bilterm_restore" {
                            Err("invalid 'action' parameter: status, now, all, pause or resume".to_string())
                        } else if tool_name == "bilterm_speech" {
                            Err("invalid 'action' parameter: say, stop, status or voices".to_string())
                        } else if tool_name == "bilterm_voice" {
                            Err("missing or invalid 'action' parameter: toggle, start, stop, cancel, status, provider, or inject_wav".to_string())
                        } else {
                            Err("missing 'kind' parameter: agent, session or history".to_string())
                        }
                    } else {
                        let normalized_args = Self::normalize_window_manage_args(rpc_method, args);
                        self.dispatch_method(rpc_method, &normalized_args)
                    } {
                        Ok(val) => Ok(JsonValue::obj([
                            (
                                "content",
                                JsonValue::Array(vec![JsonValue::obj([
                                    ("type", JsonValue::String("text".to_string())),
                                    ("text", JsonValue::String(val.to_json_string())),
                                ])]),
                            ),
                            ("isError", JsonValue::Bool(false)),
                        ])),
                        Err(err_msg) if err_msg.starts_with("missing ") => {
                            Err((-32602, format!("Invalid params: {err_msg}")))
                        }
                        Err(err_msg) => Ok(JsonValue::obj([
                            (
                                "content",
                                JsonValue::Array(vec![JsonValue::obj([
                                    ("type", JsonValue::String("text".to_string())),
                                    ("text", JsonValue::String(err_msg)),
                                ])]),
                            ),
                            ("isError", JsonValue::Bool(true)),
                        ])),
                    },
                    None => Err((-32602, format!("Invalid params: unknown MCP tool: {tool_name}"))),
                }
            }
            _ => Err((-32601, format!("Method not found: {method}"))),
        };

        Some(match result {
            Ok(res) => JsonValue::obj([
                ("jsonrpc", JsonValue::String("2.0".to_string())),
                ("id", id),
                ("result", res),
            ])
            .to_json_string(),
            Err((code, msg)) => Self::error_response(id, code, &msg).to_json_string(),
        })
    }

    pub fn mcp_tools_list() -> JsonValue {
        let tools = vec![
            Self::mcp_tool_schema(
                "bilterm_workspace_status",
                "Inspect all Bilterm composite panes, layout topology (Tiled/Stacked/Tabbed), focused pane, and 3270 OIA telemetry.",
                &[],
            ),
            Self::mcp_tool_schema(
                "bilterm_exec_command",
                "Submit a shell command into a Bilterm composite pane (or broadcast across panes) with !ECHO password-lock safety.",
                &[
                    ("command", "string", "Shell command to execute"),
                    ("pane_id", "integer", "Optional target pane ID (defaults to active pane)"),
                ],
            ),
            Self::mcp_tool_schema(
                "bilterm_inspect_pane",
                "Read visible terminal lines, cursor coordinates, OSC 133 command blocks, 3270 field hints (URLs, paths, IPs, SHAs), and notifications.",
                &[
                    ("pane_id", "integer", "Optional target pane ID (defaults to active pane)"),
                    ("session", "string", "Session of the pane when it is not the active one (see parked_panes in bilterm_workspace_status)"),
                ],
            ),
            Self::mcp_tool_schema(
                "bilterm_send_keys",
                "Send synthetic key chords (e.g. Ctrl+C, F12, Enter, Up, Alt+H) to the focused pane, or literal bytes (bytes / hex) to any pane's PTY, e.g. bytes \"\\\\em\" = Meta+M.",
                &[
                    ("keys", "string", "Space-separated key chords or single key chord (focused pane)"),
                    ("bytes", "string", "Literal bytes; escapes \\e \\r \\n \\t \\\\ \\xHH \\u{H..}; max 4096 bytes; not with keys"),
                    ("hex", "string", "Literal bytes as hex pairs, e.g. 1b6d (whitespace ignored); not with keys"),
                    ("pane_id", "integer", "bytes/hex only: target pane ID (defaults to active pane)"),
                    ("selector", "string", "bytes/hex only: target selector (e.g. p2, w1:p3)"),
                    ("allow_echo_lock", "boolean", "bytes/hex only: write even at a !ECHO LOCK password prompt"),
                    ("from_pane", "integer", "Attribute the traffic to this pane"),
                ],
            ),
            Self::mcp_tool_schema(
                "bilterm_colon_command",
                "Execute any Bilterm :colon multiplexer command (e.g. :split v, :layout stack, :focus 2, :theme 3278, :trigger add ERROR).",
                &[("command", "string", "Bilterm :colon command")],
            ),
            Self::mcp_tool_schema(
                "bilterm_run_playbook",
                "Execute a declarative TOML automation playbook against the Bilterm workspace.",
                &[("toml", "string", "Declarative playbook TOML string")],
            ),
            Self::mcp_tool_schema(
                "bilterm_remote_connect",
                "Spawn a remote SSH or remote tmux -CC CompositePane and register it in Bilterm's central fleet registry.",
                &[
                    ("target", "string", "SSH destination (user@host) or configured remote profile name"),
                    ("tmux_session", "string", "Optional remote tmux -CC session name to attach"),
                ],
            ),
            Self::mcp_tool_schema(
                "bilterm_fleet_exec",
                "Execute a shell command across local and remote SSH sessions matching a herdr-style selector (all, local, remote, @tag, or node name).",
                &[
                    ("selector", "string", "Fleet target selector: all, local, remote, @tag, or node name"),
                    ("command", "string", "Shell command to fan out across matching sessions"),
                ],
            ),
            Self::mcp_tool_schema(
                "bilterm_workspace_fontsize",
                "Query or dynamically adjust terminal font size and scale percentage (in, out, reset, size pt, or scale_pct).",
                &[
                    ("action", "string", "Optional action: in, out, reset, or size/percentage string"),
                    ("size", "integer", "Optional font point size (6..49) or scale percentage (50..300)"),
                ],
            ),
            Self::mcp_tool_schema(
                "bilterm_canvas",
                "Control the Tektronix 4010/4014 storage-tube vector engine and modern retained graphical canvas (vectors, 2D sprites, plots, images).",
                &[(
                    "command",
                    "string",
                    "Optional canvas command (e.g. 'tek demo', 'line 0 0 20 10', 'sprite 1 4 4 2 0', 'plot candlestick', 'image 24 16', 'clear')",
                )],
            ),
            Self::mcp_tool_schema(
                "bilterm_find",
                "Search the unified registry: live agents, sessions (live first, then saved on disk), command history, or session directories. Every row carries its source (live, saved-session or history-log) and the response a count of masked secret-looking entries.",
                &[
                    ("kind", "string", "What to search: agent, session, history, or dir (required)"),
                    ("query", "string", "Optional fuzzy query (empty lists everything, capped at 128 chars)"),
                    ("limit", "integer", "Maximum rows (default 50, max 500)"),
                    ("include_parked", "boolean", "Include live parked background sessions (default true)"),
                    ("include_daemons", "boolean", "Include remote daemon snapshots (default true)"),
                    ("include_all_history", "boolean", "Search all sessions' history logs (default true)"),
                    ("tool", "string", "Filter by Director tool id"),
                    ("state", "string", "Filter by agent/blocker state"),
                    ("session", "string", "Filter by session name"),
                    ("cwd", "string", "Filter by working directory"),
                    ("cmd", "string", "Filter by command"),
                    ("hist", "string", "Filter by history substring"),
                    ("daemon", "string", "Filter by remote daemon name"),
                ],
            ),
            Self::mcp_tool_schema(
                "bilterm_agents_list",
                "Open, close, pin, select, jump, zoom, scale, filter, dock or position the floating agents-list window, or read the agent state (no op).",
                &[
                    ("op", "string", "Optional operation: open, close, toggle, dismiss, blur, select, jump, zoom, pin, unpin, scale, filter, dock, float, move, resize, rect, size or scroll (absent or list reads the state)"),
                    ("args", "string", "Space-separated arguments, for example `down` or `110`"),
                    ("view", "string", "Optional read view: `tree` returns the GROUPS tree (sessions with windows and status rollups) instead of the list state"),
                    ("root", "string", "With view tree: limit to a node (session:<name>, pane:<session>#<id> or a session name)"),
                    ("depth", "integer", "With view tree: 0 = sessions only, 1 = windows too (default 1)"),
                ],
            ),
            Self::mcp_tool_schema(
                "bilterm_agents_demo",
                "Start the agent traffic demo (default) or stop it and close the panes it spawned.",
                &[("stop", "boolean", "true stops the demo")],
            ),
            Self::mcp_tool_schema(
                "bilterm_remote_link",
                "Show, reconnect or stop the persistent remote tmux link over SSH.",
                &[("op", "string", "status | reconnect | disconnect (default status)")],
            ),
            Self::mcp_tool_schema(
                "bilterm_agent_mail",
                "Agent-to-agent messaging and coordination: send structured messages, check inboxes, acknowledge mail, broadcast, register names, and wait for replies. Every pane already has a default name (shell-1, claude-2, ...); list them with action=list.",
                &[
                    ("action", "string", "Operation: send | broadcast | inbox | ack | list | name | wait (default 'inbox')"),
                    ("to", "string", "Recipient pane name (e.g. claude-2) or #<pane_id> (for send)"),
                    ("from", "string", "Optional sender agent name"),
                    ("body", "string", "Message body text (for send and broadcast, max 8192 bytes)"),
                    ("kind", "string", "Optional message kind (default 'message')"),
                    ("delivery", "string", "Delivery mode: mailbox | nudge | file (default 'mailbox')"),
                    ("reply_to", "integer", "Optional previous message id being replied to"),
                    ("agent", "string", "Target agent name (for inbox and ack)"),
                    ("message_id", "integer", "Specific message id to ack (for ack) or wait for reply (for wait)"),
                    ("unread_only", "boolean", "Only return unacknowledged messages (for inbox)"),
                    ("timeout_ms", "integer", "Timeout in milliseconds (for wait, default 5000)"),
                ],
            ),
            Self::mcp_tool_schema(
                "bilterm_window_manage",
                "Manage Bilterm windows and sessions: move, rename, select, bulk operations (close, move, rename-prefix, tile, pin), undo, and the minimize tray (minimize, restore, tray_close, tray_move, tray_list, shade), and read every session with its windows (explorer) open the explorer page (explorer_open), or focus one window across sessions (explorer_focus).",
                &[
                    ("action", "string", "Operation: list | move | reorder | place | float | session_move | session_reorder | rename | rename_session | select | bulk | undo | quick_toggle | quick_size | quick_state | quick_cwds | quick_cd | minimize | restore | tray_close | tray_move | tray_list | shade | explorer | explorer_open | explorer_focus (required)"),
                    ("on", "boolean", "For float: true = float, false = unfloat, omit = toggle"),
                    ("external", "boolean", "explorer_open: hand the page to the system browser instead of a window"),
                    ("window", "integer", "explorer_focus: window id inside that session (optional)"),
                    ("since", "string", "explorer: epoch from a previous call; unchanged graph answers {unchanged:true}"),
                    ("preset", "string", "quick_size: drop | full | half-h | half-v | tl | tr | bl | br | float | min; quick_toggle uses op: toggle | show | hide | focus | min | restore"),
                    ("op", "string", "For quick_toggle: toggle | show | hide | focus | min | restore"),
                    ("quick", "boolean", "For minimize/restore/shade: target the active session's quick terminal"),
                    ("path", "string", "Target directory path for quick_cd"),
                    ("new", "boolean", "Respawn the quick terminal shell in path (for quick_cd)"),
                    ("session", "string", "Session name filter (quick_cwds) or target session (explorer_focus)"),
                    ("window_id", "integer", "Optional window (pane) ID (defaults to active window; use quick=true for the quick terminal)"),
                    ("from_session", "string", "Optional source session name for move (defaults to active session)"),
                    ("target_session", "string", "Target session for move or bulk move"),
                    ("new_name", "string", "New window or session name"),
                    ("old_name", "string", "Old session name for rename_session"),
                    ("to", "string", "Position for reorder/session_move: up | down | top | bottom | 1..N"),
                    ("how", "string", "Placement for place: swap | left | right | up | down | float (needs target except float)"),
                    ("target", "integer", "Target window id for place (swap/left/right/up/down), or 'quick' for minimize/restore/shade"),
                    ("name", "string", "Session to move for session_move (default: active session)"),
                    ("names", "array", "Session names for session_reorder, in desired order"),
                    ("switch", "boolean", "Switch active session after window move"),
                    ("select_action", "string", "Selection action for select: toggle | range | all | none | invert | explicit"),
                    ("bulk_action", "string", "Bulk action: move | close | rename_prefix | tile | pin"),
                    ("prefix", "string", "Prefix string for bulk rename_prefix"),
                    ("force", "boolean", "Force bulk close bypassing exit guard"),
                    ("item", "integer", "1-based tray position for restore, tray_close and tray_move"),
                    ("others", "boolean", "For minimize: minimize every visible window except the focused one"),
                    ("all", "boolean", "For restore: restore every minimized window from the tray"),
                ],
            ),
            Self::mcp_tool_schema(
                "bilterm_session_map",
                "Inspect or manage the session packing viewer, pick up windows, and drag-and-drop between sessions.",
                &[
                    ("op", "string", "Optional operation: open, close, toggle, pin, dock, pickup, target, drop, cancel, scale"),
                    ("pane_id", "integer", "Pane ID for pickup or drop"),
                    ("session", "string", "Target session name"),
                ],
            ),
            Self::mcp_tool_schema(
                "bilterm_daemon",
                "Supervise and inspect Bilterm background daemons (list, status, start, new, stop, switch, host_state, attach_clients, attach_kick, session_transfer, restart, migrate). list/status report rss_bytes, restart_count, last_exit and limits.",
                &[
                    ("action", "string", "Operation: list | status | start | new | stop | switch | host_state | attach_clients | attach_kick | session_transfer | restart | migrate"),
                    ("to", "string", "With action='session_transfer': target daemon name (a session host)"),
                    ("source", "string", "With action='migrate': source shared daemon name (default: current host or 'main')"),
                    ("keep_source", "boolean", "With action='migrate': keep source host running even after every session migrates"),
                    ("sessions", "array", "With action='session_transfer' or 'migrate': session names to move"),
                    ("all", "boolean", "With action='session_transfer': move every session"),
                    ("takeover", "boolean", "With action='session_transfer': target is a --takeover host (live restart)"),
                    ("retire", "boolean", "With action='session_transfer': this host exits after a successful transfer"),
                    ("live", "boolean", "With action='restart': must be true (restart keeping every session and shell)"),
                    ("client_id", "integer", "With action='attach_kick': attach client id to close with Bye{kicked}"),
                    ("ro", "boolean", "With action='attach_kick': kick every read-only attach client instead of one id"),
                    ("name", "string", "Optional daemon name (defaults to 'default'; with action='new' omitted = first free 'daemon-N', returned as 'name'; an existing name is refused)"),
                    ("force", "boolean", "Optional flag to force stop without graceful shutdown"),
                    ("host_ptys", "boolean", "With action='start'|'new': the host owns real PTYs (--headless --host-ptys); applies to a new spawn only"),
                    ("restart", "string", "With action='start'|'new': restart policy never (default) | on-crash"),
                    ("memory_max", "string", "With action='start'|'new': hard memory limit for the host, e.g. 2G (systemd scope cgroup on Linux, else a userspace RSS watchdog)"),
                    ("memory_high", "string", "With action='start'|'new': soft limit below memory_max (throttle/warn only; requires memory_max)"),
                ],
            ),
            Self::mcp_tool_schema(
                "bilterm_dos",
                "DOS mode (feature `dos`): run a FreeDOS pane or manage its host setup. Same verbs as `:dos ...` and `bilterm dos ...`. setup/remove/reset/restore need yes=true and [api] allow_config_write; setup/reset/restore/remove/snapshot run in the background (returns status 'started'; poll action='status', field job).",
                &[
                    ("action", "string", "Operation: run | setup | doctor | remove | status | reset | snapshot | restore"),
                    ("yes", "boolean", "Consent for setup (downloads ~290 MB), remove, reset, restore"),
                    ("full", "boolean", "With setup|reset: the larger full image"),
                    ("entries", "array", "With setup: extra manifest entry IDs (strings)"),
                    ("all", "boolean", "With remove: also delete downloads and images"),
                    ("name", "string", "Image/session name (default 'default')"),
                    ("tag", "string", "Snapshot tag (snapshot create/rm, restore)"),
                    ("op", "string", "With action='snapshot': create (default) | list | rm"),
                    ("image", "string", "With run: throwaway image path (refused over the API)"),
                    ("drive_c", "string", "With run: host dir exposed read-only (refused over the API)"),
                    ("backend", "string", "With run: backend id (qemu-curses)"),
                ],
            ),
            Self::mcp_tool_schema(
                "bilterm_editor",
                "Built-in text/markdown editor window, scratchpad, and live ContextBus-backed shared artifact editor. Same verbs as `:edit`, `:scratch`, `:artifact`, `:board`, and `:editor ...`. open (with path), save, save_as and revert touch host files, need [api] allow_config_write and must stay under the editor working directory; artifact, board and broadcast need [api] allow_artifact_write (or allow_config_write); overwriting needs force=true. Plain UTF-8 text only, regular files only, 4 MiB max.",
                &[
                    ("action", "string", "Operation: open | scratch | artifact | board | save | save_as | wrap | render | check | broadcast | preview | find | undo | redo | goto | revert | insert | text | status | close | menu"),
                    ("path", "string", "With open (optional; omitted = new unnamed buffer) or save_as"),
                    ("name", "string", "With scratch, artifact, or board: buffer name (default 'scratch' / 'shared')"),
                    ("note", "string", "With broadcast: optional summary note sent to agents"),
                    ("force", "boolean", "With save|save_as|close: overwrite an existing/changed file, or discard unsaved changes"),
                    ("enabled", "boolean", "With wrap or render: on/off (omitted = toggle)"),
                    ("query", "string", "With find"),
                    ("backward", "boolean", "With find: search backward"),
                    ("line", "integer", "With goto: 1-based line"),
                    ("text", "string", "With insert: text inserted at the cursor"),
                    ("op", "string", "With menu: open (default) | close | do"),
                    ("menu", "string", "With menu open: file | edit | search | view | help"),
                    ("item", "string", "With menu do: item name (new save save-as revert broadcast close undo redo cut copy paste select-all toggle-check find find-next find-prev goto wrap render preview keys)"),
                ],
            ),
            Self::mcp_tool_schema(
                "bilterm_web_surface",
                "Inspect or control the Web UI surface server (status, open browser, open_external URL in the system browser [needs [api] allow_config_write], set port, stop). Returns enabled, port, url, active_clients, web_dir.",
                &[
                    ("action", "string", "Operation: status | open | port | stop (default 'status')"),
                    ("port", "integer", "TCP port when action='port'"),
                ],
            ),
            Self::mcp_tool_schema(
                "bilterm_drawer_preview",
                "Open, close, toggle, commit, or inspect the floating Drawer Window Peek & Live Preview Pane for active, occluded, minimized, background-session, or saved-session windows.",
                &[
                    ("op", "string", "Operation: status | on | off | toggle | commit | auto | row | pane | session (default 'status')"),
                    ("row", "integer", "0-based drawer row index when op='row'"),
                    ("pane_id", "integer", "Target window/pane ID when op='pane'"),
                    ("session", "string", "Target session name when op='session'"),
                ],
            ),
            Self::mcp_tool_schema(
                "bilterm_clipboard",
                "Inspect, filter, copy, paste, pin, delete, clear, or manage the Bilterm CLIPBOARD viewer and registry.",
                &[
                    ("action", "string", "Operation: list | get | copy | paste | pin | delete | clear | window (default 'list')"),
                    ("scope", "string", "Optional filter scope for list: all | session | window | pinned | media"),
                    ("session", "string", "Optional session name filter for list"),
                    ("window", "integer", "Optional pane/window ID filter for list"),
                    ("query", "string", "Optional substring filter for list or window search"),
                    ("id", "integer", "Optional entry ID for get, paste, pin, or delete"),
                    ("image", "boolean", "For action='paste': paste the host clipboard image as a stored file path (needs [api] allow_clipboard_image)"),
                    ("index", "integer", "Optional 1-based entry index for paste"),
                    ("text", "string", "Text to copy into the clipboard registry (for copy)"),
                    ("pinned", "boolean", "Pin state for pin"),
                    ("op", "string", "Window operation for action='window': open | close | toggle | pin | dock | float | all | session | window | pinned | media"),
                ],
            ),
            Self::mcp_tool_schema(
                "bilterm_traffic",
                "Read terminal traffic (bytes per connection, session, window, pane, origin, locality, direction) or drive the TRAFFIC MONITOR window and counters.",
                &[
                    ("action", "string", "Operation: snapshot | history | window | reset | config (default 'snapshot')"),
                    ("group_by", "string", "connection | session | window | pane | origin | locality | direction"),
                    ("sort", "string", "rate | rate10 | rate1m | total | peak | name"),
                    ("descending", "boolean", "Sort direction"),
                    ("locality", "string", "all | local | loopback | network"),
                    ("filter", "string", "Text filter (max 64 chars)"),
                    ("limit", "integer", "Row limit 1..500"),
                    ("key", "string", "Row key for history"),
                    ("n", "integer", "Seconds of history (max 60)"),
                    ("op", "string", "Window operation for action='window': open | close | toggle | pin | dock | float | group | sort | filter | pause | resume | drill | up"),
                    ("set", "object", "For action='config': {enabled|classify|oia_indicator: boolean} (write-gated)"),
                ],
            ),
            Self::mcp_tool_schema(
                "bilterm_wall",
                "One message to every AI agent and terminal. Agents get it typed into their prompt once they are idle with an empty prompt; other terminals only get a notice. send and cancel need [api] allow_config_write.",
                &[
                    ("action", "string", "Operation: send | history | cancel (default 'history')"),
                    ("text", "string", "Message for send (max 4096 bytes)"),
                    ("scope", "string", "everyone | agents | terminals | session (default 'everyone')"),
                    ("from", "string", "Name shown as the sender (after 'api:')"),
                    ("resend", "integer", "For send: repeat the message with this number"),
                    ("query", "string", "For history: text to search for"),
                    ("limit", "integer", "For history: at most this many (default 50, max 500)"),
                    ("id", "integer", "For cancel: message number"),
                ],
            ),
            Self::mcp_tool_schema(
                "bilterm_voice",
                "Control the Speech-to-Text (STT) voice dictation subsystem: toggle, start recording, stop and transcribe, cancel, check status, switch provider, or inject audio.",
                &[
                    ("action", "string", "Operation: toggle | start | stop | cancel | status | provider | inject_wav (default 'status')"),
                    ("pane_id", "integer", "Optional target pane ID"),
                    ("provider", "string", "Optional provider name for action='provider': openai | ollama | cli | mock"),
                    ("wav_base64", "string", "Base64-encoded WAV audio data for action='inject_wav'"),
                    ("wav_hex", "string", "Hex-encoded WAV audio data for action='inject_wav'"),
                ],
            ),
            Self::mcp_tool_schema(
                "bilterm_speech",
                "Speak text aloud with the offline retro text-to-speech synthesizer (1980s SAM/Votrax/DECtalk/Tron style formant speech: rule-based, no models or network). Non-blocking: audio is rendered and played on a background worker. Use action=stop to cancel.",
                &[
                    ("action", "string", "Operation: say | stop | status | voices (default 'say')"),
                    ("text", "string", "Text to speak (action=say; max 2000 characters, 30 seconds of audio)"),
                    ("voice", "string", "Voice preset: robot | tron | votrax | sam | dectalk (default robot)"),
                    ("speed", "number", "Speaking rate multiplier 0.5..3.0 (default 1.0)"),
                    ("pitch", "number", "Base pitch in Hz 50..300 (default per voice)"),
                    ("wav", "string", "Write <runtime>/speech/<name>.wav (letters, digits, - _) instead of playing"),
                ],
            ),
            Self::mcp_tool_schema(
                "bilterm_browser",
                "Open, navigate, or control the Chrome Engine Web Browser Canvas in the active or target pane, or open a browser as its own window (action='window').",
                &[
                    ("action", "string", "Operation: open | window | back | forward | reload | stop | focus | zoom | close | state | toggle (default 'state'); window opens a new browser window (no shell)"),
                    ("url", "string", "URL to navigate to for action='open' or 'window'"),
                    ("pane_id", "integer", "Optional target pane ID (defaults to active pane)"),
                    ("delta_pct", "integer", "Zoom delta percentage for action='zoom' (default 10)"),
                    ("focused", "boolean", "Focus state for action='focus'"),
                ],
            ),
            Self::mcp_tool_schema(
                "bilterm_video",
                "Open, play, pause, seek, adjust volume, or inspect the Video Player Canvas in the active or target pane.",
                &[
                    ("action", "string", "Operation: open | play | pause | toggle | seek | seek_pct | volume | mute | loop | speed | close | state (default 'state')"),
                    ("source", "string", "Video file path, URL, or demo URI (e.g. 'demo://smpte', 'demo://plasma') for action='open'"),
                    ("pane_id", "integer", "Optional target pane ID (defaults to active pane)"),
                    ("delta_secs", "number", "Seek relative delta in seconds for action='seek' (default 5.0)"),
                    ("pct", "integer", "Seek absolute percentage (0..=100) for action='seek_pct'"),
                    ("volume_delta", "integer", "Volume delta percent (+/-5) for action='volume'"),
                    ("speed", "integer", "Speed percentage (100 = 1.0x, 150 = 1.5x) for action='speed'"),
                ],
            ),
            Self::mcp_tool_schema(
                "bilterm_keys",
                "Inspect and drive the keyboard model: list the active key profile, check key conflicts (OS, desktop, shell, editor and multiplexer chords), explain a chord, switch profile, enter Window mode, or open the menu bar. Mutating actions need [api] allow_config_write.",
                &[
                    ("action", "string", "Operation: list | check | explain | profile | window_mode | menu_open (default 'list')"),
                    ("chord", "string", "Chord to explain for action='explain' (e.g. 'Primary+L', 'Alt+F4')"),
                    ("name", "string", "Profile name for action='profile' (auto|mac|windows|linux|portable|legacy); omit to query"),
                    ("op", "string", "Window mode operation for action='window_mode': on | off | toggle | focus | resize | move"),
                    ("category", "integer", "Optional 0-based menu category for action='menu_open'"),
                ],
            ),
            Self::mcp_tool_schema(
                "bilterm_agent_control",
                "Live agent control: the Mission Control HUD snapshot (hud), per-turn replay (replay), the stall/loop watchdog (watchdog), answer, prompt or interrupt an agent pane (approve, prompt, interrupt), read its last turn (redact=true masks secret-looking lines), follow state transitions (events), and pane/workspace control. Each action is the RPC method of the same name (agent.hud, agent.replay, agent.approve, pane.split, ...).",
                &[
                    ("action", "string", "Operation: hud | replay | watchdog | approve | prompt | last_turn | interrupt | events | wait | guide | pane_list | window_list | pane_split | pane_focus | pane_zoom | pane_send | pane_mail_state | pane_mail_ack | remote_status | workspace_list | workspace_select | workspace_new | workspace_rename | session_report (required)"),
                    ("selector", "string", "Pane selector (p3, @blocked, @focused, ...)"),
                    ("pane_id", "integer", "Pane id (alternative to selector)"),
                    ("agent", "string", "session_report: claude | agy | cursor-agent | grok | codex"),
                    ("id", "string", "session_report: the agent's conversation id (8-64 of A-Z a-z 0-9 - _)"),
                    ("op", "string", "Sub-operation for hud (open|close|toggle|next|prev|select|approve|prompt|diff|zoom) and replay (open|close|prev|next|first|last|turn|scroll); guide: get (default, returns the agent guide text) | inject (hand it to the selected pane, or target=all) | print"),
                    ("target", "string", "guide inject: 'all' = every detected agent pane"),
                    ("turn_id", "integer", "Replay: return this turn with its output"),
                    ("text", "string", "Text for prompt / pane_send"),
                    ("answer", "string", "approve answer: yes | y | n | no | esc"),
                    ("force", "boolean", "approve even if the pane is not blocked"),
                    ("name", "string", "Workspace name for workspace_select/new/rename"),
                    ("direction", "string", "pane_split direction: h | v"),
                    ("all", "boolean", "pane_mail_ack: mark every pane's mail read"),
                    ("pane_key", "string", "Stable pane key from pane_list/events (refused if that pane closed or its id was reused)"),
                    ("source", "string", "interrupt: audit label (1-64 chars, e.g. 'discord')"),
                    ("redact", "boolean", "last_turn: replace secret-looking lines with [redacted]"),
                    ("since", "integer", "events: last seen event seq (omit = only new events)"),
                    ("timeout_ms", "integer", "events: wait up to this long on the socket (max 30000; MCP answers at once)"),
                    ("states", "string", "events: comma-separated target states to keep (working,blocked,idle,done,errored)"),
                ],
            ),
            Self::mcp_tool_schema(
                "bilterm_tool_registry",
                "Manage the central ToolRegistry: register/unregister runtime tools, list descriptors, bind/unbind a pane, or query status.",
                &[
                    ("action", "string", "Operation: register | unregister | list | bind | unbind | status (default 'list')"),
                    ("tool", "object", "ToolDescriptor JSON object (for action='register')"),
                    ("id", "string", "Tool id (for action='unregister')"),
                    ("tool_id", "string", "Tool id to pin (for action='bind')"),
                    ("pane_id", "integer", "Optional pane ID (for bind/unbind; defaults to active pane)"),
                    ("registered_by", "string", "Optional caller label (for bind)"),
                ],
            ),
            Self::mcp_tool_schema(
                "bilterm_director",
                "Cross-session blocker queue and remediation console: queue, inspect, unblock, batch_unblock, snooze, or attach advice proposals.",
                &[
                    ("action", "string", "Operation: queue | inspect | unblock | batch_unblock | snooze | advice | advice_set | advice_clear | advice_request | policy | policy_pause | policy_resume | auto_eval | history | rules | rules_approve | rules_reject (default 'queue')"),
                    ("target", "string", "Target key origin:session:pane_id (alias for key)"),
                    ("key", "string", "Target key origin:session:pane (daemon origins may contain colons)"),
                    ("keys", "array", "List of target keys (for batch_unblock)"),
                    ("filter", "string", "Optional queue filter string"),
                    ("include_snoozed", "boolean", "Include snoozed blockers in queue"),
                    ("choice", "string", "Approval choice key (for unblock/batch_unblock)"),
                    ("text", "string", "Free-text reply (for unblock)"),
                    ("force_echo_lock", "boolean", "Opt-in !ECHO LOCK override (unblock only; refused on batch_unblock)"),
                    ("secs", "integer", "Snooze duration in seconds"),
                    ("prompt_hash", "string", "Snapshot prompt_hash (integer or decimal u64 string, for advice/advice_set)"),
                    ("proposals", "array", "AdviceProposal list (for advice/advice_set; singular 'proposal' object also accepted)"),
                    ("auto_only", "boolean", "Only auto-unblock decisions (for history)"),
                    ("limit", "integer", "Max history entries (for history)"),
                    ("candidates_only", "boolean", "Only unreviewed candidates (for rules)"),
                    ("rule_id", "string", "Learned rule id (for rules_approve/rules_reject; refused over MCP)"),
                    ("decision", "string", "allow | deny | ask (for rules_approve)"),
                ],
            ),
            Self::mcp_tool_schema(
                "bilterm_repaint",
                "Force a full repaint of the Bilterm screen on the next frame (clears stale or garbled cells, e.g. after wide-character width disagreement; same effect as a window resize).",
                &[],
            ),
            Self::mcp_tool_schema(
                "bilterm_coords_resolve",
                "Resolve a hierarchical coordinate (e.g. d0:w1:main:y2, wildcards allowed) to the pane ids and canonical coordinate paths it addresses.",
                &[("coord", "string", "Target coordinate: dD:wW:session:yY / pane path, `*` wildcards")],
            ),
            Self::mcp_tool_schema(
                "bilterm_coords_format",
                "Format a pane's hierarchical coordinate as badge text in a display style, plus its canonical path.",
                &[
                    ("pane_id", "integer", "Optional pane ID (defaults to the active pane)"),
                    ("style", "string", "verbose | compact | daemon | off (default 'compact')"),
                ],
            ),
            Self::mcp_tool_schema(
                "bilterm_tmux",
                "Manage tmux sessions on several ssh-tmux remotes at once: list remotes -> sessions -> windows, create windows / panes / sessions on a remote, attach, detach, kill and rename (same as :tmux in the prompt; windows appear as bilterm panes).",
                &[
                    ("action", "string", "list (default) | refresh | new_window | split | new_session | attach | detach | kill_session | kill_window | rename_session | rename_window | select_window | manager"),
                    ("remote", "string", "Remote destination, profile name or dest/session (default: the focused pane's remote)"),
                    ("session", "string", "tmux session name (A-Z a-z 0-9 - _)"),
                    ("window", "string", "tmux window id such as @3 (or 3)"),
                    ("name", "string", "New session/window name (new_session, new_window, rename_*)"),
                    ("detach", "boolean", "new_session: create without attaching a link"),
                    ("horizontal", "boolean", "split: side by side (default true) or stacked"),
                ],
            ),
            super::rpc_dispatch_jobs::mcp_dispatch_tool(),
            Self::mcp_tool_schema(
                "bilterm_restore",
                "Paced session restore (same as :restore): status of every pane's restore job (queued, starting, started, parked, failed) and the sessions still waiting to be restored on focus, launch one parked or queued pane now, queue every parked pane, pause or resume the paced launches. now and all run saved commands, so they need [api] allow_config_write.",
                &[
                    ("action", "string", "status (default) | now | all | pause | resume"),
                    ("pane", "integer", "now: the pane to launch (default the focused pane)"),
                ],
            ),
            Self::mcp_tool_schema(
                "bilterm_session_find",
                "Locate panes by OS identifying attributes (shell/foreground PID, process group, session id, pty path, cwd, process name/command, user, env marker, title, screen/scrollback text; all given filters must match) and optionally act on the matches. send skips read-only and password panes and is capped at 16 panes.",
                &[
                    ("action", "string", "locate (default) | focus | send | beep | flash | select"),
                    ("pid", "integer", "Shell or foreground process id"),
                    ("pgid", "integer", "Process group id"),
                    ("sid", "integer", "Session id"),
                    ("pane", "integer", "Pane id"),
                    ("pty", "string", "PTY path (/dev/pts/3, pts/3 or 3)"),
                    ("cwd", "string", "Substring of the working directory"),
                    ("cmd", "string", "Substring of a process name or command line"),
                    ("name", "string", "Substring of a process name"),
                    ("user", "string", "Owner user name or uid"),
                    ("env", "string", "Environment marker KEY or KEY=VALUE"),
                    ("title", "string", "Substring of the pane title"),
                    ("text", "string", "Text in the screen or scrollback (case-insensitive)"),
                    ("session", "string", "Session name"),
                    ("tool", "string", "Substring of bound/detected tool id"),
                    ("state", "string", "Agent/blocker state (exact, case-insensitive)"),
                    ("hist", "string", "Substring in session history.log"),
                    ("daemon", "string", "Substring of remote daemon name"),
                    ("include_parked", "boolean", "Include live parked background sessions (default true)"),
                    ("include_daemons", "boolean", "Include remote daemon snapshots (default true)"),
                    ("include_all_history", "boolean", "Search all sessions' history.log when filtering by hist (default true)"),
                    ("limit", "integer", "Maximum rows (default 50, max 500)"),
                    ("send", "string", "Text to type (action=send)"),
                    ("enter", "boolean", "Append Enter (action=send)"),
                    ("clear", "boolean", "action=select: drop the selection"),
                ],
            ),
        ];
        let mut tools = tools;
        // semantic addressing tools sit just before `bilterm_session_find` (see `rpc_semantic`)
        let at = tools.iter().position(|t| t.get("name").and_then(JsonValue::as_str) == Some("bilterm_session_find")).unwrap_or(tools.len());
        tools.splice(at..at, Self::sem_mcp_tools());
        tools.extend(Self::session_end_mcp_tools());
        JsonValue::obj([("tools", JsonValue::Array(tools))])
    }

    /// `bilterm_voice` `action` argument -> the `voice.*` RPC method; `None` when unknown.
    fn voice_method(args: &JsonValue) -> Option<&'static str> {
        let action = args.get("action").and_then(JsonValue::as_str).unwrap_or("status");
        match action {
            "toggle" => Some("voice.toggle"),
            "start" => Some("voice.start"),
            "stop" => Some("voice.stop"),
            "cancel" => Some("voice.cancel"),
            "status" => Some("voice.status"),
            "provider" => Some("voice.provider"),
            "inject_wav" => Some("voice.inject_wav"),
            _ => None,
        }
    }

    /// `bilterm_speech` `action` argument -> the `speech.*` RPC method; `None` when unknown.
    fn speech_method(args: &JsonValue) -> Option<&'static str> {
        match args.get("action").and_then(JsonValue::as_str).unwrap_or("say") {
            "say" | "speak" => Some("speech.say"),
            "stop" | "cancel" => Some("speech.stop"),
            "status" => Some("speech.status"),
            "voices" => Some("speech.voices"),
            _ => None,
        }
    }

    /// `bilterm_browser` `action` argument -> the `browser.*` RPC method.
    fn browser_method(args: &JsonValue) -> Option<&'static str> {
        let action = args.get("action").and_then(JsonValue::as_str).unwrap_or("state");
        match action {
            "open" => Some("browser.open"),
            "window" => Some("browser.window"),
            "state" => Some("browser.state"),
            _ => Some("browser.control"),
        }
    }

    /// `bilterm_agent_control` `action` argument -> the `agent.*` / `pane.*` / `workspace.*` RPC method.
    pub fn agent_control_method(args: &JsonValue) -> Option<&'static str> {
        Some(match args.get("action").and_then(JsonValue::as_str)? {
            "hud" => "agent.hud",
            "replay" => "agent.replay",
            "watchdog" => "agent.watchdog",
            "approve" => "agent.approve",
            "prompt" => "agent.prompt",
            "last_turn" => "agent.last_turn",
            "interrupt" => "agent.interrupt",
            "events" => "agent.events",
            "wait" => "agent.wait",
            "guide" => "agent.guide",
            "session_report" => "agent.session.report",
            "pane_list" => "pane.list",
            "window_list" => "window.list",
            "pane_split" => "pane.split",
            "pane_focus" => "pane.focus",
            "pane_zoom" => "pane.zoom",
            "pane_send" => "pane.send",
            "pane_mail_state" => "pane.mail_state",
            "pane_mail_ack" => "pane.mail_ack",
            "remote_status" => "remote.status",
            "workspace_list" => "workspace.list",
            "workspace_select" => "workspace.select",
            "workspace_new" => "workspace.new",
            "workspace_rename" => "workspace.rename",
            _ => return None,
        })
    }

    fn tool_registry_method(args: &JsonValue) -> Option<&'static str> {
        match args.get("action").and_then(JsonValue::as_str).unwrap_or("list") {
            "register" => Some("tool.register"),
            "unregister" => Some("tool.unregister"),
            "list" => Some("tool.list"),
            "bind" => Some("tool.bind"),
            "unbind" => Some("tool.unbind"),
            "status" => Some("tool.status"),
            _ => None,
        }
    }

    fn director_method(args: &JsonValue) -> Option<&'static str> {
        match args.get("action").and_then(JsonValue::as_str).unwrap_or("queue") {
            "queue" => Some("director.queue"),
            "inspect" => Some("director.inspect"),
            "unblock" => Some("director.unblock"),
            "batch_unblock" => Some("director.batch_unblock"),
            "snooze" => Some("director.snooze"),
            "advice" => Some("director.advice.set"),
            "policy" => Some("director.policy"),
            "policy_pause" => Some("director.auto.pause"),
            "policy_resume" => Some("director.auto.resume"),
            "auto_eval" => Some("director.auto.eval"),
            "history" => Some("director.history"),
            "rules" => Some("director.rules"),
            "rules_approve" => Some("director.rules.approve"),
            "rules_reject" => Some("director.rules.reject"),
            _ => super::mcp_director::director_advice_method(args),
        }
    }

    /// `bilterm_keys` `action` argument -> the `keys.*` / `menu.open` RPC method; `None` when unknown.
    fn keys_method(args: &JsonValue) -> Option<&'static str> {
        match args.get("action").and_then(JsonValue::as_str).unwrap_or("list") {
            "list" => Some("keys.list"),
            "check" => Some("keys.check"),
            "explain" => Some("keys.explain"),
            "profile" => Some("keys.profile"),
            "window_mode" => Some("keys.window_mode"),
            "menu_open" => Some("menu.open"),
            _ => None,
        }
    }

    /// `bilterm_video` `action` argument -> the `video.*` RPC method.
    fn video_method(args: &JsonValue) -> Option<&'static str> {
        let action = args.get("action").and_then(JsonValue::as_str).unwrap_or("state");
        match action {
            "open" => Some("video.open"),
            "state" => Some("video.state"),
            _ => Some("video.control"),
        }
    }

    /// `bilterm_clipboard` `action` argument -> the `clipboard.*` RPC method; `None` when unknown.
    fn clipboard_method(args: &JsonValue) -> Option<&'static str> {
        let action = args.get("action").and_then(JsonValue::as_str).unwrap_or("list");
        match action {
            "list" => Some("clipboard.list"),
            "get" => Some("clipboard.get"),
            "copy" => Some("clipboard.copy"),
            "paste" => Some("clipboard.paste"),
            "pin" => Some("clipboard.pin"),
            "delete" => Some("clipboard.delete"),
            "clear" => Some("clipboard.clear"),
            "window" => Some("clipboard.window"),
            _ => None,
        }
    }

    /// `bilterm_session_find` `action` argument -> the `find.*` RPC method; `None` when unknown.
    fn session_find_method(args: &JsonValue) -> Option<&'static str> {
        match args.get("action").and_then(JsonValue::as_str).unwrap_or("locate") {
            "locate" => Some("find.locate"),
            "focus" => Some("find.focus"),
            "send" => Some("find.send"),
            "beep" => Some("find.beep"),
            "flash" => Some("find.flash"),
            "select" => Some("find.select"),
            _ => None,
        }
    }

    /// `bilterm_tmux` `action` argument -> `tmux.list` / `tmux.op`; `None` when unknown.
    fn tmux_method(args: &JsonValue) -> Option<&'static str> {
        match args.get("action").and_then(JsonValue::as_str).unwrap_or("list") {
            "list" => Some("tmux.list"),
            "refresh" | "new_window" | "split" | "new_session" | "attach" | "detach" | "kill_session"
            | "kill_window" | "rename_session" | "rename_window" | "select_window" | "manager" => Some("tmux.op"),
            _ => None,
        }
    }

    /// `bilterm_agents_list` `view` argument -> RPC method: absent reads `agents.list`, `tree` reads
    /// `groupview.tree`; `None` for an unknown view.
    fn agents_list_method(args: &JsonValue) -> Option<&'static str> {
        match args.get("view") {
            None | Some(JsonValue::Null) => Some("agents.list"),
            Some(JsonValue::String(v)) if v.is_empty() => Some("agents.list"),
            Some(JsonValue::String(v)) if v == "tree" => Some("groupview.tree"),
            Some(_) => None,
        }
    }

    /// `bilterm_restore` `action` argument -> the `session.restore.*` RPC method; `None` when unknown.
    fn restore_method(args: &JsonValue) -> Option<&'static str> {
        match args.get("action").and_then(JsonValue::as_str).unwrap_or("status") {
            "status" => Some("session.restore.status"),
            "now" | "all" => Some("session.restore.now"),
            "pause" => Some("session.restore.pause"),
            "resume" => Some("session.restore.resume"),
            _ => None,
        }
    }

    /// `bilterm_traffic` `action` argument -> the `traffic.*` RPC method; `None` when unknown.
    fn traffic_method(args: &JsonValue) -> Option<&'static str> {
        match args.get("action").and_then(JsonValue::as_str).unwrap_or("snapshot") {
            "snapshot" => Some("traffic.snapshot"),
            "history" => Some("traffic.history"),
            "window" => Some("traffic.window"),
            "reset" => Some("traffic.reset"),
            "config" => Some("traffic.config"),
            _ => None,
        }
    }

    /// `bilterm_wall` `action` argument -> the `wall.*` RPC method; `None` when unknown.
    fn wall_method(args: &JsonValue) -> Option<&'static str> {
        match args.get("action").and_then(JsonValue::as_str).unwrap_or("history") {
            "send" => Some("wall.send"),
            "history" => Some("wall.history"),
            "cancel" => Some("wall.cancel"),
            _ => None,
        }
    }

    /// `bilterm_web_surface` `action` argument -> the `web.*` RPC method; `None` when unknown.
    fn web_surface_method(args: &JsonValue) -> Option<&'static str> {
        match args.get("action").and_then(JsonValue::as_str).unwrap_or("status") {
            "status" => Some("web.status"),
            "open" => Some("web.open"),
            "external" | "open_external" => Some("web.open_external"),
            "port" => Some("web.port"),
            "stop" => Some("web.stop"),
            _ => None,
        }
    }

    /// `bilterm_daemon` `action` argument -> the `daemon.*` RPC method; `None` when missing or unknown.
    fn daemon_method(args: &JsonValue) -> Option<&'static str> {
        let action = args.get("action").and_then(JsonValue::as_str)?;
        match action {
            "list" => Some("daemon.list"),
            "status" => Some("daemon.status"),
            "start" => Some("daemon.start"),
            "new" => Some("daemon.new"),
            "stop" => Some("daemon.stop"),
            "switch" => Some("daemon.switch"),
            "host_state" => Some("daemon.host_state"),
            "attach_clients" => Some("attach.clients"),
            "attach_kick" => Some("attach.kick"),
            "session_transfer" => Some("session.transfer"),
            "restart" => Some("daemon.restart"),
            "migrate" => Some("daemon.migrate"),
            _ => None,
        }
    }

    /// `bilterm_dos` `action` argument -> the `dos.*` RPC method; `None` when missing or unknown.
    fn dos_method(args: &JsonValue) -> Option<&'static str> {
        match args.get("action").and_then(JsonValue::as_str)? {
            "run" => Some("dos.run"),
            "setup" => Some("dos.setup"),
            "doctor" => Some("dos.doctor"),
            "remove" => Some("dos.remove"),
            "status" => Some("dos.status"),
            "reset" => Some("dos.reset"),
            "snapshot" => Some("dos.snapshot"),
            "restore" => Some("dos.restore"),
            _ => None,
        }
    }

    /// `bilterm_editor` `action` argument -> the `editor.*` RPC method; `None` when missing or unknown.
    fn editor_method(args: &JsonValue) -> Option<&'static str> {
        let action = args.get("action").and_then(JsonValue::as_str)?;
        super::rpc_editor::EDITOR_METHODS.iter().copied().find(|m| m.strip_prefix("editor.") == Some(action))
    }

    /// `bilterm_agent_mail` `action` argument -> the `agent.*` RPC method; `None` when missing or unknown.
    fn agent_mail_method(args: &JsonValue) -> Option<&'static str> {
        let action = args.get("action").and_then(JsonValue::as_str).unwrap_or("inbox");
        match action {
            "name" => Some("agent.name"),
            "send" => Some("agent.send"),
            "broadcast" => Some("agent.broadcast"),
            "inbox" => Some("agent.inbox"),
            "ack" => Some("agent.ack"),
            "list" => Some("agent.list"),
            "wait" => Some("agent.wait"),
            _ => None,
        }
    }

    /// `bilterm_window_manage` `action` argument -> the `window.*` / `session.rename` RPC method.
    fn window_manage_method(args: &JsonValue) -> Option<&'static str> {
        let action = args.get("action").and_then(JsonValue::as_str)?;
        match action {
            "list" => Some("window.list"),
            "move" => Some("window.move"),
            "rename" => Some("window.rename"),
            "reorder" => Some("window.reorder"),
            "place" => Some("window.place"),
            "float" => Some("window.float"),
            "session_move" => Some("session.move"),
            "session_reorder" => Some("session.reorder"),
            "rename_session" => Some("session.rename"),
            "select" | "toggle" | "range" | "all" | "none" | "invert" | "explicit" => {
                Some("window.select")
            }
            "bulk" | "close" | "tile" | "pin" | "rename_prefix" => Some("window.bulk"),
            "undo" => Some("window.undo"),
            "quick_toggle" => Some("quick.toggle"),
            "quick_size" => Some("quick.size"),
            "quick_state" => Some("quick.state"),
            "quick_cwds" => Some("quick.cwds"),
            "quick_cd" => Some("quick.cd"),
            "minimize" => Some("tray.minimize"),
            "restore" => Some("tray.restore"),
            "tray_close" => Some("tray.close"),
            "tray_move" => Some("tray.move"),
            "tray_list" => Some("tray.list"),
            "shade" => Some("window.shade"),
            "explorer" => Some("explorer.graph"),
            "explorer_focus" => Some("explorer.focus"),
            "explorer_open" => Some("explorer.open"),
            _ => None,
        }
    }

    /// Normalizes arguments from `bilterm_window_manage` to match the target RPC method schema.
    fn normalize_window_manage_args(method: &str, mut args: JsonValue) -> JsonValue {
        if let JsonValue::Object(ref mut map) = args {
            if method == "session.restore.now" {
                if map.get("action").and_then(JsonValue::as_str) == Some("all") {
                    map.insert("all".to_string(), JsonValue::Bool(true));
                }
            } else if method == "window.select" {
                if let Some(sub) = map.get("select_action").cloned() {
                    map.insert("action".to_string(), sub);
                } else if map.get("action").and_then(JsonValue::as_str) == Some("select")
                    && let Some(sub) = map.get("subaction").cloned()
                {
                    map.insert("action".to_string(), sub);
                }
            } else if method == "window.bulk" {
                if let Some(sub) = map.get("bulk_action").cloned() {
                    map.insert("action".to_string(), sub);
                } else if map.get("action").and_then(JsonValue::as_str) == Some("bulk")
                    && let Some(sub) = map.get("subaction").cloned()
                {
                    map.insert("action".to_string(), sub);
                }
            }
        }
        args
    }

    /// `bilterm_find` `kind` argument -> the `find.*` RPC method; `None` when missing or unknown.
    fn find_method_for_kind(args: &JsonValue) -> Option<&'static str> {
        match args.get("kind").and_then(JsonValue::as_str)? {
            "agent" | "agents" => Some("find.agents"),
            "session" | "sessions" => Some("find.sessions"),
            "history" => Some("find.history"),
            "dir" | "dirs" => Some("find.dirs"),
            _ => None,
        }
    }

    pub(super) fn mcp_tool_schema(name: &str, description: &str, props: &[(&str, &str, &str)]) -> JsonValue {
        let mut properties = BTreeMap::new();
        for (prop_name, prop_type, prop_desc) in props {
            properties.insert(
                (*prop_name).to_string(),
                JsonValue::obj([
                    ("type", JsonValue::String((*prop_type).to_string())),
                    ("description", JsonValue::String((*prop_desc).to_string())),
                ]),
            );
        }
        // Every tool lowers to an RPC method, so every tool can be sent to another host.
        properties.entry("on".to_string()).or_insert_with(|| {
            JsonValue::obj([
                ("type", JsonValue::String("string".to_string())),
                ("description", JsonValue::String("Host link name or @tag to run this on".to_string())),
            ])
        });
        JsonValue::obj([
            ("name", JsonValue::String(name.to_string())),
            ("description", JsonValue::String(description.to_string())),
            (
                "inputSchema",
                JsonValue::obj([
                    ("type", JsonValue::String("object".to_string())),
                    ("properties", JsonValue::Object(properties)),
                ]),
            ),
        ])
    }
}

/// Runs the Model Context Protocol (`bilterm --mcp`) JSON-RPC 2.0 server over `stdin`/`stdout`
/// with the provided `AutomationControlPlane`.
pub async fn run_mcp_stdio_server_with_plane(mut plane: AutomationControlPlane) -> Result<()> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    let stdin = tokio::io::stdin();
    let mut stdout = tokio::io::stdout();
    let mut lines = BufReader::new(stdin).lines();
    // H26/H27: the stdio loop counts its own bytes on an `Origin::Mcp` wire channel.
    let tap = plane.wm.traffic_meter().open_channel(
        crate::traffic::Origin::Mcp,
        "mcp",
        None,
        crate::traffic::Role::Wire,
    );

    while let Some(line) = lines.next_line().await? {
        tap.rx(line.len() + 1);
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(resp) = plane.handle_mcp_line(trimmed) {
            tap.tx(resp.len() + 1);
            stdout.write_all(format!("{resp}\n").as_bytes()).await?;
            stdout.flush().await?;
        }
    }
    Ok(())
}

/// Runs the Model Context Protocol (`bilterm --mcp`) JSON-RPC 2.0 server over `stdin`/`stdout`.
pub async fn run_mcp_stdio_server(rows: u16, cols: u16) -> Result<()> {
    run_mcp_stdio_server_with_plane(AutomationControlPlane::new_headless(rows, cols)).await
}

/// Parses a human-readable key chord string (e.g. `"Ctrl+C"`, `"Alt+H"`, `"F9"`, `"Enter"`, `"Up"`) into a `KeyEvent`.
pub fn parse_key_chord_str(raw: &str) -> Option<KeyEvent> {
    let mut modifiers = KeyModifiers::empty();
    let parts: Vec<&str> = raw.split('+').collect();
    let key_part = parts.last()?.trim();
    for &mod_part in &parts[..parts.len().saturating_sub(1)] {
        match mod_part.trim().to_ascii_lowercase().as_str() {
            "ctrl" | "control" => modifiers |= KeyModifiers::CONTROL,
            "alt" | "meta" => modifiers |= KeyModifiers::ALT,
            "shift" => modifiers |= KeyModifiers::SHIFT,
            _ => return None,
        }
    }
    let code = match key_part.to_ascii_lowercase().as_str() {
        "enter" | "return" => KeyCode::Enter,
        "esc" | "escape" => KeyCode::Esc,
        "tab" => KeyCode::Tab,
        "backtab" => KeyCode::BackTab,
        "backspace" => KeyCode::Backspace,
        "space" => KeyCode::Char(' '),
        "up" => KeyCode::Up,
        "down" => KeyCode::Down,
        "left" => KeyCode::Left,
        "right" => KeyCode::Right,
        "pageup" => KeyCode::PageUp,
        "pagedown" => KeyCode::PageDown,
        "home" => KeyCode::Home,
        "end" => KeyCode::End,
        "f1" => KeyCode::F(1),
        "f2" => KeyCode::F(2),
        "f3" => KeyCode::F(3),
        "f4" => KeyCode::F(4),
        "f5" => KeyCode::F(5),
        "f6" => KeyCode::F(6),
        "f7" => KeyCode::F(7),
        "f8" => KeyCode::F(8),
        "f9" => KeyCode::F(9),
        "f10" => KeyCode::F(10),
        "f11" => KeyCode::F(11),
        "f12" => KeyCode::F(12),
        s if s.chars().count() == 1 => KeyCode::Char(s.chars().next()?),
        _ => return None,
    };
    Some(KeyEvent::new(code, modifiers))
}

