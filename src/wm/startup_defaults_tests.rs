use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};

use crate::app::App;
use crate::config::BiltermConfig;
use crate::pane::PromptMode;
use crate::wm::{SplitDirection, WindowManager};

fn app(cfg: BiltermConfig) -> App {
    let mut wm = WindowManager::new_headless(24, 80);
    wm.apply_config(cfg);
    App { wm, should_quit: false, last_viewport: ratatui::layout::Rect::new(0, 0, 80, 24), needs_redraw: false }
}

fn press(app: &mut App, code: KeyCode, mods: KeyModifiers) {
    app.handle_crossterm_event(Event::Key(KeyEvent::new(code, mods))).unwrap();
}

#[test]
fn defaults_are_the_shell_prompt_and_an_open_drawer() {
    let mut app = app(BiltermConfig::default());
    app.wm.apply_startup_ui_defaults();
    assert_eq!(app.wm.active_pane().prompt_mode(), PromptMode::RegularTerminal);
    assert!(app.wm.drawer_is_open() && !app.wm.drawer().focused);
    app.wm.split_focused(SplitDirection::Vertical).unwrap();
    assert_eq!(app.wm.active_pane().prompt_mode(), PromptMode::RegularTerminal);
}

#[test]
fn config_file_overrides_both_defaults() {
    let cfg = BiltermConfig::from_toml_str("default_prompt_mode = \"float\"\n[drawer]\nopen = false\n").unwrap();
    let mut app = app(cfg);
    app.wm.apply_startup_ui_defaults();
    assert_eq!(app.wm.active_pane().prompt_mode(), PromptMode::Floating);
    assert!(!app.wm.drawer_is_open());
    let auto_hide = BiltermConfig::from_toml_str("[drawer]\nvisibility = \"auto-hide\"\n").unwrap();
    assert!(!auto_hide.drawer_opens_at_start());
}

#[test]
fn quit_gestures_ask_and_default_to_no() {
    let ctrl_q = (KeyCode::Char('q'), KeyModifiers::CONTROL);
    let cmd_q = (KeyCode::Char('q'), KeyModifiers::SUPER);
    let mut app = app(BiltermConfig::default());
    for (code, mods) in [ctrl_q, cmd_q] {
        press(&mut app, code, mods);
        press(&mut app, code, mods);
        assert!(app.wm.quit_confirm().is_some_and(|c| !c.yes) && !app.should_quit);
        press(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        assert!(app.wm.quit_confirm().is_none() && !app.should_quit);
    }
    app.request_quit_from_user();
    app.request_quit_from_user();
    assert!(app.wm.quit_confirm().is_some() && !app.should_quit);
    press(&mut app, KeyCode::Char('y'), KeyModifiers::NONE);
    assert!(app.should_quit);
}

#[test]
fn colon_quit_and_detach_ask_but_automation_does_not() {
    let mut app = app(BiltermConfig::default());
    for command in [":quit", ":quit --end", ":detach"] {
        app.wm.active_pane_mut().prompt_mut().insert_str(command);
        press(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        assert!(app.wm.quit_confirm().is_some() && !app.should_quit, "{command}");
        press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
    }
    assert!(app.wm.apply(crate::action::Action::QuitEnd).unwrap() == crate::input::AppAction::Quit);
    assert!(app.wm.quit_confirm().is_none());
}

#[test]
fn confirmation_can_be_turned_off() {
    let mut app = app(BiltermConfig::from_toml_str("confirm_quit = false\n").unwrap());
    press(&mut app, KeyCode::Char('q'), KeyModifiers::SUPER);
    assert!(app.should_quit && app.wm.quit_confirm().is_none());
}
