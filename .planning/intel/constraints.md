# Constraints

Phase status in the source docs is partly stale; see context.md for what is shipped before planning any phase.

## Browser window model and layers
- source: docs/plans/milestone-browser-window.md
- type: schema
- content: `WindowKind` is derived, never stored. A browser window has no PTY and closes through `remove_pane`. Tile/tab/stack as any pane. Per-window float layer (`float_layer`, `[windows] float_mode`; Legacy keeps session-wide Stacked). Region pins: one window per edge, saved per session. Above-session layer: workspace-level, persisted to `pinned.toml` (0600), not carried by session transfer (`kept_above`). Carve order: drawer -> tray -> region pins -> docked panels. Z-order bottom to top: tiled, float, above, tray strip, quick terminal, modals.

## Browser window open phases BW3-BW5
- source: docs/plans/milestone-browser-window.md
- type: api-contract
- content: BW3 region pins (`:window pin|unpin`, `window.pin`, Window mode `P`). BW4 above layer (`:window above`, `window.above`, Window mode `A`, drawer `Pinned` row). BW5 Windows/macOS polish. MCP actions on existing tools only. URL policy `url_policy.rs` applies. Section 10 owner decisions are given as recommendations.

## Minimize tray behaviour
- source: docs/plans/milestone-minimize-tray.md
- type: protocol
- content: `Action::Tray(TrayOp)`; minimized windows stay in `panes` with PTY running, excluded from layout; restore returns the previous position; minimizing the last window is not an empty session; tray off under Legacy/classic looks; old collapse is `:window shade`; state saved per session. Open: TR3 above-session items (needs BW4), TR4 (optional) drag to drawer session row and utility side windows.

## Quick terminal safety and host behaviour
- source: docs/plans/milestone-session-quick-terminal.md
- type: nfr
- content: One per session, lazy spawn. API writes refused unless `[api] allow_quick_terminal_write` (default false); never a target of agent.*, pane.send, fan-out or the chat bridge. `cd` only at an idle prompt, quoted per shell, refused for remote/missing/control-char paths. Scrollback never saved. Open QT4: lazy spawn on hosts, ro clients cannot toggle, quick terminal PTY handed over on restart --live/transfer (unix), respawn elsewhere.

## GROUPS window design
- source: docs/plans/milestone-agent-group-visualizer.md
- type: api-contract
- content: `Action::GroupView(GroupViewOp)` changes view state only; every mutation and action is an OG `GroupOp`/`TeamOp`; fan-out always plan then confirm; no allow_echo_lock/force. AV0 done (session -> window tree, Window mode `G`). Open: AV1 (needs OG1), AV2 (OG3; rollup order errored > blocked > done > working > idle), AV3 (OG2; single drop rule, three drag sources), AV4 (OG5), AV5 (OG4), AV6 (OG0 class view, OG7 instance view; embedded `ontology/index.json`, no Turtle parser). MCP tool count unchanged by AV.

## 3D explorer capability and security
- source: docs/plans/milestone-3d-explorer.md
- type: nfr
- content: Loopback HTTP only; one-time nonce (30 s) exchanged for a scoped token that authorises only `explorer.graph` and `explorer.focus`; exact CSP, no CORS, navigation lock MUST; `--enable-unsafe-swiftshader` for the explorer window only. Titles redacted, never screen text, argv, cwd or env. DOM tree is primary; WCAG 2.2 AA claimed only for the external-browser view. No new Rust crate; committed bundle with `explorer-bundle` drift and size gate.

## 3D explorer owner decisions and open phases
- source: docs/plans/milestone-3d-explorer.md
- type: protocol
- content: All 12 decisions of section 11 are marked DECIDED (owner, 2026-12-18/19): scoped loopback HTTP and token; three.js with own deterministic 2.5D layout and flat toggle; DOM tree first; committed source and dist; sessions and windows only; focus only; start before BW2; `:explorer` plus palette, no chord; Windows = external browser plus text list. Phases 3X3 viewer, 3X4 live WebGL and click-to-focus, 3X5 polish. Bundle budget: at most 450 KB minified / 150 KB brotli (see WARNING).

## MOSW containment, detach and Gather
- source: docs/superpowers/specs/2026-12-20-multi-os-window-detach-gather-design.md
- type: protocol
- content: Contained by default; sessions, single panes and (M3+) panels detach by explicit command into native OS windows. Gather scopes: All, Panels, Session{name}, Window{id}. Detach and Gather never kill, respawn or SIGHUP a PTY. Detach of an already-live target focuses it. Child crash/EOF returns the target to Contained. Pure TUI falls back to FloatLayer/overlay/tab with a status notice.

## MOSW state model and Action vocabulary
- source: docs/superpowers/specs/2026-12-20-multi-os-window-detach-gather-design.md
- type: schema
- content: Private `DetachedWindowRegistry` on WindowManager (ARCH-R02) with DetachTarget Session/Window/Panel, ClosePolicy Gather/Hide, DetachedState, saved LeafSlot, pane_display_owner. One variant `Action::WindowHost(WindowHostOp)`. Full UNI-R01 parity (mouse, keys, colon, palette, RPC/MCP/ctl); exceptions: drag-out and native windows in pure TUI.

## MOSW security and limits
- source: docs/superpowers/specs/2026-12-20-multi-os-window-detach-gather-design.md
- type: nfr
- content: Detached children always use `join_scoped` (never SizeOwner election). argv carries no secret; ticket is single-use 128-bit, ~10 s TTL, 0600, correlation only. Names pass validate_safe_name. Ro clients cannot write or Gather. `--detached-child` never reconnects. `restart --live` gathers all first. Cap: MAX_DETACHED_WINDOWS 16 separate from remote slots, or total attach clients 32 with 16 reserved (see WARNING: M1 plan says 8).

