# Windows in more than one session (home + links)

Status: PROPOSED (2026-12-12). Nothing here is implemented. Line numbers are `origin/main` at
`700204e`.

A window has one **home** session and may be **linked** into others (like `tmux link-window`).
The home restarts and restores it exactly once. Closing it from a linked session only unlinks.
The move-to-session picker offers **Move** or **Link**. This must be settled before workspace
export/import is built.

## 1. What the code does today

| Area | Today |
|---|---|
| Ownership | The active session's panes are `WindowManager.panes` (`wm/mod.rs:243`); every other session owns its own map in `BackgroundSessionState` (`wm/window_manage.rs:133`). A pane is in exactly one. |
| Switching | `park_active_session` / `activate_parked_session` move the whole map (`wm/window_manage_bulk.rs:453`, `:479`). |
| Pane ids | Unique per session only. The counter is reset to `max+1` on activate (`window_manage_bulk.rs:488`) and on restore (`wm/layout_profile.rs:681`), and to 2 for a new session (`wm/session_manager.rs:257`). |
| Id collisions | Move renumbers a colliding pane with `set_id` (`wm/window_manage.rs:542`), but the child keeps the old `BILTERM_PANE_ID` set at spawn (`pty/mod.rs:106`). The drawer works around repeats (`wm/drawer/ops.rs:204`); `drawer_close_selected_pane` (`:224`) passes a selected id to `remove_pane`, which only knows the active session. |
| Global tables keyed by id | Agent mail, prompt queue and fleet references are purged whenever a pane map is replaced so reused ids do not inherit them (`wm/session_manager.rs:184`). |
| Removal | `remove_pane` drops the pane, ending its program, and refuses the last pane (`wm/mod.rs:868`). |
| Restore | One `SavedPaneState` per window, keyed by `id` (`wm/session.rs:32`). The restore set holds every live session (`wm/restore_set.rs:128`, `:143`); the queue is keyed by (session, pane) with 20 bits for the pane (`wm/restore_run.rs:30`, `:209`). |
| RPC/MCP | `window.move` (`api/rpc_window.rs:12`), `pane.list` and `window.list` cover the active session; `pane_key` already guards against id reuse (`wm/pane_key.rs:51`). |
| Session map | `Drop` only records a display override and reports "Moved window"; nothing moves (`wm/session_map.rs:294`). |
| Coordinates | `y<n>` is the pane id and resolution scans active panes only (`wm/coordinates.rs:358`, `:378`). |

## 2. Data model

### 2.1 Two identifiers

| Id | Scope | Use |
|---|---|---|
| `PaneId` (integer) | Unique across all sessions in one process; monotonic, never reused | Everything at run time: commands, RPC, `BILTERM_PANE_ID`, coordinates |
| `uid` (random 16 hex) | Permanent, saved with the window | References between files, export bundles |

`next_pane_id` becomes one counter that is never reset. All allocation goes through one function
(today: `wm/mod.rs:826`, `session_empty.rs:54`, `window_manage.rs`, `window_manage_bulk.rs`,
`v2_runtime.rs`, the hard-coded `1` in `session_manager.rs` and `layout_profile.rs:660`).
`set_id` on move goes away. `MAX_PANE_ID` and the restore key both allow 2^20
(`wm/host_journal.rs:43`); allocation fails with a message at that bound.

### 2.2 Ownership: home owns, a linked session borrows

- `WindowManager` keeps `links: uid -> { home, linked sessions }` (private, new module
  `wm/links.rs`; `layout_profile.rs` is already near the 1200-line backstop).
- Each session's layout (split tree, z-order, tray, zoom, order) may contain a linked id. Layout
  is per session. Title, alias, theme/outline, scrollback and program belong to the window.
- Activating a session moves its linked panes from their homes into `panes`; parking returns them
  first. So the ~400 existing `panes` uses keep meaning "windows on screen".
- While a pane is on loan its home must still see it. Every read of a parked session's panes
  (snapshot, restore set, transfer, polling, exit hand-off, drawer, group view, attention) goes
  through one accessor that includes loans, and counts a window once.
- Sites that drop or replace `panes` wholesale must return loans first, or they would end another
  session's program: `install_sole_pane` (`session_empty.rs:71`), snapshot apply
  (`layout_profile.rs:666`), new session (`session_manager.rs:251`), hydrate failure
  (`window_manage.rs:616`), and the id purge (`session_manager.rs:184`).

Alternative not proposed: one global pane store with per-session membership. It is cleaner and
removes the loan step, but touches every `panes` use. Revisit if the accessor grows exceptions.

