# Chapter 20: Linked Hosts (cross-host control)

One bilterm can run commands on the bilterm of other machines. You name the machines, link them
once, and then add `--on` to a command or a host prefix to a pane selector. The JSON-RPC reference
is in [docs/API.md](../API.md), section "Cross-host control".

## 1. What a host link is

A host link is a long-running `ssh -T DEST bilterm rpc-proxy` to another machine, kept by your
local bilterm. It reads the remote status every 10 seconds, and reconnects by itself with a growing
delay (1 s up to 30 s) when it drops. A link never owns anything on the remote: closing or losing it
stops only your ssh, and the remote terminals keep running. The first connect may start the remote
host; reconnects never do.

A link is `connecting`, `up` or `down`. A `down` link shows ssh's own error message.

## 2. Setup

Give each machine a name, then check it:

```sh
bilterm remote add monster me@monster.lan
bilterm remote check monster    # ssh reachable? bilterm installed? same version?
```

Links run ssh with `BatchMode=yes`, so they cannot ask for a password or a passphrase. Use keys or
an ssh agent. `bilterm remote add` also takes `--port`, `--identity` and `--bilterm-path` (see
chapter 15, "Named machines").

**Tags** group machines. `bilterm remote add` has no tag option: add a `tags` line to the table it
wrote in `config.toml`. The table needs its `name` key.

```toml
[remotes.monster]
name = "monster"
destination = "me@monster.lan"
tags = ["gpu"]

[hosts]
autoconnect = ["monster"]    # linked when the session host starts
```

Or link by hand from the command box:

```text
:hosts connect monster
:hosts connect monster as box2     # a second link; it keeps monster's tags
:hosts list
:hosts reconnect monster
:hosts disconnect monster
```

`:hosts connect` also takes a bare `user@host`, which has no tags.

Both ends need a bilterm with cross-host control. It is newer than the 3.12.0 release.

## 3. Running a command elsewhere

### `--on`

```sh
bilterm ctl --on monster workspace.status
bilterm pane list --on monster
bilterm agent list --on @gpu
bilterm say --on monster "build finished"     # --on goes before the text
```

`--on NAME` picks one link, `--on @tag` every link with that tag. These commands talk to your local
bilterm, which forwards the call. `window`, `workspace`, `find` and `director` have no `--on`; use
`bilterm ctl --on`.

### The `on` param

Every RPC method and MCP tool takes `"on": "NAME"` or `"on": "@tag"`:

```json
{"method": "pane.list", "params": {"on": "monster"}}
```

`:hosts call` does the same from the command box:

```text
:hosts call monster workspace.status
:hosts call @gpu pane.list {}
```

### Host-prefixed selectors

Where an API call takes a pane or agent selector, a host prefix sends the call to that host:
`monster:w1:p2`, `monster:@claude`, `monster`, `@gpu`, `@gpu:p1`.

- A link name wins over a local spelling, also while the link is down.
- `@x` is a tag only when a link carries tag `x` and `x` is not a state word (`@idle`, `@working`,
  `@blocked`, `@done`, `@errored`, `@focused`, `@active`).
- Anything else is resolved on this machine, including a mistyped host name.

The list of methods that read a host prefix is in [docs/API.md](../API.md).

## 4. Reading results

One host returns the remote result unchanged. A tag returns one entry per host:

```json
{"results": [
  {"host": "gpu1", "ok": true, "result": {}},
  {"host": "monster", "ok": false, "error": "host link 'monster' is down (...)"}
]}
```

A link that is down still counts as a host, so it appears with `"ok": false`. One failed host does
not fail the whole call: check `ok` for each entry.

## 5. Errors

- `no host link named X (see :hosts list)`: `--on X` or `on` names no link.
- `no host links tagged @x`: no link carries the tag. An empty match is always reported as this
  error, never as an empty list, so a mistyped tag cannot look like success.
- A mistyped selector prefix (`monstr:p1`) is resolved on this machine, and the error names the
  whole selector.

`bilterm ctl`, `bilterm pane` and `bilterm agent` print the JSON-RPC reply and exit with status 0
also when the reply is an error. Scripts must look for the `error` member.

## 6. Slow work

A forwarded call waits at most 10 seconds, and your local control plane serves nothing else
meanwhile. For longer work, or many hosts, start it in the background and poll:

```text
:hosts call --async @gpu workspace.status     # prints a ticket
:hosts result <ticket>
```

Over RPC: `hosts.call` with `"async": true`, then `hosts.result` with the `ticket`. Each host call is
still limited to 10 seconds. A finished ticket is kept for 600 seconds. At most 256 tickets are kept
and 512 host calls can be pending at once.

## 7. Permissions

- RPC, MCP, `bilterm ctl`, `pane`, `agent` and `say --on` are API callers. They need
  `allow_config_write = true` under `[api]` in the local `config.toml` to connect, disconnect,
  reconnect or call. `hosts.list` and `hosts.result` are reads and always work.
- `:hosts` commands you type in the UI are never gated.
- The remote applies its own `[api]` settings to what it receives.
- The explorer window's token is refused `on`.

## 8. Mouse and keys

There is no mouse or key path for cross-host calls yet. The drawer lists linked hosts with their
sessions and panes; those rows are view-only, and Enter or a click shows a status message that
names the `:hosts` command. A later release adds an "Open here" action.

## 9. Limits

- A synchronous call holds your control plane for up to 10 seconds, so long polls on a remote
  (`agent.wait` mail form, `agent.events`) must use a shorter timeout.
- `on` and `--on` are synchronous only; use `hosts.call` with `async` for tickets.
- `hosts.*` methods cannot be forwarded: there is no host nesting.
- `bilterm agent wait --on` takes one host, not a tag.
- `pane.send_keys` with a host selector needs `bytes` or `hex`; use `on` with `keys`.
- One bilterm keeps at most 64 links.

## 10. Security

- Traffic goes over ssh only. Links add no listener, network port or credential store.
- On the remote, the control socket accepts only peers with your user id.
- `BILTERM_HOSTS_COMMAND` replaces the ssh command (it exists for tests and jump scripts). It has
  the trust of your own environment: never set it from untrusted input.

## 11. Troubleshooting

| Symptom | What to do |
|---|---|
| Link stays `down` | `:hosts list` shows ssh's message; run `bilterm remote check NAME`. |
| `Permission denied` | Load your key into the ssh agent; links never prompt. |
| `no host links tagged @x` | Check the `tags` line, and that the tagged machine is linked (`:hosts list`). |
| A `[remotes.NAME]` table is ignored | The table needs `name` and `destination`; a config that fails to load falls back to defaults. |
| `... set [api] allow_config_write = true` | Section 7. |
| Remote was ended and the link is `down` | Start bilterm there again; reconnects never start it. |
