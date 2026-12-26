# Safe Link & Path Opening, PR 2: Keyboard Hints (Phase 72.1, LINK-03)

**Spec:** `docs/superpowers/specs/2026-12-23-safe-link-and-path-opening-design.md` section 4.5 (section 6 item 2).
**Goal:** Hints mode opens links from the keyboard: label = link menu, `Shift`+label = copy, `Tab` = insert
mode; `:hints open|insert`; no `Ctrl+Alt` chord. Closes PR 1's temporary uniformity exception (A10).
**Not here:** `OSC 8` spans (LINK-04), remote open (LINK-05).

## Design

- `vt/detect.rs` uses the click detectors (`url_detect::find_urls`, `links::path::path_at`) on logical
  lines, so hints and clicks agree (`mailto:`, wrapped URLs, `main.rs:42`, tracebacks). Each hint keeps the
  `LinkTarget` it was labelled with, so output arriving after the labels appear cannot change what a label
  means. Detection stays text only: no file system look (also used by `pane.read`).
- `pane/hints.rs`: mode, `Tab`, `Shift`, and a pending pick. A pane cannot open a menu, so it records
  `HintPick { Open | Copy }`; `wm/hints.rs` takes it right after the key and runs it through
  `Action::LinkMenu` (menu anchored at the hint) or the menu's Copy.
- `Action::Hints(HintsDefault)` is `:hints open|insert`; `HintsToggle` (`:hints`, `Alt+F`, `F3`, leader `f`)
  uses `[links] hints_default`.
- Write gate: the pick goes through `apply`, so an API-typed label (`pane.send_keys`) is refused by the same
  `apply_link_menu` check as `:link-menu`. Entering hints and copying stay allowed.

## Decisions where the spec is silent

| # | Point | Choice |
|---|-------|--------|
| B1 | Paths that do not exist | Still labelled (insert and copy work); Open says why in the status line. No `stat` at hint time, so the spec's 256 candidate cap is not needed |
| B2 | `Shift` on IPv4 / git SHA | Copies (never inserts) |
| B3 | Two-letter labels | `Shift` on any letter copies |
| B4 | `Tab` used to move the selection | Now toggles the mode; `Down` / `Up` / `BackTab` still move |
| B5 | `:hints open` over the API | Not gated: it only draws labels, and opening stays gated |
| B6 | `:hints open` while hints are showing | Switches the mode, does not close |
| B7 | What `Shift`+label copies | What the menu's Copy row would (the resolved path); the screen text when there is no menu for it |

## Tasks (TDD)

- [ ] `tests/link_hints.rs`: labels, `Shift`, `Tab`, `Enter`, `:hints open|insert`, `hints_default`,
      `Alt+F`/`F3`/leader `f`, anchor, wrapped/mailto/traceback targets, stale-screen safety, API gate
      (`send_keys`, RPC, MCP).
- [ ] Detector, pane state, WM pick, parser and surfaces (completion, palette, help, action tests).
- [ ] Update older hints tests to the new default; user guide 6, 9, 18, README, CHANGELOG, module map.
- [ ] `scripts/verify.sh`.

`uniformity_exceptions`: none. Mouse is n/a for hints (right click is the mouse path).
