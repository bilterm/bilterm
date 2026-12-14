# Future enhancements

Ideas that are not scheduled for a release yet. Add new items at the top; move an item into a milestone plan when it is picked up.

## Floating macro bar and programmable macro keys

**Status:** requested by the owner. Not designed.

**Goal.** A floating bar of buttons and a set of programmable macro keys that run common workflow steps in the focused pane, so a repeated instruction to an agent or shell is one click or key.

**Scope asked for.**
- A floating macro bar (movable window, like the other side windows).
- Programmable, configurable macro keys.
- Three ways to define macros: a UI editor, the config file, and MCP.
- The macros also appear in the visualizer.

**Suggested default macros** (text typed into the pane, then Enter):

| Label | Sends | Note |
|---|---|---|
| Checkpoint | `checkpoint` | |
| Compact | `/compact` | |
| Clear | `/clear` | drops the agent's context |
| Continue | `continue from checkpoint` | |
| Commit + push | `commit and push` | outward-facing |
| Merge PR | `merge PR` | outward-facing, hard to undo |

Further candidates: `run the tests`, `verify`, `review the diff`, `open a PR`, `status`, `update the docs`, `cut a release`.

**Multi-step macros.** For example Checkpoint, then Clear, then Continue. Each step has to wait for the agent to finish the one before it, so this needs an idle or prompt-ready signal, not a fixed delay.

**Design points to settle.**
- One path: every key, button, RPC and MCP call lowers to `crate::action::Action`; text goes through the existing send path, with its `PROT`, `!ECHO LOCK` and browser-window refusals.
- MCP definitions are untrusted input: a macro added over MCP must not run, or change an existing key, without the user seeing and accepting it.
- Confirm before Clear, Commit + push and Merge PR (configurable per macro).
- Target is the focused pane only, never broadcast by default; refuse while a password prompt or full-screen program has the pane.
- Keys must not take over F-keys or Alt chords that the pane or bilterm already use.
- Macros may be global, per session or per agent kind (`/compact` means nothing to a plain shell).

## Optimize redraw, especially with large scrollback buffers

**Status:** observed by the owner, not yet profiled or diagnosed.

**Observation.** Switching layouts (for example tabbed to tiled to stacked) causes a lot of redraw and scrolling of the full session history. The cost seems to grow with the size of the scrollback buffer.

**Goal.** A layout switch, a pane resize and a focus change should cost roughly the same however much scrollback the panes hold. Only the visible rows should be recomputed or repainted.

**Leads to check (unverified).**
- `VtParser::resize` in `src/vt/mod.rs` rebuilds the parser and replays the stored stream when the column count changes (reflow). With a large scrollback that replay is proportional to history size, and a layout switch changes pane widths. Check whether a width change always replays everything, and whether the replay can be limited to the visible region, deferred, or done off the UI thread.
- The per-pane canvas cache (`src/ui/canvas_cache.rs`) is keyed on the canvas rect and grid size, so any layout change invalidates it. Measure how much of the cost is a cache miss versus a reflow.
- Scrollback is read through `set_scrollback` probes (`scrollback_used_rows`); check whether anything calls it per frame or per pane on a layout change.
- The host-terminal diff: a layout switch changes most cells, so the whole screen is rewritten. Check how much of the visible stall is output volume and how much is computation.

**First step.** Add a measurement before changing anything: a headless benchmark that fills a pane with, say, 100k scrollback rows, switches layouts, and records time per stage (reflow, paint, diff, write). `tests/perf_render_frame.rs` is the existing measurement harness to extend.

**Done when.** The benchmark shows layout-switch time roughly flat as scrollback grows, and the reflow cost is bounded.
