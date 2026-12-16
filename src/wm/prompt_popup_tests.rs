use std::path::Path;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use super::*;
use crate::action::Action;
use crate::config::keys::{KeyProfileName, KeysConfig};
use crate::input::keyenv::KeyEnv;
use crate::input::keyprofile::KeyProfile;
use crate::input::{handle_wm_key_event, handle_wm_mouse_event, handle_wm_paste_event};

const TOGGLE: Action = Action::PromptPopup(PromptPopupOp::Toggle);

fn workspace(dir: &Path) -> WindowManager {
    let mut wm = WindowManager::new_headless(24, 80);
    wm.config_mut().session_dir = Some(dir.join("sessions").to_string_lossy().into_owned());
    wm
}

fn press(wm: &mut WindowManager, code: KeyCode, mods: KeyModifiers) {
    handle_wm_key_event(wm, KeyEvent::new(code, mods)).unwrap();
}

fn plain(wm: &mut WindowManager, code: KeyCode) {
    press(wm, code, KeyModifiers::NONE);
}

fn hotkey(wm: &mut WindowManager) {
    press(wm, KeyCode::Char(' '), KeyModifiers::CONTROL | KeyModifiers::ALT);
}

fn type_text(wm: &mut WindowManager, text: &str) {
    for c in text.chars() {
        plain(wm, if c == '\n' { KeyCode::Enter } else { KeyCode::Char(c) });
    }
}

/// A pane whose program reads keys itself (an agent TUI), with or without bracketed paste.
fn raw_pane(wm: &mut WindowManager, id: usize, bracketed: bool) {
    let pane = wm.pane_mut(id).unwrap();
    pane.prompt_mut().manual_raw_override = true;
    if bracketed {
        pane.process_pty_output(b"\x1b[?2004h");
    }
}

fn written(wm: &WindowManager, id: usize) -> Vec<u8> {
    wm.pane(id).unwrap().last_pty_write().to_vec()
}

fn screen(wm: &WindowManager) -> String {
    wm.host_view().compose(80, 24).cells.iter().map(|c| c.symbol()).collect()
}

#[test]
fn hotkey_and_leader_toggle_and_hiding_keeps_the_text() {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = workspace(dir.path());
    raw_pane(&mut wm, 1, true);
    hotkey(&mut wm);
    assert!(wm.is_prompt_popup_visible());
    type_text(&mut wm, "hello\nworld");
    assert_eq!(wm.prompt_popup_text(), "hello\nworld");
    let shown = screen(&wm);
    assert!(shown.contains("PROMPT -> #1") && shown.contains("world"), "{shown}");
    hotkey(&mut wm);
    assert!(!wm.is_prompt_popup_visible());
    // Leader chord: Ctrl+X End both ways.
    for visible in [true, false, true] {
        press(&mut wm, KeyCode::Char('x'), KeyModifiers::CONTROL);
        plain(&mut wm, KeyCode::End);
        assert_eq!(wm.is_prompt_popup_visible(), visible);
    }
    plain(&mut wm, KeyCode::Esc);
    assert!(!wm.is_prompt_popup_visible());
    assert_eq!(wm.prompt_popup_text(), "hello\nworld");
    assert!(written(&wm, 1).is_empty(), "no key reached the pane");
}

#[test]
fn draft_survives_a_restart_privately() {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = workspace(dir.path());
    hotkey(&mut wm);
    type_text(&mut wm, "keep me");
    drop(wm);
    let file = dir.path().join("prompt").join("draft.md");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "keep me");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    }
    let mut wm = workspace(dir.path());
    hotkey(&mut wm);
    assert_eq!(wm.prompt_popup_text(), "keep me");
}