Not linkable at first: the quick terminal, the empty-session placeholder, tmux-mirrored and
fleet SSH/tmux panes (their lifetime belongs to a link or fleet node).

### 2.3 On disk

```toml
format_version = 3              # only when the session has links, else stays 2
# split_tree, z_order, window_order, panes: home windows only
[[panes]]
id = 4
uid = "9f2c51ab03de7710"        # new, optional
[[links]]
uid = "51d0c3aa9e8b2f14"
home = "research"               # hint; resolved by uid if stale
[linked_view]                   # split_tree, z_order, window_order including links
```

- The primary layout stays link-free, so a build that ignores the new fields still reads a
  consistent layout (the restore set and `load_session_snapshot_any`, `window_manage.rs:632`, do
  not check the version). A session holding only links is written as `empty_session`; the restore
  set filter (`restore_set.rs:83`) then keeps it.
- Version 3 makes an older `:session restore` refuse (`session.rs:673`) instead of silently
  dropping links on the next save.

### 2.4 Id migration and back-compat

| State | Rule |
|---|---|
| v1/v2 session files | Load as now. A missing `uid` is generated and written at the next save. |
| Saved `id` | Kept if free in this process, else remapped before the shell is spawned (layout, tray, selection, chrome remapped with it). |
| Duplicate `uid` (copied session file) | The second load gets a new `uid`; links stay with the first home. |
| Restore set, host journal | Same rules. Journal validation (`host_journal.rs:94`) also rejects duplicates across sessions. |
| Session transfer | `uid` and links travel in the bundle; `XFER_VERSION` 1 to 2. Session renames on arrival (`session_transfer.rs:206`) rewrite `home`. A taken id is renumbered (question 6). |
| Aliases from semantic addressing (PR #299 stack, not on main) | Stored on the pane, so they follow the window. A linked window reports its home as the session fact. |

## 3. Close, kill, detach

`remove_pane` stays the only way to destroy a window (`ARCH-R02`) and now also removes it from
every session's layout. A new `close_window(id)` decides: in a linked session it unlinks; in the
home it destroys.

| Event | Home | Linked session |
|---|---|---|
| User close (focused close, frame `[x]`, tab bar, tray, drawer, bulk close) | Destroy; with live links, ask: "also open in A, B" (question 1) | Unlink, program keeps running |
| Program exits, `web.kill`, swarm/tmux/fleet cleanup | Destroy everywhere | Destroy everywhere |
| Move | Home changes to the target; other links stay | Moves the link; the home is unchanged |
| Link to a session already holding it | No-op with a message | same |
| Detach, `:quit`, hand-off | No change to links | No change |

Callers to sort between the two: `mouse_wm.rs:420`, `tab_bar_mouse.rs:26`, `tray/op.rs:153`,
`drawer/ops.rs:224`, bulk close (`window_manage_bulk.rs:175`, `:210`) use `close_window`;
`rpc_web.rs:94`, `pane_hold.rs:44` and the rest keep `remove_pane`.

Unlinking the only window of a linked session applies `session_on_empty`, as closing does now. A
program exit that empties a background home applies the same policy to that home.

### 3.1 Deleting or killing a home session

Today `end_session` drops the session's panes and `:session delete` also removes its file
(`wm/session_end.rs:91`, `session_manager.rs:481`).

- **Delete:** each window that is linked elsewhere is re-homed to the most recently used linking
  session (saved-only ones count). Its record is written to the new home before the old file is
  removed. Unlinked windows end. The status line lists what moved.
- **Kill** (file kept): a window linked into a *live* session is re-homed the same way. One linked
  only from saved sessions ends; the home file still has it, so those links stay valid.
- **Delete of a linking session:** removes its links only.
- A link whose `uid` cannot be found is dropped on load with a one-line note.

## 4. Restore

- Only the home writes a pane record and queues a restore job. A linking session never spawns.
- Restoring a linking session first brings up each home it needs, then attaches the links in a
  second pass. `hydrate_saved_session` swaps the active session, so it must not nest; a cycle
  (A links B, B links A) is then harmless.
- Restore keys stay (home, pane). `restore_pane` (`restore_run.rs:225`) must find a loaned pane,
  and "visible" for scheduling includes visible through a link.
- Topology undo replays snapshots (`window_manage_bulk.rs:396`) and could spawn a second copy of
  a linked window. Undo of link/unlink reverses the link instead; snapshot undo matches by `uid`.

## 5. Two views at different sizes

A window has one PTY, so one size.

- One client: only the session in front is laid out (`wm/mod.rs:1118`), so a linked window takes
  that session's rect on switch and the program gets `SIGWINCH`. An unchanged size is already a
  no-op (`pane/mod.rs:607`). Parked sessions never resize.
- Several clients on one host: they all see the host's one active session; `Attach.session` only
  selects composed mode (`attach/conn.rs:520`). The existing rule holds: the most recent
  read-write client sets the size (`attach/size_owner.rs:3`). Nothing changes.
- If per-client session views are added later, a window takes the size from the most recently
  active viewer and other views clip or pad it. Out of scope.

## 6. Surfaces

All lower to `Action` and `WindowManager::apply`.

- Picker: the "Move to session..." dialog (`wm/drawer/menu.rs:100`, `rename_dialog.rs:259`) gets a
  Move/Link toggle, default Move. PR #305 also edits this dialog; land it first.
- Commands: `:window link <id> <session>`, `:window unlink [id]`, plus bulk link.
- RPC: `window.link`, `window.unlink`; `window.move` unchanged. `window.list` and `pane.list` add
  `uid`, `home`, `links`. MCP gets the same operations beside `move` (`api/mcp.rs:851`).
- Drawer and session map mark linked windows. The session map drop performs the move or link.
- Coordinates: a linked window resolves under whichever holding session is active; its canonical
  form uses the home.

## 7. Export/import: what the format needs

Against `docs/plans/workspace-export-import.md` (branch `docs/workspace-export`):

1. Every window in `layouts/` and `sessions/` carries its `uid`; `id` is meaningful only inside
   that file.
2. A session entry carries `links` and `linked_view` (section 2.3). A window's content and command
   appear once, in its home.
3. `repos.toml` `panes = [1, 4]` must list uids; ids are not stable across machines.
4. A linked session exported without its home gets the window as its own, layout only; the
   manifest records that this happened. This matters because `share` selects sessions.
5. Import checks `uid` shape and count, remaps any `uid` already present consistently across the
   bundle, and never links into a session that is not in the bundle. Renamed sessions (`name-2`)
   rewrite `home`.
6. `bundle_version = 1` includes these fields from the start, so L2 precedes export phase E2. E1
   (repo detection) is independent apart from item 3.

## 8. Phases

Each ends with `scripts/verify.sh` passing.

| Phase | Content | Tests |
|---|---|---|
| L0 | Process-wide ids, `uid`, remap on load and transfer; no links | Two restored v2 files that both use id 1 get distinct ids and `BILTERM_PANE_ID`s; move keeps the id; agent mail does not cross sessions; drawer close hits the selected window |
| L1 | `wm/links.rs`, loan on switch, `close_window`, in memory only | Link, switch both ways, park: same `spawn_generation`, one program; unlink leaves it running; every wholesale-replace site with a loan outstanding; exit destroys everywhere |
| L2 | Format v3, restore set, host journal, transfer v2, rename, undo | Round trip spawns once; cycle of links; stale `home`; v2 golden files load; old-reader view of a v3 file is consistent; hand-off keeps links |
| L3 | Delete/kill re-homing | Live, parked, pending and saved-only linkers; crash between writing the new home and removing the old file leaves one record or a repairable duplicate |
| L4 | Picker, commands, RPC, MCP, drawer, session map | Surface parity; MCP and RPC golden output; `insta` snapshot of the dialog; `ro` clients cannot link |

L1 has no user surface, so links cannot be created before L2 and L3 are in.

## 9. Decisions (owner, 2026-12-12: all proposed answers accepted)

| # | Question | Decision |
|---|---|---|
| 1 | Close in the home while links are live: destroy, or re-home? | Confirm, then destroy everywhere (as `tmux kill-window`); the prompt offers "move to A instead". `--force` and scripts skip it. |
| 2 | Delete home: re-home, or refuse? | Re-home (section 3.1); no program dies because another session was deleted. |
| 3 | Theme, outline and name: per link or per window? | Per window; only placement is per session. |
| 4 | Does restoring a linking session start the home's other windows? | Yes: hydrate the whole home, under the normal restore policy. Restoring single windows adds a partial-session state. |
| 5 | Do agents address a linked window as part of the linking session (`pane.list`, `@` selectors)? | Yes, listed with `home`; mail and queues follow the window. |
| 6 | Transfer into a host where an id is taken: the child's `BILTERM_PANE_ID` goes stale. | Accept and renumber, also export `BILTERM_PANE_UID` to new children and let `from_pane` resolve by it. |
| 7 | Ids become sparse and grow (`y37`) instead of restarting per session. Acceptable? | Yes. Window order already gives positional numbering where that is wanted. |
