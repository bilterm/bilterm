# Safe Link & Path Opening, PR 2: Hints Open Mode (Phase 72.1, LINK-03): Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Spec:** `docs/superpowers/specs/2026-12-23-safe-link-and-path-opening-design.md` (sections 4.4, 4.5, 4.8, 5; section 6 item 2).
**Baseline:** `origin/main` @ `718b4a5d`, branch `feat/safe-links-hints`.

**Goal:** In hints mode (`Alt+F`, `F3`, leader `f`, `:hints`) a label opens the link menu at that hint, `Shift`+label copies the target, `Tab` switches to insert mode. No new chord, so it works on the Linux text console.

**Not in PR 2:** `OSC 8` cell spans (LINK-04), remote open and the thin client (LINK-05).

**Architecture:** Hints and right click share one link scanner. Entry and keys go through the `WindowManager`, so the existence rule and the write gate of the link menu apply unchanged.

```
Alt+F / F3 / leader f / :hints [open|insert]
    -> Action::{HintsToggle, HintsSet} -> wm/hints.rs
         exists = the link menu's rule (remote pane or blind API caller: no file system look)
         VtParser::visible_link_spans(exists) + IPv4 / SHA / path-like tokens -> pane/hints_mode.rs
keys -> input/hints_keys.rs
    label (Open)       -> Action::LinkMenu(OpenFound | Open) at the hint's cell
    Shift+label        -> Action::LinkMenu(CopyFound)
    label (Insert, or a hint without a link) -> insert + yank
    Tab                -> Action::HintsSet
```

---

## Global rules for every task

- TDD: write the listed tests, run them, see them fail, implement, see them pass, commit.
- No `pub` fields on `WindowManager` or `CompositePane`. `handle_wm_key_event` is not touched.
- Line ceiling is 1200 (hard). `src/colon_command/execute_wm.rs` (1191), `src/wm/mod.rs` (1192) and `src/pane/mod.rs` (1186) are nearly full: one-line match arms only in the first, nothing in the other two (new submodules are declared with `#[path]` from a sibling).
- A task that adds or removes a file under `src/` runs `python3 scripts/arch-check.py --update` and commits `docs/architecture/module-map.json` and `docs/CODEBASE_MAP.md`.
- `src/links/**` imports nothing from `wm`, `pane`, `ui` or `api`.
- No task writes a file at run time. `pane.read` keeps its `hints` output.
- Cargo runs are quiet (`-q`) and run on the build machine.

## Decisions (approved, first choice of the outline)

| # | Point | Choice |
|---|-------|--------|
| B1 | `Tab` | `Tab` / `Shift+Tab` switch between Open and Insert; `Up`/`Down` move the selection |
| B2 | `Shift` | Any uppercase letter in the typed label, or `SHIFT` on a letter, means copy |
| B3 | Hints without a link | Insert in both modes; `Shift`+label copies without inserting |
| B4 | One detector | URL and path hints come from the right-click scanner; `pane.read` unchanged |
| B5 | `Enter` | Acts on the selected hint in the current mode |

## File map

| File | Change |
|------|--------|
| `src/vt/link_hit.rs` | `visible_link_spans`, shared per-line code |
| `src/pane/hints_mode.rs` (new, `#[path]` from `modes.rs`) | `HintsModeState`, `HintsMode`, entry, merge, accept, typed label |
| `src/vt/detect.rs` | `CanvasHint::link` |
| `src/wm/hints.rs` (new, `#[path]` from `link_menu.rs`) | `HintsToggle` / `HintsSet` executor, screen cell of a hint |
| `src/wm/link_menu.rs` | `link_exists_rule`, `LinkMenuOp::CopyFound` |
| `src/action.rs`, `src/action_tests.rs`, `src/colon_command/{parse,parse_links,execute,execute_wm}.rs` | `HintsSet`, `:hints open|insert`, `:link-menu copy <target>` |
| `src/input/hints_keys.rs` (new), `src/input/{mod,modal}.rs` | Hints keys |
| `tests/link_hints.rs` (new), `tests/input_modal_coverage.rs` | Tests; `Tab` expectations per B1 |

---

### Task 1: Screen scan

**Files:** `src/vt/link_hit.rs`

**Produces:** `VtParser::visible_link_spans(&self, exists: &dyn Fn(&PathRef) -> bool) -> Vec<LinkSpan>` in reading order. `link_span_at` and it share one per-line path function.

- [ ] **Step 1: write the tests** (in the `tests` module of `src/vt/link_hit.rs`)

