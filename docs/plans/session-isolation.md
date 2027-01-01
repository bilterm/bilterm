# Design: one process per session, and reliable restart

Status: PROPOSAL (no code). Extends `session-host-architecture.md` (P1-P6, shipped) and `session-restore-resume.md` (R1-R5, shipped).

## Problem

A network mount stopped answering and all of bilterm froze. Reproduced on 3.12.0 with a mount that never answers:

| Trigger | Other panes |
|---|---|
| A shell runs `ls` on the dead mount | keep working |
| Closing that stuck pane | keep working |
| bilterm opens a pane whose directory is on the mount | **all frozen until the mount returns** |
| `:theme browse <mount>/` | **all frozen until the mount returns** |

The cause is bilterm's own filesystem calls on its main thread, not the stuck shell. The blast radius is everything because the desktop window (`bilterm --gui`) is one process that owns every session.

Two fixes are needed. Neither replaces the other:

1. The main loop never waits on a filesystem (branch `fix/hung-filesystem`). Without it, a dead mount still freezes a whole session.
2. One process per session (this document). Without it, any other hang, crash or memory leak still takes everything.

## What already ships

Session hosts that own PTYs (`--host-ptys`), the attach protocol, live transfer of running shells between hosts with PIDs unchanged (`session.transfer`), a supervisor with restart policy and memory limits, live upgrade (`daemon restart --live`), and a thin GUI (`--thin-gui`, `gui_ui_mode = "thin"`).

## What is missing

1. All sessions share one host (`main`).
2. The desktop window owns its terminals by default instead of attaching to a host.
3. A client attaches to one host; it cannot show sessions from several.
4. Checkpoints are per session, but a restore runs as one wave inside one process.

## Target

```
supervisor (small, owns no terminals)
 |- registry: session -> host, pid, state, last heartbeat
 |- host "s-<session>"   one process: panes, screen state, checkpoint, restore queue
 |- host "s-<session>"
 '- ...
window (GUI or TUI): owns no terminals; attaches to many hosts
```

- **Unit of isolation: the session.** A process per window would break splits, broadcast and shared layout. Windows and panes still get their own restart, kill and checkpoint inside the host.
- **A stuck host is visible, not contagious.** Each host answers a heartbeat from its main loop. After 3 s without one, the window marks that session "not responding" and offers wait, restart or kill. Other sessions stay usable.
- **Restart a session:** first live (`restart --live`, shells keep running). If the host does not answer, kill it and restore from its checkpoint; shells in that session end, and agents resume by conversation id.
- **Kill:** a process stuck in the kernel on a dead mount may not exit even after SIGKILL. The registry marks it abandoned and starts the replacement without waiting.
- **Checkpoints:** each host writes only its own session, so one session cannot delay or damage another's.
- **Pacing across hosts:** agent launches need a shared limit. The supervisor hands out launch slots; a host that cannot reach it falls back to one launch at a time.

## Steps

| Step | Result | Depends on |
|---|---|---|
| I0 | Main loop never blocks on a filesystem; stall watchdog in the log | - |
| I1 | Agent restore knows profiles and never types over a person | - |
| I2 | Heartbeat, "not responding" state, per-session restart and kill commands on today's hosts | I0 |
| I3 | One host per session; registry maps session to host; `session.transfer` moves existing sessions over | I2 |
| I4 | One window attaches to many hosts (session list, switching, moving panes between sessions) | I3 |
| I5 | Desktop window uses hosts by default; `--in-process` stays as the fallback for one release | I4 and the thin GUI gaps below |
| I6 | Per-window checkpoint and restart in the UI, keys, commands and API | I3 |

## Open points

- I5 is blocked by known thin GUI gaps: #222 to #227 (audio, clipboard, live config reload, recording, video and image pixels).
- #350 (panes lost while their processes live) must be understood before I3, because I3 depends on the same hand-over code.
- Moving a pane between sessions becomes a transfer between two processes. Pane-level transfer does not exist yet.
- About 25 sessions means about 25 host processes. Measure idle memory per host before I3.
- Windows cannot pass terminals between processes; it keeps the in-process mode.
- Phases 73-77 (multi-window) build on the same attach code. I4 should come before Phase 74, or the work is done twice.

## Acceptance test

With several sessions running, make one host hang (dead mount, then SIGSTOP). Typing in every other session must stay under 100 ms, the window must show which session is stuck, and restarting it must not change any PID in the others.
