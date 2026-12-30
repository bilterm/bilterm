# Session restore & agent resume, with a paced relaunch (herdr-style)

Status: shipped in 3.8.0: R1-R5 (#291-#295), all-session resume (#296) and the review and trial fixes (#297, #300, #302). This is the design as written beforehand; where it differs from the program, `CHANGELOG.md` and the code are right.

## Goal

After a crash, kill, reboot or `bilterm` quit, every terminal comes back where it was:
same window layout, same working directory, same program. Agent CLIs (`claude`, `agy`,
`cursor-agent`, `grok`, `codex`, ...) reopen **the same conversation**, not a fresh one.
The relaunch must not stampede the machine, the network or the model providers.

## What existed before this work (verified in source, 2026-12-09)

| Piece | Where | Gap |
|---|---|---|
| Debounced background checkpoint `<session>.ckpt` (+`.bak`, durable write), `.running` marker, unclean-exit recovery | `src/wm/resilience.rs` | Fine. Reuse. |
| Per pane: `cwd`, `shell`, `shell_args`, `running_command`, `remote_target`, scrollback, history | `SavedPaneState`, `src/wm/session.rs:32` | `running_command` is only **what the user typed** (`claude`). No session id. |
| Replay on restore: write `cmd\n` to the PTY | `layout_profile.rs:640`, `journal.rs:333` | Off by default (`session_restore_processes=false`). Starts a **fresh** agent. Fires **all panes at once**. Denylist is only `exit/logout/:q`. |
| Foreground probe (`tcgetpgrp` + `/proc` / libproc) | `src/wm/fg_probe.rs` | Returns names only, no pid, nothing persisted. |
| Agent detection table | `src/wm/agent_registry.rs` | No resume adapter. |
| Live PTY survival across UI restarts (`kept-*` hosts, fd handover) | `src/daemon/auto_reattach.rs`, `quit_handoff.rs` | Tier 1 below. Already works; do not duplicate. |
| Backoff + crash-loop breaker | `src/daemon/restart_policy.rs` | Pure, clock-injected. Reuse for per-pane relaunch. |

## What herdr does (observed in `~/.config/herdr/session.json`)

Per pane it stores `cwd` plus `agent_session {source, agent, kind: "id", value}`. The id comes
from per-agent **hooks** that `herdr integration install` drops into each agent's config
(`claude`, `codex`, `opencode`, `qwen`, `antigravity-cli`, `grok` show "current" here). On
restart herdr relaunches the agent with its resume flag and that id. On this machine herdr
holds 58 workspaces / 69 tabs and 14 agent sessions, and is the reason 13 `agy --conversation <uuid>`
processes are running right now.

## Three restart tiers

1. **UI restart, host alive**: PTYs survive in a kept host; reattach. No relaunch. (exists)
2. **Host/app killed, machine up**: checkpoint is intact; relaunch panes under the pacer. (new)
3. **Reboot / power loss**: same as 2, plus a boot-storm guard (below). (new)

Intentional ends are never restored: a pane the user closed is gone from the next snapshot, and
a pane whose agent exited back to the shell is checkpointed as plain shell (within 750 ms).
A clean quit writes one final snapshot **before** children are signalled, tagged
`reason = "clean-quit"`, so quit-and-reopen also resumes.

## Calibration: this machine today

- Live bilterm: 46 shell panes; 16 saved sessions; commands in the checkpoints: 13 `claude`,
  13 `agy`, 3 `cursor-agent`, 2 `ssh`, 2 nested `herdr`, 1 GUI app.
- One `agy` = 410-570 MB RSS **plus** 3 Node MCP children (about 53 + 83 + 90 MB) and a cold
  MCP handshake each. Roughly 0.7-1 GB and a CPU burst per agent.
- 27 agents at once = ~20-27 GB, ~80 Node processes and 27 concurrent provider logins/handshakes
  on a box with 32 cores / 183 GB. The Mac (`bigmac`) is far smaller, and provider rate limits
  do not scale with RAM. Memory alone is therefore the wrong gate; use concurrency + spacing +
  load/memory + provider back-pressure.
- Several panes share one cwd (many `~/src/...` shells; several agents under one repo), so
  `--continue` ("latest for this cwd") would resume the **wrong** conversation. Exact ids are required.

## Design

### 1. Capture: a session identity per agent pane

New `SavedAgent` on `SavedPaneState` (all fields `#[serde(default)]`; `format_version` 1 -> 2,
v1 files load unchanged):

```
agent:        "claude" | "agy" | "cursor-agent" | "grok" | "codex" | ...
session_id:   Option<String>      // exact conversation/session id
id_source:    hook | pidfile | argv | scrape | none
resume_flags: Vec<String>         // user flags worth keeping (--mode accept-edits, --model X)
fg_pid_start: Option<u64>         // guards pid reuse
observed_at:  u64
profile:      Option<{name, dir}> // non-default configuration directory (account)
```

Id sources, best first (never trust a lower one when a higher one exists):

1. **Hook** (exact, herdr's approach): `bilterm integration install <agent>` writes the agent's
   own hook so it runs `bilterm ctl agent.session --pane "$BILTERM_PANE_ID" --agent A --id "$ID"`
   (the shell already has `BILTERM_SOCKET`). New RPC `agent.session.report`, MCP parity.
2. **Pidfile** (zero config): `claude` writes `~/.claude/sessions/<pid>.json` (`sessionId`, `cwd`);
   `grok` writes `~/.grok/active_sessions.json` (`session_id`, `pid`, `cwd`). Map from the pane's
   foreground pid (extend `fg_probe` to return pid + start time).
3. **argv**: `agy --conversation <id>` / `-r <id>`, `cursor-agent --resume <id>`.
4. **Scrape**: newest conversation file created after the pane's agent started
   (`~/.gemini/antigravity/conversations/*.pb`, `~/.cursor/chats/<hash>/<id>`, `~/.claude/projects/<slug>/*.jsonl`),
   accepted only if exactly one pane claims it. Otherwise the id stays `None`.

`running_command` stays (it is the human-typed line); `resume` never derives from raw `/proc`
argv, which is the existing deliberate rule in `scroll.rs:732`.

**Profiles** (`src/wm/agent_profile.rs`). Aliases such as `claude-ultra` set a directory variable
and run `claude`, so the account is only visible in the agent process's environment
(`/proc/<pid>/environ`; macOS `KERN_PROCARGS2`). Only one allow-listed variable per agent is read
out, stored or shown: `CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `GROK_HOME`, `OPENCODE_CONFIG_DIR`,
`PI_CODING_AGENT_DIR` (`agy` has none). The value must be an absolute path without control
characters, at most 512 bytes. Pidfile, registry and scrape lookups use the pane's own directory;
a changed profile drops the old id. The resume line carries it
(`CLAUDE_CONFIG_DIR=<dir> claude --resume <id>`), as does a parked command. The name is the
directory's (`.claude-ultra` -> `claude-ultra`); a typed alias with that name is replaced by the
agent's program. A typed line naming another agent than the detected one is ignored.
Windows and remote panes cannot be read: they count as the default directory.

**codex has no exact source for a pane.** One shared app-server process holds every rollout open
(file descriptors name no pane) and runs the hooks (their pid does not descend from the pane).
A rollout header gives only `cwd` and time, so codex stays with the scrape rule (exactly one
fresh conversation for exactly one pane, subagent rollouts skipped) and is otherwise parked.

### 2. Resume adapters (`src/wm/agent_resume.rs`, pure, table-tested)

| Agent | Resume argv | Verified locally |
|---|---|---|
| claude | `claude --resume <id>` | `--help` |
| agy | `agy --conversation <id>` | `--help` |
| cursor-agent | `cursor-agent --resume <id>` | `--help` |
| grok | `grok --resume <id>` | `--help` |
| codex | `codex resume <id>` | `--help` |
| gemini | `gemini --resume <id>` | `--help` (takes index/`latest`, id form unverified) |

Rebuild from the typed line: strip `-c/--continue/-r/--resume/--conversation` and any prompt
argument, keep the other flags, append the resume flag. No id and no safe fallback =>
**park** the pane (below) instead of guessing. Agents with unknown syntax fall back to park.

### 3. Safety classification (what may auto-start)

| Class | Examples | Default |
|---|---|---|
| `shell` | idle prompt | start at once (cheap), still rate-limited |
| `agent` with id | above | auto-resume, paced |
| `agent` without id | | park |
| `ssh` / `tmux attach` | `ssh bigmac.local` | auto, per-host cap |
| `watcher` | `htop`, `tail -f`, `less`, `vim` | auto |
| `other` typed command | `make deploy`, `rm -rf x && ...` | **park** (one key to run) |

This replaces today's all-or-nothing `session_restore_processes` for typed commands, which would
re-run anything that was last typed. `session_restore_processes=true` keeps its meaning of
"also auto-run `other`".

Parked pane: shell in the saved cwd with the command pre-typed in the prompt editor and a
banner `⏸ resume claude dc065859…  [Enter] run  [Ctrl-R] resume all`. Nothing runs until asked.

### 4. Pacing: `RestoreScheduler` (`src/wm/restore_sched.rs`)

Pure and clock-injected like `restart_policy.rs`; the WindowManager tick feeds it `now`, load and
memory and executes the launches it returns. One queue, per-class budgets:

| Class | Max concurrently *starting* | Min spacing | Notes |
|---|---|---|---|
| shell | 8 | 100 ms | |
| agent | **2** | **2 s + 0-1 s jitter** | "starting" ends when the pane is ready (see below) or 25 s |
| ssh | 4, **2 per host** | 500 ms | sshd `MaxStartups` default is 10:30:100 |
| watcher / other | 4 | 250 ms | |
| gui | 1 | 3 s | |

Order: the focused session, visible panes first (focused pane very first), then other sessions
by most-recent activity. Panes in unfocused sessions are **lazy** by default (state `queued-idle`):
they start when the session is first selected, or when the focused session has drained and the
background trickle reaches them. Configurable: `restore.background = "trickle" | "on-focus"`.

*Ready* detection: agent hook `ready`/`idle` if present, else PTY output quiet for 1.5 s after
first output, else timeout. A pane that is never ready in 25 s counts as started (do not wedge the queue).

Pane gates (`src/wm/restore_gate.rs`), checked before every launch and retry:
- defer (no attempt used): shell not in front or not at its prompt (OSC 133 mark when the shell
  sends them, else output quiet 1.5 s, or silent 25 s), password prompt or echo-off, alternate
  screen, a draft in the prompt editor, read-only; after 5 min of this the job is parked;
- drop for good: a person or API caller wrote to the pane since the job was queued
  (`CompositePane::input_seq`; the restore's own typing does not count);
- after a launch, the same count: an exit after someone used the pane is intended, not a failure;
- foreground not probeable (Windows, remote): the program-in-front check is skipped, and an agent
  returning to the shell is not detected, so only a shell exit can lead to a retry.

Gates checked before each launch (defer, do not drop):
- load: `loadavg1 / ncores < 0.75` (Linux `/proc/loadavg`, macOS `sysctl vm.loadavg`);
- memory: `MemAvailable > 2 x class estimate` (agent estimate 1 GB, learned from the observed RSS
  of earlier agents in this wave);
- breaker (provider back-pressure): output matching `429|rate.?limit|overloaded|too many requests`
  within 10 s of launch pauses the whole **agent** class for 30 s, doubling to 5 min, and
  halves agent concurrency to 1 until it clears.

Failure: exit within 10 s non-zero => retry with `restart_policy` backoff (2 s, 4 s, ... cap 60 s);
3 failures in 5 min => `failed`, pane left on a shell with the error banner, no more automatic tries.

Storm of the storm: the restore wave is journaled (`restore_wave = {id, started, launched}` in the
checkpoint). If the app dies during a wave, the next start sees an unfinished wave and enters **safe
mode**: layout + shells only, every agent parked. Boot guard: if uptime < 90 s or loadavg is
already > ncores/2 at start, the first launch waits for load to settle (max 60 s).

Expected drain on this machine's inventory (27 agents): focused session usable in under 10 s;
the whole fleet in ~70-120 s at concurrency 2 / ~2.5 s spacing; peak concurrent *cold* agents 2.

### 5. Surfaces (one `Action`, every interface)

`:restore status | now [pane] | all | pause | resume | park <pane> | skip <pane>`, RPC
`session.restore.{status,now,pause,resume}`, MCP tools, and `bilterm ctl`. The pane tile shows
`⏳ #3 queued`, `▶ starting`, `⏸ parked`, `✖ failed (3/3)`. Config:

```toml
[restore]
mode = "resume"            # resume | layout-only | off
background = "on-focus"     # on-focus (default) | trickle
agent_concurrency = 2
agent_spacing_ms = 2000
load_ceiling = 0.75
```

All new state goes through `secure_fs` (0700/0600, atomic). New code stays under the 800-1000 line
soft target: `agent_resume.rs`, `restore_sched.rs`, `agent_ident.rs` (id capture), `restore_ui.rs`.

## Phases (each its own PR, each `scripts/verify.sh` PASS)

| # | Deliverable | Test |
|---|---|---|
| R1 | `RestoreScheduler` + `restart_policy` reuse; replaces the unpaced loop; shells/agents/ssh classes | Table tests under a fake clock: concurrency never exceeds the cap, spacing holds, focus-first order, breaker, safe mode |
| R2 | `SavedAgent`, `fg_probe` pid, pidfile/argv ids (claude, grok, agy argv), v1->v2 migration | Golden v1 `.ckpt` loads; resume argv table |
| R3 | Resume adapters + classification + parked panes + `:restore` surfaces | Headless WM: kill panes, restore, assert the exact argv written per agent |
| R4 | Hook integration (`bilterm integration install|status`) and scrape fallbacks | Hook script test against a fake socket |
| R5 | Final snapshot on clean quit; boot guard; calibration fixture | Fixture replays an anonymised copy of this machine's inventory (46 panes / 27 agents) and asserts the drain bound |

Order R1 first: it is useful on its own (it fixes the burst even for the existing replay) and
carries no format change.

## Decisions (owner, 2026-12-09)

1. Non-agent typed commands are **parked**: tracked in the checkpoint, never lost, and launched
   by the user. Launching must be trivial: `Enter` in the pane, a click on the banner, `:restore now <pane>`,
   and `:restore all` / `Ctrl-R` for every parked pane in a session. Parked panes also appear in the agents/drawer list.
2. Background sessions restore **lazily** (on first focus) to balance load; `restore.background = "on-focus"` is the default.
3. Hook integration is approved, but only through an explicit `bilterm integration install`, never automatically.

## Not verified when designed

No code was run for this design. Resume flags are from each CLI's `--help`; `gemini` id form,
`grok --resume` behaviour with several panes in one cwd, and whether `claude` pidfiles survive
`--resume` (the id may change) must be proven in R2 before relying on them.