```rust
    #[test]
    fn visible_link_spans_agrees_with_link_span_at_on_every_cell() {
        let mut vt = VtParser::new(12, 40, 100);
        vt.process(
            concat!(
                "see https://example.com/a?b=1 now\r\n",
                "at src/lib.rs:12:7: error\r\n",
                "go https://example.com/a/very/long/path/that/wraps/around ok\r\n",
                "(\"src/wm/mod.rs\") and [docs/a.md]\r\n",
                "main.rs:42 gone/nope.rs done\r\n",
            )
            .as_bytes(),
        );
        let exists = |p: &PathRef| p.raw != "gone/nope.rs";
        let spans = vt.visible_link_spans(&exists);
        let found: Vec<String> = spans
            .iter()
            .map(|s| match &s.target {
                LinkTarget::Url(u) => u.clone(),
                LinkTarget::Path { raw, .. } => raw.clone(),
            })
            .collect();
        assert_eq!(
            found,
            [
                "https://example.com/a?b=1",
                "src/lib.rs",
                "https://example.com/a/very/long/path/that/wraps/around",
                "src/wm/mod.rs",
                "docs/a.md",
                "main.rs",
            ]
        );
        assert!(spans.iter().any(|s| s.end.0 > s.start.0), "one span wraps");
        for row in 0..12u16 {
            for col in 0..40u16 {
                let want = spans.iter().find(|s| s.start <= (row, col) && (row, col) <= s.end);
                assert_eq!(vt.link_span_at(row, col, &exists).as_ref(), want, "({row}, {col})");
            }
        }
    }
```

- [ ] **Step 2: run them, see them fail** (`cargo test -q --lib link_hit`)
- [ ] **Step 3: implement**
- [ ] **Step 4: run them, see them pass**
- [ ] **Step 5: commit** `feat(72.1): scan every link on the visible screen`

### Task 2: Hint list

**Files:** `src/pane/hints_mode.rs`, `src/pane/modes.rs`, `src/vt/detect.rs`

**Produces:** `CanvasHint::link: Option<LinkTarget>`, `HintsModeState::mode: HintsMode` (a `pane` enum: `pane` may not import `config`), `CompositePane::enter_hints_with(spans, mode)`. Link spans are first; IPv4, SHA and path-like tokens that overlap no span follow as plain hints; labels in reading order. A wrapped span's badge covers its first row segment.

- [ ] **Step 1: write the tests** (`src/pane/hints_mode.rs`)

```rust
#[cfg(test)]
mod tests {
    use crate::links::LinkTarget;
    use crate::pane::CompositePane;
    use crate::vt::CanvasHintKind as Kind;

    use super::HintsMode;

    #[test]
    fn link_spans_and_plain_tokens_merge_in_reading_order() {
        let mut pane = CompositePane::new_headless(1, 12, 40);
        pane.process_pty_output(
            b"\r\nmain.rs:42 gone/nope.rs d974c7f 10.0.0.1\r\nsee https://example.com/0123456789/0123456789 end\r\n",
        );
        let spans = pane.vt().visible_link_spans(&|p| p.raw != "gone/nope.rs");
        pane.enter_hints_with(spans, HintsMode::Open);
        let hints = &pane.hints_mode().hints;
        let got: Vec<_> = hints.iter().map(|h| (h.label.as_str(), h.kind, h.text.as_str(), h.link.is_some())).collect();
        assert_eq!(
            got,
            [
                ("a", Kind::Path, "main.rs:42", true),
                ("b", Kind::Path, "gone/nope.rs", false),
                ("c", Kind::GitSha, "d974c7f", false),
                ("d", Kind::IpAddr, "10.0.0.1", false),
                ("e", Kind::Url, "https://example.com/0123456789/0123456789", true),
            ]
        );
        assert_eq!(hints[0].link, Some(LinkTarget::Path { raw: "main.rs".into(), line: Some(42), col: None }));
        // A wrapped link's badge covers its first row segment.
        assert_eq!((hints[4].start_col, hints[4].end_col), (4, 39));
        assert_eq!(pane.hints_mode().mode, HintsMode::Open);
        assert!(pane.hints_mode().active);
    }

    #[test]
    fn old_detector_has_no_link_and_an_empty_screen_does_not_enter() {
        let mut pane = CompositePane::new_headless(1, 6, 40);
        pane.enter_hints_with(Vec::new(), HintsMode::Open);
        assert!(!pane.hints_mode().active);
        pane.process_pty_output(b"https://a.example/x\r\n");
        assert!(pane.vt().detect_visible_hints().iter().all(|h| h.link.is_none()));
    }
}
```