#[test]
fn send_is_one_bracketed_paste_into_the_opening_pane_without_enter() {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = workspace(dir.path());
    raw_pane(&mut wm, 1, true);
    hotkey(&mut wm);
    type_text(&mut wm, "one\ntwo\n");
    // Focus moves while the popup is open: the target must not follow it.
    let other = wm.split_focused_with(crate::wm::split_tree::SplitDirection::Vertical, None, true).unwrap();
    raw_pane(&mut wm, other, true);
    press(&mut wm, KeyCode::Char('s'), KeyModifiers::CONTROL);
    assert_eq!(written(&wm, 1), b"\x1b[200~one\ntwo\x1b[201~");
    assert!(written(&wm, other).is_empty());
    assert!(!wm.is_prompt_popup_visible());
    assert_eq!(wm.prompt_popup_text(), "");
    let history = std::fs::read_to_string(dir.path().join("prompt").join("history.jsonl")).unwrap();
    assert_eq!(history.lines().count(), 1, "{history}");
}

#[test]
fn alt_enter_pastes_and_submits() {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = workspace(dir.path());
    raw_pane(&mut wm, 1, true);
    hotkey(&mut wm);
    type_text(&mut wm, "a\nb");
    press(&mut wm, KeyCode::Enter, KeyModifiers::ALT);
    assert_eq!(written(&wm, 1), b"\x1b[200~a\nb\x1b[201~\r");
    assert!(!wm.is_prompt_popup_visible());
}

#[test]
fn multi_line_text_never_reaches_a_pane_without_bracketed_paste() {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = workspace(dir.path());
    raw_pane(&mut wm, 1, false);
    for op in [PromptPopupOp::Send, PromptPopupOp::Submit] {
        wm.apply(Action::PromptPopup(PromptPopupOp::Open)).unwrap();
        if wm.prompt_popup_text().is_empty() {
            type_text(&mut wm, "rm a\nrm b");
        }
        wm.apply(Action::PromptPopup(op)).unwrap();
        assert!(written(&wm, 1).is_empty(), "{op:?}");
        assert!(wm.is_prompt_popup_visible());
        assert_eq!(wm.prompt_popup_text(), "rm a\nrm b");
        assert!(screen(&wm).contains("no bracketed paste"));
    }
    // The floating prompt of a shell pane without it refuses to submit, but takes the text.
    wm.pane_mut(1).unwrap().prompt_mut().manual_raw_override = false;
    wm.apply(Action::PromptPopup(PromptPopupOp::Submit)).unwrap();
    assert!(written(&wm, 1).is_empty());
    wm.apply(Action::PromptPopup(PromptPopupOp::Send)).unwrap();
    assert!(written(&wm, 1).is_empty());
    assert_eq!(wm.pane(1).unwrap().prompt().text(), "rm a\nrm b");
}

#[test]
fn single_line_to_a_plain_pane_has_no_enter_until_submit() {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = workspace(dir.path());
    raw_pane(&mut wm, 1, false);
    wm.apply(Action::PromptPopup(PromptPopupOp::Open)).unwrap();
    type_text(&mut wm, "ls\n\n");
    wm.apply(Action::PromptPopup(PromptPopupOp::Send)).unwrap();
    assert_eq!(written(&wm, 1), b"ls");
}

#[test]
fn closed_target_keeps_the_draft_and_writes_nowhere() {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = workspace(dir.path());
    raw_pane(&mut wm, 1, true);
    let other = wm.split_focused_with(crate::wm::split_tree::SplitDirection::Vertical, None, true).unwrap();
    raw_pane(&mut wm, other, true);
    hotkey(&mut wm);
    type_text(&mut wm, "precious");
    assert!(wm.remove_pane(other));
    press(&mut wm, KeyCode::Char('s'), KeyModifiers::CONTROL);
    assert!(written(&wm, 1).is_empty());
    assert!(wm.is_prompt_popup_visible());
    assert_eq!(wm.prompt_popup_text(), "precious");
    let shown = screen(&wm);
    assert!(shown.contains("target pane closed") && shown.contains("draft"), "{shown}");
    // Reopening over another pane retargets.
    hotkey(&mut wm);
    hotkey(&mut wm);
    press(&mut wm, KeyCode::Char('s'), KeyModifiers::CONTROL);
    assert_eq!(written(&wm, 1), b"\x1b[200~precious\x1b[201~");
}

