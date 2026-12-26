# Phase 72.2: Stable Drawer & Guarded Session Moves

Success criteria: `.planning/ROADMAP.md` (Phase 72.2).

## Already on main
- STAB-01: `src/wm/drawer/viewport.rs` keeps the navigator scroll position (`4dc7b413`), tested in `tests/drawer_click_stability.rs` (left dock only).
- STAB-05: `src/wm/topology_undo.rs` moves the same pane back and never ends a program (`fix/window-move-leftovers`, `tests/undo_keeps_programs.rs`).

## PR 1: navigator stability
- [x] STAB-01: cover the right, top and bottom dock in `tests/drawer_click_stability.rs`.
- [x] STAB-02: `RowDrag` records the press cell and the source window's spawn generation. `src/input/drawer_drag.rs` ignores motion of less than 2 cells and resolves the target at the release cell. A source window that is gone cancels. Tests in `tests/drawer_drag_threshold.rs`.

## PR 2: move guards and undo
- [x] STAB-03: both drag drops call `WindowManager::drop_apply`, which opens a confirmation (a `RenameDialogKind::ConfirmMove` dialog, so key, mouse and overlay routing are shared) for a cross-session move. Reorder and `:window move` / `window.move` stay immediate.
- [x] STAB-04: the move pickers open with no row highlighted; the dialog remembers the session it was opened in, so a parked session's window can be moved.
- [x] STAB-05: add tests for undo after a confirmed drop, after moving a session's only window and between two parked sessions.