- [ ] **Step 2: run them, see them fail** (`cargo test -q --lib hints_mode`)
- [ ] **Step 3: implement**
- [ ] **Step 4: run them, see them pass**
- [ ] **Step 5: commit** `feat(72.1): hint list from the link scanner`

### Task 3: Entry through the window manager

**Files:** `src/wm/hints.rs`, `src/wm/link_menu.rs`, `src/action.rs`, `src/colon_command/*`, `src/input/mod.rs`

**Produces:** `Action::HintsSet(HintsMode)`, `WindowManager::apply_hints`, `link_exists_rule` (shared with `link_target_here`). Includes the existence-leak security test of outline task 7.

- [ ] **Step 1: write the tests** (`tests/link_hints.rs`)

```rust
//! Hints mode opens links (`LINK-03`): entry and keys through the `WindowManager`, under the link
//! menu's existence rule and write gate. No real program is started: the managers are headless.

use std::path::{Path, PathBuf};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::layout::Rect;

use bilterm::action::Action;
use bilterm::api::{AutomationControlPlane, JsonValue};
use bilterm::colon_command::parse_colon_command;
use bilterm::config::links::HintsDefault;
use bilterm::links::LinkTarget;
use bilterm::wm::WindowManager;

const W: u16 = 200;
const H: u16 = 40;

fn plane(write_gate: bool) -> AutomationControlPlane {
    let mut plane = AutomationControlPlane::new_headless(H, W);
    plane.wm.config_mut().api.allow_config_write = write_gate;
    plane.wm.resize_all(Rect::new(0, 0, W, H)).unwrap();
    plane
}

fn write(dir: &Path, name: &str) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, "1\n2\n3\n").unwrap();
    bilterm::links::path::canonical(&p).unwrap()
}

fn print(wm: &mut WindowManager, text: &str) {
    wm.active_pane_mut().process_pty_output(format!("\r\n\r\n\r\n{text}\r\n").as_bytes());
}

fn colon(wm: &mut WindowManager, cmd: &str) -> Result<(), String> {
    let action = parse_colon_command(cmd).expect("a colon command")?;
    wm.apply(action).map(|_| ()).map_err(|e| e.to_string())
}

fn request(plane: &mut AutomationControlPlane, method: &str, key: &str, value: JsonValue) {
    let line = JsonValue::obj(vec![
        ("jsonrpc", JsonValue::String("2.0".into())),
        ("id", JsonValue::Number(1)),
        ("method", JsonValue::String(method.into())),
        ("params", JsonValue::obj(vec![(key, value)])),
    ])
    .to_json_string();
    let reply = plane.handle_jsonrpc_line(&line);
    assert!(JsonValue::parse(&reply).expect("json").get("error").is_none(), "{reply}");
}

fn rpc(plane: &mut AutomationControlPlane, cmd: &str) {
    request(plane, "wm.command", "command", JsonValue::String(cmd.into()));
}

/// `(text, is a link)` for every hint on the active pane.
fn links(wm: &WindowManager) -> Vec<(String, bool)> {
    wm.active_pane().hints_mode().hints.iter().map(|h| (h.text.clone(), h.link.is_some())).collect()
}

#[test]
fn an_api_caller_without_the_write_gate_cannot_tell_a_missing_path_from_an_existing_one() {
    let dir = tempfile::tempdir().unwrap();
    let file = write(dir.path(), "a.txt").display().to_string();
    let missing = format!("{}/missing.txt", bilterm::links::path::canonical(dir.path()).unwrap().display());
    let screen = format!("{file}\r\n{missing}");

    let mut blind = plane(false);
    print(&mut blind.wm, &screen);
    rpc(&mut blind, ":hints open");
    assert_eq!(links(&blind.wm), [(file.clone(), true), (missing.clone(), true)]);

    for api in [true, false] {
        let mut seeing = plane(api);
        print(&mut seeing.wm, &screen);
        match api {
            true => rpc(&mut seeing, ":hints open"),
            false => colon(&mut seeing.wm, ":hints open").unwrap(),
        }
        assert_eq!(links(&seeing.wm), [(file.clone(), true), (missing.clone(), false)], "api {api}");
    }
}

#[test]
fn entry_reads_the_config_default_and_hints_set_switches_the_mode() {
    for default in [HintsDefault::Open, HintsDefault::Insert] {
        let mut p = plane(false);
        p.wm.config_mut().links.hints_default = default;
        print(&mut p.wm, "https://a.example/x");
        p.wm.apply(Action::HintsToggle).unwrap();
        assert_eq!(p.wm.active_pane().hints_mode().mode, default);
        p.wm.apply(Action::HintsToggle).unwrap();
        assert!(!p.wm.active_pane().hints_mode().active);
    }
    let mut p = plane(false);
    print(&mut p.wm, "https://a.example/x https://b.example/y");
    colon(&mut p.wm, ":hints insert").unwrap();
    assert!(p.wm.active_pane().hints_mode().active);
    assert_eq!(p.wm.active_pane().hints_mode().mode, HintsDefault::Insert);
    p.wm.active_pane_mut().hints_mode_mut().selected = 1;
    colon(&mut p.wm, ":hints open").unwrap();
    let h = p.wm.active_pane().hints_mode();
    assert_eq!((h.active, h.mode, h.selected), (true, HintsDefault::Open, 1));
    assert!(colon(&mut p.wm, ":hints sideways").unwrap_err().contains("Usage: :hints"));
    colon(&mut p.wm, ":hints").unwrap();
    assert!(!p.wm.active_pane().hints_mode().active);
}
```