## MOSW milestones M0-M4
- source: docs/superpowers/specs/2026-12-20-multi-os-window-detach-gather-design.md
- type: protocol
- content: M0 contracts/headless state (only the thin-GUI scope flags are done, #351). M1 on-demand listener + session pop-out/gather (Unix). M2 pane tear-off, pane_display_owner, titlebar button. M3 Drawer pop-out. M4 drag-out, saved bounds, scoped pixels, Windows named-pipe parity.

## MOSW M1 wire contracts
- source: docs/superpowers/plans/2026-12-22-multi-os-window-m1.md
- type: api-contract
- content: `ByeReason::Gathered` (before Unknown); `ClientMsg::DetachClaim{ticket}` (32 hex); `HostMsg::DetachSpawn{window_id,session,ticket}`; `CAP_DETACH_SPAWN="detach_spawn"`; DETACH_CLAIM_TIMEOUT 10 s; MAX_DETACHED_WINDOWS 8 inside MAX_ATTACH_CLIENTS. Existing golden vectors stay byte-identical. RPC `window.detach`, `window.gather`, `window.detached.list`; MCP via `bilterm_colon_command`.

## MOSW M1 behaviour (owner-confirmed 2026-12-22)
- source: docs/superpowers/plans/2026-12-22-multi-os-window-m1.md
- type: protocol
- content: Popping the only session is refused. Switching the primary into a detached session is refused. `:gather session X` switches the primary to X; `:gather all` and child close do not. Close button: child exits, host treats EOF as gather; ClosePolicy::Hide deferred. `--remote` thin clients do not advertise detach_spawn. The in-process listener refuses Full-scope attach. Zero PTY loss asserted by shell PID in every e2e. Unix only.

## SOS design rules and security
- source: docs/plans/swarm-of-swarms.md
- type: nfr
- content: Transport is ssh only, no new listener or credential store, BatchMode=yes. Everything lowers to Action::Hosts (colon, RPC hosts.*, MCP). Links never own remote state; --no-start on reconnect. One request in flight per link, bounded waits and sizes. State is visible (connecting|up|down). API/MCP connect/disconnect/reconnect/call need allow_config_write.

## SOS open phases 3-5
- source: docs/plans/swarm-of-swarms.md
- type: protocol
- content: Phase 3: `--on NAME|@tag` for ctl/agent/pane/say and `on` param for RPC/MCP; hosts.call returns a ticket, hosts.result polls, partial fan-out failure is first class; selectors gain host part (`monster:w1:p2`, `@gpu`). Phase 4: `host:` per playbook/:swarm node, broadcast/gather across hosts, event subscription over the link. Phase 5: depth-limited loop-detected nesting, attach-through of a remote pane.

## Agent groups and teams model
- source: docs/plans/agent-groups-and-ontology.md
- type: schema
- content: Containment is a forest under an AgentGroupingSession; terminals may be in many groups; DAG-like reuse only via `group:` selectors. Static members bind by pane_key and never silently move; dynamic selectors (coord, kind, name, state filter, group ref). Teams: exactly one lead; worker, reviewer, observer. Caps: 128 groups, depth 6, 64 members, max_fanout 32 (refuse, not truncate).

## Agent groups fan-out safety, surfaces, persistence
- source: docs/plans/agent-groups-and-ontology.md
- type: api-contract
- content: Plan then confirm (plan_id, 30 s) for any multi-target write; per-target single-pane checks, no allow_echo_lock/force; observers excluded; audit. `Action::Group(GroupOp)`, `Action::Team(TeamOp)` on colon, `group.*`/`team.*` RPC, MCP, CLI, keys, mouse. TOML 0600 under private state dir, 256 KiB. Export json/jsonld/ttl/cypher, no terminal output.

## Agent groups phases
- source: docs/plans/agent-groups-and-ontology.md
- type: protocol
- content: OG0 plan + ontology data (no Rust; ontology/ is in the repo). OG1 model/resolve; OG2 mutations/persist; OG3 rollup/events; OG4 teams; OG5 fan-out; OG6 UI; OG7 export; OG8 chat-bridge group targets (after CB3); OG9 cross-daemon. Section 12 lists 15 owner decisions given as recommendations.

## Chat bridge security model
- source: docs/plans/chat-bridge-discord-slack.md
- type: nfr
- content: Separate `bilterm bridge` process behind default-off `chat-bridge` feature. Fail-closed allowlists, token files only (0600), no allow_echo_lock or force, PROT/!ECHO LOCK refusal, require_host_ptys default true, agent panes only, ambiguity refusal, !send off, rate limit, dedupe, 60 s age, 0600 rotated audit log, no output in alerts by default.

## Chat bridge open phases CB2-CB5
- source: docs/plans/chat-bridge-discord-slack.md
- type: api-contract
- content: CB0 and CB1 implemented. CB2 outbound webhook then bot mode with persisted reply map (message_id -> pane_key, 7-day TTL); CB3 Discord Gateway v10 inbound; CB4 Slack Socket Mode inbound; CB5 hardening, `:bridge status`, docs, service units. Recorded gaps: agent.prompt/approve/pane.send ignore `source`; read_private_secret unsupported on Windows. New deps (tokio-tungstenite, rustls) feature-gated only.

## Drag window to another session: remaining work
- source: docs/plans/research-drag-window-to-session.md
- type: protocol
- content: Same-host drag works; DW1 and DW2 are done (DW2 in commit 5d67287: `Move.from_session`, cross-parked-session moves). DW3 cross-host per-pane move: deferred, unix only, Windows refuses.
