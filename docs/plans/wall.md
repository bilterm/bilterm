# Wall: one message to every agent and terminal

Like UNIX `wall`: the person writes one message ("checkpoint, rebooting tonight") and every AI agent and terminal gets it, with a first-class window to write, follow, search and reuse messages.

## Delivery
One message gives one delivery record per pane, in every session of the instance. States: `submitted`, `waiting(reason)`, `noticed`, `skipped(reason)`, `failed(reason)`, `cancelled`.

| Pane | What happens |
|---|---|
| AI agent, idle, empty prompt | The text is submitted at its prompt: `submitted` |
| AI agent, working | `waiting(working)`; submitted when it goes idle |
| AI agent, draft in its prompt, or an approval question open | `waiting(draft)` / `waiting(question)`; never typed over, never answers the question |
| Shell or other program | Never typed into. Notice on the pane and the unread envelope: `noticed` |
| Password prompt, editor window, dead pane | Notice only, or `skipped` |

- When the prompt state cannot be told, treat it as a draft and wait. Waiting deliveries expire (default 60 min) and can be cancelled or retried by the person.
- A waiting delivery is not restored after a restart: an old "rebooting tonight" must not reach agents tomorrow.
- Text is sanitised: no control characters or escape sequences, 4 KiB at most, newlines kept only inside a bracketed paste.
- API and MCP callers need the same write gate as other calls that type into panes, plus the mail rate limit. An agent cannot wall without it. The sender is always recorded.

## Window
Overlay `Wall`, non-modal, movable, resizable, pin and dock like the Clipboard window.
- Input pane at the top: multi-line, `Enter` sends, `Alt+Enter` new line, scope chip (everyone / agents / terminals / this session) and a live count of who will get it.
- History below: newest first, scrollable, keyboard and mouse selectable, search box, details showing each pane's state.
- On a selected entry: copy, put back in the input, send again (asks first), cancel waiting, delete.
- An arriving message also raises a pop-up notice that stays until dismissed and does not take the keyboard.

## Surfaces
Everything lowers to `Action::Wall(WallOp)`: `:wall` (opens), `:wall <text>`, `:wall --agents|--terminals|--session <text>`, `:wall history|search <q>|cancel <id>|clear`; menu, palette, completion, help, one free key checked against every key table; RPC `wall.send|history|cancel`, MCP, `bilterm ctl`; a CLI `bilterm wall <text>`, also from stdin.

## History
Private `0600` file through `secure_fs`, newest 500 messages, atomic writes, survives restart. A damaged file is set aside, never fatal.

## Steps
- W1 registry, history, delivery engine, `:wall`, headless tests.
- W2 window, notice, keys, mouse, snapshots.
- W3 RPC, MCP, CLI, gates, docs, changelog, arch map, full gate.
- W4 (after W1-W3) other bilterm processes on this machine, through `discover_daemon_peers`; reports unreachable ones by name.