#[test]
fn history_is_browsable_reusable_and_forgettable() {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = workspace(dir.path());
    raw_pane(&mut wm, 1, true);
    for text in ["first \"quoted\"\nünï", "second"] {
        hotkey(&mut wm);
        type_text(&mut wm, text);
        press(&mut wm, KeyCode::Char('s'), KeyModifiers::CONTROL);
    }
    hotkey(&mut wm);
    type_text(&mut wm, "unsent");
    press(&mut wm, KeyCode::Char('r'), KeyModifiers::CONTROL);
    assert_eq!(wm.prompt_popup_history().unwrap().entries, ["second", "first \"quoted\"\nünï"]);
    assert!(screen(&wm).contains("[2L] first"));
    plain(&mut wm, KeyCode::Down);
    plain(&mut wm, KeyCode::Enter);
    assert_eq!(wm.prompt_popup_text(), "first \"quoted\"\nünï");
    press(&mut wm, KeyCode::Char('z'), KeyModifiers::CONTROL);
    assert_eq!(wm.prompt_popup_text(), "unsent", "undo restores the draft");
    press(&mut wm, KeyCode::Char('r'), KeyModifiers::CONTROL);
    plain(&mut wm, KeyCode::Delete);
    assert_eq!(wm.prompt_popup_history().unwrap().entries, ["first \"quoted\"\nünï"]);
    plain(&mut wm, KeyCode::Esc);
    assert!(wm.prompt_popup_history().is_none() && wm.is_prompt_popup_visible());
    wm.apply(Action::PromptPopup(PromptPopupOp::ClearHistory)).unwrap();
    assert_eq!(std::fs::read_to_string(dir.path().join("prompt").join("history.jsonl")).unwrap(), "");
}

#[test]
fn paste_and_mouse_stay_in_the_popup() {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = workspace(dir.path());
    raw_pane(&mut wm, 1, true);
    hotkey(&mut wm);
    handle_wm_paste_event(&mut wm, "pasted\r\nte\0\x1bxt").unwrap();
    assert_eq!(wm.prompt_popup_text(), "pasted\ntext");
    let click = MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column: 0, row: 3, modifiers: KeyModifiers::NONE };
    handle_wm_mouse_event(&mut wm, click, Rect::new(0, 0, 80, 24)).unwrap();
    assert!(wm.is_prompt_popup_visible());
    assert!(written(&wm, 1).is_empty());
}

#[test]
fn attached_client_events_drive_the_popup() {
    use crate::attach::compose::{ClientEvent, KeyKind, MOD_ALT, MOD_CTRL};
    let dir = tempfile::tempdir().unwrap();
    let mut wm = workspace(dir.path());
    raw_pane(&mut wm, 1, true);
    let area = Rect::new(0, 0, 80, 24);
    let key = |wm: &mut WindowManager, code: &str, mods: u8| {
        let ev = ClientEvent::Key { code: code.into(), mods, kind: KeyKind::Press, text: None };
        crate::input::client_event::dispatch_client_event(wm, &ev, area);
    };
    key(&mut wm, " ", MOD_CTRL | MOD_ALT);
    key(&mut wm, "h", 0);
    key(&mut wm, "i", 0);
    key(&mut wm, "enter", MOD_ALT);
    assert_eq!(written(&wm, 1), b"\x1b[200~hi\x1b[201~\r");
}