- [ ] **Step 2: run them, see them fail** (`cargo test -q --test link_hints`)
- [ ] **Step 3: implement**
- [ ] **Step 4: run them, see them pass**
- [ ] **Step 5: commit** `feat(72.1): enter hints through the window manager`

### Task 4: Keys

**Files:** `src/input/hints_keys.rs`, `src/input/{mod,modal}.rs`, `src/wm/{hints,link_menu}.rs`

**Produces:** `LinkMenuOp::CopyFound { target }` (the text of the menu's Copy row, free of the write gate). Includes the write-gate security test of outline task 7: bypass the gate once, see it fail, restore. `tests/input_modal_coverage.rs`: `Tab`/`BackTab` no longer move the selection (B1).

- [ ] **Step 1: write the tests** (appended to `tests/link_hints.rs`, plus `use bilterm::input::handle_wm_key_event;`)

```rust
fn key(wm: &mut WindowManager, code: KeyCode, mods: KeyModifiers) {
    handle_wm_key_event(wm, KeyEvent::new(code, mods)).unwrap();
}

fn press(wm: &mut WindowManager, code: KeyCode) {
    key(wm, code, KeyModifiers::NONE);
}

/// Screen `(column, row)` of the first occurrence of `needle` in the rendered workspace.
fn find(wm: &WindowManager, needle: &str) -> (u16, u16) {
    let mut term = Terminal::new(TestBackend::new(W, H)).unwrap();
    term.draw(|f| f.render_widget(bilterm::ui::WorkspaceWidget::new(wm), f.area())).unwrap();
    let buf = term.backend().buffer();
    for y in 0..H {
        let line: String = (0..W).map(|x| buf[(x, y)].symbol().to_string()).collect();
        if let Some(byte) = line.find(needle) {
            return (line[..byte].chars().count() as u16, y);
        }
    }
    panic!("{needle:?} is not on screen");
}

const URL: &str = "https://a.example/x";

/// A person's workspace showing `path:3`, a URL and a git SHA (labels `a`, `b`, `c`).
fn screen() -> (AutomationControlPlane, String, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let file = write(dir.path(), "a.txt").display().to_string();
    let mut p = plane(false);
    print(&mut p.wm, &format!("{file}:3\r\n{URL}\r\nd974c7f"));
    (p, file, dir)
}

fn prompt(wm: &WindowManager) -> String {
    wm.active_pane().prompt().text()
}

#[test]
fn a_label_in_open_mode_opens_the_link_menu_at_the_hint() {
    for (label, needle) in [('a', None), ('b', Some(URL))] {
        let (mut p, file, _dir) = screen();
        let at = find(&p.wm, needle.unwrap_or(&file));
        colon(&mut p.wm, ":hints").unwrap();
        press(&mut p.wm, KeyCode::Char(label));
        assert!(!p.wm.active_pane().hints_mode().active);
        let menu = p.wm.link_menu().expect("menu");
        let want = match needle {
            None => LinkTarget::Path { raw: file.clone(), line: Some(3), col: None },
            Some(u) => LinkTarget::Url(u.to_string()),
        };
        assert_eq!(menu.target, want);
        assert_eq!(menu.anchor, Some(at));
        assert!(prompt(&p.wm).is_empty());
    }
}

#[test]
fn enter_opens_the_selected_hint_and_up_down_move() {
    let (mut p, _file, _dir) = screen();
    colon(&mut p.wm, ":hints").unwrap();
    press(&mut p.wm, KeyCode::Down);
    press(&mut p.wm, KeyCode::Down);
    press(&mut p.wm, KeyCode::Up);
    assert_eq!(p.wm.active_pane().hints_mode().selected, 1);
    press(&mut p.wm, KeyCode::Enter);
    assert_eq!(p.wm.link_menu().expect("menu").target, LinkTarget::Url(URL.into()));
}

#[test]
fn shift_however_the_terminal_reports_it_copies_and_opens_nothing() {
    for (ch, mods) in [('A', KeyModifiers::NONE), ('A', KeyModifiers::SHIFT), ('a', KeyModifiers::SHIFT)] {
        let (mut p, file, _dir) = screen();
        colon(&mut p.wm, ":hints").unwrap();
        key(&mut p.wm, KeyCode::Char(ch), mods);
        assert!(!p.wm.active_pane().hints_mode().active, "{ch} {mods:?}");
        assert!(p.wm.link_menu().is_none(), "{ch} {mods:?}");
        assert_eq!(p.wm.active_pane().prompt().yank_buffer, file, "{ch} {mods:?}");
        assert!(prompt(&p.wm).is_empty());
    }
}

#[test]
fn insert_mode_inserts_and_yanks_the_shown_text() {
    let (mut p, file, _dir) = screen();
    colon(&mut p.wm, ":hints insert").unwrap();
    press(&mut p.wm, KeyCode::Char('a'));
    assert!(p.wm.link_menu().is_none());
    assert_eq!(prompt(&p.wm), format!("{file}:3"));
    assert_eq!(p.wm.active_pane().prompt().yank_buffer, format!("{file}:3"));
}

#[test]
fn tab_and_backtab_flip_the_mode() {
    let (mut p, _file, _dir) = screen();
    colon(&mut p.wm, ":hints").unwrap();
    for (code, want) in [(KeyCode::Tab, HintsDefault::Insert), (KeyCode::BackTab, HintsDefault::Open), (KeyCode::Tab, HintsDefault::Insert)] {
        press(&mut p.wm, code);
        let h = p.wm.active_pane().hints_mode();
        assert_eq!((h.active, h.mode, h.selected), (true, want, 0));
    }
    press(&mut p.wm, KeyCode::Char('b'));
    assert_eq!(prompt(&p.wm), URL);
    assert!(p.wm.link_menu().is_none());
}

#[test]
fn a_hint_without_a_link_inserts_in_open_mode_and_is_only_yanked_with_shift() {
    for (ch, inserted) in [('c', "d974c7f"), ('C', "")] {
        let (mut p, _file, _dir) = screen();
        colon(&mut p.wm, ":hints").unwrap();
        press(&mut p.wm, KeyCode::Char(ch));
        assert!(!p.wm.active_pane().hints_mode().active);
        assert!(p.wm.link_menu().is_none());
        assert_eq!(prompt(&p.wm), inserted);
        assert_eq!(p.wm.active_pane().prompt().yank_buffer, "d974c7f");
    }
}

#[test]
fn an_api_caller_without_the_write_gate_cannot_open_the_menu_with_a_label() {
    let (mut p, _file, _dir) = screen();
    rpc(&mut p, ":hints open");
    assert!(p.wm.active_pane().hints_mode().active);
    request(&mut p, "pane.send_keys", "keys", JsonValue::Array(vec![JsonValue::String("a".into())]));
    assert!(p.wm.link_menu().is_none());
    let status = p.wm.active_pane().status_message().unwrap_or_default();
    assert!(status.contains("allow_config_write"), "{status}");
}
```

- [ ] **Step 2: run them, see them fail** (`cargo test -q --test link_hints`)
- [ ] **Step 3: implement**
- [ ] **Step 4: run them, see them pass**
- [ ] **Step 5: commit** `feat(72.1): hint labels open, copy or insert`

## Remaining tasks (outline 5 to 8, planned separately)

5. Badge colours per B3 and the status line (mode, keys, `COPY`).
6. Surfaces: completion, palette, help catalog, `bilterm ctl`; close the PR 1 uniformity exception.
7. Remaining security checks (the two tests above are in tasks 3 and 4).
8. User guide 6 and 18, `docs/API.md`, `CHANGELOG.md`, codebase map.
