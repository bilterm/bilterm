# Swarm of Swarms (SOS): one bilterm coordinating terminals and agents on many machines

Status: phases 1-3 are complete; the check between two real machines is deferred. Owner decision: SOS is a core capability, not an add-on.

## Goal

One bilterm can connect to, observe, operate and orchestrate the terminals and agents of **one or
more other bilterms** (each a swarm of its own panes, agents and worktree plans), on this machine
or others, and a bilterm can itself be a member of another one's swarm. Connecting must be
seamless: a name, no per-machine setup beyond ssh keys and an installed `bilterm`.

## What exists (do not rebuild)

| Piece | Where | Role in SOS |
|---|---|---|
| Thin client over ssh | `src/thin/`, `bilterm --remote` | Interactive attach to one remote host (the UI side) |
| `attach-proxy` | `src/attach/proxy.rs` | stdio relay to a host's attach socket |
| Named machines | `[remotes.NAME]`, `bilterm remote add/list/check` | Name, port, identity, remote binary path |
| JSON-RPC / MCP control plane | `src/api/` | The one command surface; every action lowers to `Action` |
| Fleet registry, `@tag` selectors | `src/remote/mod.rs` | Tags and selectors reused for fan-out |
| Worktree swarm DAG | `:swarm`, `src/swarm/` | A swarm is *within* one host; SOS spans hosts |
| Remote tmux manager | `src/tmux/`, `:tmux` | Shows multi-remote link state and backoff UX to mirror |

## Design rules

1. **Transport is ssh, nothing new on the network.** No new listener, no new credential store.
   Links are unattended (`BatchMode=yes`): keys or an agent. `bilterm remote check` says when not.
2. **Same command surface.** Everything user-visible lowers to `Action::Hosts`, runs through
   `WindowManager::apply`, and is reachable as colon command, RPC `hosts.*` and MCP (ARCH-R01/UNI-R01).
3. **Links never own remote state.** Dropping a link kills only our ssh; the remote host and all its
   terminals keep running. `--no-start` on every reconnect, so `:quit --end` over there is respected.
4. **One request in flight per link**, bounded waits, bounded reply size, validated names and methods.
5. **Honest state.** `connecting | up | down(reason)`, attempts, last error (ssh's own stderr), last
   heartbeat status. No silent retries without a visible state.

## Phases

### Phase 1 - Host links
*Status: complete.*

- `bilterm rpc-proxy [--host NAME] [--no-start]`: stdio relay to a host's JSON-RPC socket (like `attach-proxy`).
- `src/hosts/`: `HostLinks` registry; each `HostLink` is a task that runs `ssh -T DEST bilterm rpc-proxy`,
  does a `workspace.status` handshake, heartbeats every 10 s (caching remote status), serves one
  call at a time, reconnects with 1 s -> 30 s exponential backoff, answers calls fast while down.
- `Action::Hosts`: `:hosts list|connect <name|dest> [as <name>]|disconnect|reconnect|call <name> <method> [json]`;
  RPC `hosts.list|connect|disconnect|reconnect|call`. `connect NAME` resolves `[remotes.NAME]`.
- Tests: fake-remote unit tests (up, call, remote RPC error is not a link failure, reconnect after
  remote exit, unreachable -> down with reason, bad inputs refused, backoff curve), op round trip,
  `rpc-proxy` end to end with the real binary.
- Limits (carried to later phases): `hosts.call` blocks the control plane for up to 10 s; links are
  not persisted across restarts; no UI beyond the status line.

### Phase 2 - Persist and show
*Status: complete. Autoconnect, OIA `SOS n/m`, drawer machine/session/pane tree, `host` on `workspace.status` and `agents.list`, `[R:host]` badge on remote pane rows, F9 HOST LINKS section, and `tests/rpc_proxy_e2e.rs` are in.*

- `[hosts] autoconnect = ["monster", ...]` in `config.toml`; links start with the daemon.
- Drawer / Navigator: machines -> sessions -> panes/agents tree, one `host` dimension on
  `workspace.status` and `agents.list` results; `[R:host]` badge generalised to link-backed panes.
- Status-bar OIA segment `SOS 2/3` (links up/total); `F9` inspector page for links.

### Phase 3 - Cross-host control
*Status: complete. `hosts.call` async tickets and `@tag` fan-out, `on` on every RPC method and MCP
tool, `--on` for `ctl`/`agent`/`pane`/`say`, and host-prefixed selectors are in (`src/api/rpc_on.rs`,
`src/cli/on_flag.rs`; reference: `docs/API.md`, "Cross-host control").*

Limits carried forward: a synchronous forwarded call holds the control plane for up to 10 s (so
remote long-polls need a shorter timeout); `on` has no async form (use `hosts.call`); no `on` on
`hosts.*` (nesting is phase 5); a bare `@x` is a tag only if a link carries it; at most 512 pending
host calls; `agent wait --on @tag` is refused; no `--on` for `window`/`workspace`/`find`/`director`
subcommands (use `ctl --on`).

- `--on NAME|@tag` for `bilterm ctl`, `agent`, `pane`, `say`, and the same `on` param for RPC/MCP.
- Async calls: `hosts.call` returns a ticket; `hosts.result` polls; fan-out to a tag collects per-host results
  (partial failure is a first-class result, never an exception).
- Selectors gain a host part: `monster:w1:p2`, `@gpu`.

### Phase 4 - Orchestration
- Playbooks and `:swarm` plans gain `host:` per node (spawn the agent/worktree on that machine).
- Broadcast and gather: send a prompt to a tag, wait for agent states across hosts, aggregate verdicts.
- Remote events: heartbeats upgrade to an event subscription (`events.poll` over the link).

### Phase 5 - Nesting and attach-through
- A bilterm may link to a bilterm that itself has links (depth-limited, loop-detected by host id).
- Open a remote pane inside the local UI by attach-through (thin attach of a remote host as a window).

## Security notes
- Link targets come from config or the operator. API/MCP callers may only `list`; `connect`, `disconnect`,
  `reconnect` and `call` (RPC or `:hosts` forms; `result` is a read) need `[api] allow_config_write = true`.
- Destinations are validated (no leading `-`, no whitespace/control), `bilterm_path` has no shell characters,
  method names are `[A-Za-z0-9_.]`, params are parsed and re-serialised (no raw splicing into the wire line).
- A remote host runs the same-user peer-credential check on its socket; nothing is exposed beyond ssh.

## Acceptance for phase 1
- `bilterm remote check monster` passes, then in a running bilterm `:hosts connect monster` reaches `up`,
  `:hosts call monster workspace.status` returns the remote status, killing the network shows `down` with
  ssh's message and it returns to `up` by itself, and `:hosts disconnect monster` leaves the remote untouched.
- `scripts/verify.sh` passes.