#[test]
fn colon_forms_round_trip_and_the_api_is_gated() {
    use PromptPopupOp as Op;
    for op in [Op::Toggle, Op::Open, Op::Hide, Op::Send, Op::Submit, Op::History, Op::Recall(2), Op::Forget(3), Op::ClearHistory] {
        let parsed = crate::colon_command::parse_colon_command(&op.colon_form());
        assert_eq!(parsed, Some(Ok(Action::PromptPopup(op))), "{op:?}");
    }
    assert!(crate::colon_command::parse_colon_command(":compose recall 0").unwrap().is_err());
    let dir = tempfile::tempdir().unwrap();
    let mut wm = workspace(dir.path());
    raw_pane(&mut wm, 1, true);
    wm.apply(Action::PromptPopup(Op::Open)).unwrap();
    type_text(&mut wm, "secret");
    let denied = wm.apply_automation(Action::PromptPopup(Op::Send), Some(dir.path()));
    assert!(denied.is_err(), "{denied:?}");
    assert!(written(&wm, 1).is_empty());
}

#[test]
fn default_hotkeys_are_free_in_every_key_profile() {
    let chord = KeyEvent::new(KeyCode::Char(' '), KeyModifiers::CONTROL | KeyModifiers::ALT);
    let end = KeyEvent::new(KeyCode::End, KeyModifiers::NONE);
    for profile in [KeyProfileName::Legacy, KeyProfileName::Linux, KeyProfileName::Mac, KeyProfileName::Windows, KeyProfileName::Portable] {
        let km = KeyProfile::resolve(&KeysConfig { profile, ..KeysConfig::default() }, &KeyEnv::headless());
        assert_eq!(km.leader_action(end), Some(TOGGLE), "{profile:?}");
        // `portable` has no Alt chords at all; the leader is its path.
        let expected = (profile != KeyProfileName::Portable).then_some(TOGGLE);
        assert_eq!(km.global_action(chord, false), expected, "{profile:?}");
        assert!(km.unexpected_duplicates().is_empty(), "{profile:?}");
    }
    let bound = crate::input::keymap::DEFAULT_GLOBAL_BINDINGS.iter().filter(|(m, c, _)| *c == chord.code && *m == chord.modifiers);
    assert_eq!(bound.count(), 1);
    assert_eq!(crate::input::keymap::DEFAULT_LEADER_BINDINGS.iter().filter(|(c, _)| *c == end.code).count(), 1);
}

#[test]
fn a_user_binding_can_replace_the_hotkey() {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = workspace(dir.path());
    wm.config_mut().keys.bind.insert("Ctrl+Alt+I".into(), ":compose".into());
    for visible in [true, false] {
        press(&mut wm, KeyCode::Char('i'), KeyModifiers::CONTROL | KeyModifiers::ALT);
        assert_eq!(wm.is_prompt_popup_visible(), visible);
    }
}

#[test]
fn palette_and_menu_open_it_and_the_quick_terminal_is_a_target() {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = workspace(dir.path());
    raw_pane(&mut wm, 1, true);
    wm.open_palette_with_query(":compose");
    plain(&mut wm, KeyCode::Enter);
    assert!(wm.is_prompt_popup_visible(), "palette");
    plain(&mut wm, KeyCode::Esc);
    let category = crate::ui::menu_model::MENUBAR_CATEGORIES.iter().position(|m| m.title == "View").unwrap();
    let item = crate::ui::menu_model::MENUBAR_CATEGORIES[category].items.iter().position(|i| i.command == ":compose").unwrap();
    wm.set_menubar_open_category(Some(category));
    *wm.modal_mut() = Modal::Menubar { category, item };
    plain(&mut wm, KeyCode::Enter);
    assert!(wm.is_prompt_popup_visible(), "menu");
    plain(&mut wm, KeyCode::Esc);
    wm.toggle_quick_terminal();
    let quick = &mut wm.quick_terminal_mut().pane;
    quick.prompt_mut().manual_raw_override = true;
    quick.process_pty_output(b"\x1b[?2004h");
    hotkey(&mut wm);
    assert!(screen(&wm).contains("PROMPT -> quick terminal"));
    type_text(&mut wm, "q");
    press(&mut wm, KeyCode::Char('s'), KeyModifiers::CONTROL);
    assert_eq!(wm.quick_terminal().pane.last_pty_write(), b"\x1b[200~q\x1b[201~");
    assert!(written(&wm, 1).is_empty());
}
