//! Session carousel (`:session next|prev [all]`, `Ctrl+F6` / `Ctrl+Shift+F6`): walks the drawer's
//! WORKSPACES order and switches with the same action `:session switch <name>` runs.

mod common;

use bilterm::api::{AutomationControlPlane, JsonValue};
use bilterm::colon_command::parse_colon_command;
use bilterm::config::BiltermConfig;
use bilterm::input::handle_wm_key_event;
use bilterm::ui::RawFkeyMode;
use bilterm::wm::WindowManager;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

const CTRL: KeyModifiers = KeyModifiers::CONTROL;
const CTRL_SHIFT: KeyModifiers = KeyModifiers::CONTROL.union(KeyModifiers::SHIFT);

fn run(wm: &mut WindowManager, cmd: &str) {
    let action = parse_colon_command(cmd)
        .unwrap_or_else(|| panic!("not a colon command: {cmd}"))
        .unwrap_or_else(|e| panic!("parse error for {cmd}: {e}"));
    wm.apply(action).unwrap();
}

fn press(wm: &mut WindowManager, code: KeyCode, mods: KeyModifiers) {
    handle_wm_key_event(wm, KeyEvent::new(code, mods)).unwrap();
}

fn active(wm: &WindowManager) -> String {
    wm.config().history_session.clone()
}

fn status(wm: &WindowManager) -> String {
    wm.active_pane().status_message().unwrap_or_default().to_string()
}

fn use_dir(wm: &mut WindowManager, dir: &tempfile::TempDir) {
    wm.config_mut().session_dir = Some(dir.path().to_str().unwrap().to_string());
}

/// Running sessions `alpha` (active), `beta`, `gamma`, in that drawer order.
fn three() -> (WindowManager, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = WindowManager::new_headless(30, 100);
    use_dir(&mut wm, &dir);
    wm.config_mut().history_session = "alpha".to_string();
    run(&mut wm, ":session new beta");
    run(&mut wm, ":session new gamma");
    run(&mut wm, ":session switch alpha");
    assert_eq!(wm.ordered_sessions_with_active(), ["alpha", "beta", "gamma"]);
    (wm, dir)
}

/// [`three`] plus a saved session `zed` that is not running (last in the order).
fn three_and_saved() -> (WindowManager, tempfile::TempDir) {
    let (wm, dir) = three();
    wm.save_session("zed").unwrap();
    assert_eq!(wm.ordered_sessions_with_active(), ["alpha", "beta", "gamma", "zed"]);
    (wm, dir)
}

#[test]
fn next_wraps_forward() {
    let _home = common::sandbox_user_dirs();
    let (mut wm, _dir) = three();
    for want in ["beta", "gamma", "alpha"] {
        run(&mut wm, ":session next");
        assert_eq!(active(&wm), want);
    }
}

#[test]
fn prev_wraps_backward() {
    let _home = common::sandbox_user_dirs();
    let (mut wm, _dir) = three();
    for (cmd, want) in [(":session prev", "gamma"), (":session previous", "beta"), (":session prev", "alpha")] {
        run(&mut wm, cmd);
        assert_eq!(active(&wm), want);
    }
}

#[test]
fn status_line_says_position_and_name() {
    let _home = common::sandbox_user_dirs();
    let (mut wm, _dir) = three();
    run(&mut wm, ":session next");
    assert_eq!(status(&wm), "session 2/3: beta");
}

#[test]
fn saved_session_that_is_not_running_is_skipped_unless_all() {
    let _home = common::sandbox_user_dirs();
    let (mut wm, _dir) = three_and_saved();
    run(&mut wm, ":session prev");
    assert_eq!(active(&wm), "gamma");
    run(&mut wm, ":session next");
    assert_eq!(active(&wm), "alpha");
    run(&mut wm, ":session prev all");
    assert_eq!(active(&wm), "zed");
    // Started exactly as `:session switch` does, so it now counts as running.
    run(&mut wm, ":session next");
    assert_eq!(active(&wm), "alpha");
    run(&mut wm, ":session prev");
    assert_eq!(active(&wm), "zed");
}

#[test]
fn next_all_walks_into_a_saved_session() {
    let _home = common::sandbox_user_dirs();
    let (mut wm, _dir) = three_and_saved();
    run(&mut wm, ":session switch gamma");
    run(&mut wm, ":session next all");
    assert_eq!(active(&wm), "zed");
    assert_eq!(status(&wm), "session 4/4: zed");
}

#[test]
fn a_single_session_stays_and_says_so() {
    let _home = common::sandbox_user_dirs();
    let dir = tempfile::tempdir().unwrap();
    let mut wm = WindowManager::new_headless(30, 100);
    use_dir(&mut wm, &dir);
    wm.config_mut().history_session = "alpha".to_string();
    for cmd in [":session next", ":session prev all"] {
        run(&mut wm, cmd);
        assert_eq!(active(&wm), "alpha");
        assert_eq!(status(&wm), "No other session to switch to");
    }
    wm.save_session("zed").unwrap();
    run(&mut wm, ":session next");
    assert_eq!(active(&wm), "alpha");
    assert_eq!(status(&wm), "No other running session (1 not running: :session next all)");
}

#[test]
fn a_failed_switch_keeps_the_current_session() {
    let _home = common::sandbox_user_dirs();
    let (mut wm, dir) = three();
    std::fs::write(dir.path().join("zed.toml"), "not = [valid").unwrap();
    run(&mut wm, ":session prev all");
    assert_eq!(active(&wm), "alpha");
    assert!(status(&wm).starts_with("Session switch error"), "{}", status(&wm));
}

#[test]
fn colon_forms_round_trip() {
    for cmd in [":session next", ":session next all", ":session prev", ":session prev all"] {
        let action = parse_colon_command(cmd).unwrap().unwrap();
        assert_eq!(action.colon_form_or_summary(), cmd);
    }
    assert_eq!(parse_colon_command(":session previous all"), parse_colon_command(":session prev all"));
    assert!(parse_colon_command(":session next bogus").unwrap().is_err());
}

fn end_state(wm: &WindowManager, dir: &tempfile::TempDir) -> (String, Vec<usize>, Vec<String>, Vec<String>, String) {
    let mut files: Vec<String> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    files.sort();
    let order = wm.ordered_sessions_with_active();
    (active(wm), wm.panes().keys().copied().collect(), order, files, format!("{:?}", wm.layout_mode()))
}

#[test]
fn next_equals_the_named_switch() {
    let _home = common::sandbox_user_dirs();
    for (cycle, named) in [
        (":session next", ":session switch beta"),
        (":session prev", ":session switch gamma"),
        (":session prev all", ":session switch zed"),
    ] {
        let (mut a, dir_a) = three_and_saved();
        let (mut b, dir_b) = three_and_saved();
        run(&mut a, cycle);
        run(&mut b, named);
        assert_eq!(end_state(&a, &dir_a), end_state(&b, &dir_b), "{cycle} vs {named}");
    }
}

#[test]
fn script_recording_keeps_the_relative_command_only() {
    let _home = common::sandbox_user_dirs();
    let (mut wm, _dir) = three();
    wm.script_studio_mut().lines.clear();
    wm.script_studio_mut().recording = true;
    run(&mut wm, ":session next");
    assert_eq!(wm.script_studio().lines, [":session next"]);
    assert!(wm.script_studio().recording);
}

#[test]
fn ctrl_f6_and_ctrl_shift_f6_walk_the_sessions() {
    let _home = common::sandbox_user_dirs();
    let (mut wm, _dir) = three();
    press(&mut wm, KeyCode::F(6), CTRL);
    assert_eq!(active(&wm), "beta");
    press(&mut wm, KeyCode::F(6), CTRL_SHIFT);
    assert_eq!(active(&wm), "alpha");
    press(&mut wm, KeyCode::F(6), CTRL_SHIFT);
    assert_eq!(active(&wm), "gamma");
}

#[test]
fn shift_f6_still_reaches_the_program_as_f6() {
    let _home = common::sandbox_user_dirs();
    let (mut wm, _dir) = three();
    press(&mut wm, KeyCode::F(6), KeyModifiers::SHIFT);
    assert_eq!(active(&wm), "alpha");
    assert_eq!(wm.active_pane().last_pty_write(), b"\x1b[17~");
}

#[derive(Clone, Copy, Debug)]
enum Screen {
    Prompt,
    Raw,
    Alternate,
}

/// Two windows in the active session so `F6` has something to move, one other running session.
fn probe(mode: RawFkeyMode, screen: Screen, overlay: Option<&str>) -> (WindowManager, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = WindowManager::new_headless(30, 100);
    use_dir(&mut wm, &dir);
    wm.config_mut().history_session = "alpha".to_string();
    run(&mut wm, ":session new beta");
    run(&mut wm, ":session switch alpha");
    run(&mut wm, ":split v");
    wm.config_mut().raw_fkeys = mode;
    match screen {
        Screen::Prompt => {}
        Screen::Raw => run(&mut wm, ":raw"),
        Screen::Alternate => {
            wm.active_pane_mut().process_pty_output(b"\x1b[?1049h");
        }
    }
    if let Some(cmd) = overlay {
        run(&mut wm, cmd);
    }
    (wm, dir)
}

#[test]
fn ctrl_f6_follows_the_same_rule_as_f6() {
    let _home = common::sandbox_user_dirs();
    let overlays = [None, Some(":help"), Some(":sessions map toggle"), Some(":traffic"), Some(":drawer focus"), Some(":palette")];
    let (mut taken, mut passed) = (0, 0);
    for mode in [RawFkeyMode::Auto, RawFkeyMode::App, RawFkeyMode::Bilterm] {
        for screen in [Screen::Prompt, Screen::Raw, Screen::Alternate] {
            for overlay in overlays {
                let ctx = format!("{mode:?} {screen:?} {overlay:?}");
                let (mut f6, _d1) = probe(mode, screen, overlay);
                let before = f6.active_pane_id();
                press(&mut f6, KeyCode::F(6), KeyModifiers::NONE);
                let wm_took_f6 = f6.active_pane_id() != before;
                for mods in [CTRL, CTRL_SHIFT] {
                    let (mut wm, _d2) = probe(mode, screen, overlay);
                    press(&mut wm, KeyCode::F(6), mods);
                    assert_eq!(active(&wm) == "beta", wm_took_f6, "{ctx} {mods:?}");
                }
                if wm_took_f6 { taken += 1 } else { passed += 1 }
            }
        }
    }
    assert!(taken > 0 && passed > 0, "both rules exercised: {taken} taken, {passed} passed");
}

#[test]
fn a_user_binding_reaches_the_cycle_on_terminals_without_ctrl_f6() {
    let _home = common::sandbox_user_dirs();
    let cfg = BiltermConfig::from_toml_str("[keys.bind]\n\"Alt+=\" = \":session next\"\n\"Alt+-\" = \":session prev\"\n").unwrap();
    for (c, want) in [('=', "beta"), ('-', "gamma")] {
        let (mut wm, _dir) = three();
        let before = active(&wm);
        press(&mut wm, KeyCode::Char(c), KeyModifiers::ALT);
        assert_eq!(active(&wm), before, "Alt+{c} is free by default");
        wm.config_mut().keys.bind = cfg.keys.bind.clone();
        press(&mut wm, KeyCode::Char(c), KeyModifiers::ALT);
        assert_eq!(active(&wm), want);
    }
}

#[test]
fn wm_command_walks_the_sessions() {
    let _home = common::sandbox_user_dirs();
    let dir = tempfile::tempdir().unwrap();
    let mut cp = AutomationControlPlane::new_headless(24, 80);
    use_dir(&mut cp.wm, &dir);
    cp.wm.config_mut().history_session = "alpha".to_string();
    run(&mut cp.wm, ":session new beta");
    run(&mut cp.wm, ":session switch alpha");
    let params = JsonValue::obj([("command", JsonValue::String(":session next".into()))]);
    cp.dispatch_method("wm.command", &params).unwrap();
    assert_eq!(active(&cp.wm), "beta");
    assert_eq!(status(&cp.wm), "session 2/2: beta");
}

/// A workspace started under a raw name (`-s my.proj`) plus the running session `other` (active).
fn raw_named(name: &str) -> (WindowManager, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = WindowManager::new_headless(30, 100);
    use_dir(&mut wm, &dir);
    wm.config_mut().history_session = name.to_string();
    run(&mut wm, ":session new other");
    (wm, dir)
}

#[test]
fn a_running_session_with_a_dot_in_its_name_is_visited_both_ways() {
    let _home = common::sandbox_user_dirs();
    for cmd in [":session next", ":session prev", ":session next all", ":session prev all"] {
        let (mut wm, _dir) = raw_named("my.proj");
        let home_pane = wm.ordered_sessions_with_active();
        run(&mut wm, cmd);
        assert_eq!(active(&wm), "my.proj", "{cmd}: {home_pane:?} {}", status(&wm));
        assert!(status(&wm).ends_with(": my.proj"), "{}", status(&wm));
        // And away from it again.
        run(&mut wm, cmd);
        assert_eq!(active(&wm), "other", "{cmd}: {}", status(&wm));
    }
}

#[test]
fn a_name_with_whitespace_is_skipped() {
    let _home = common::sandbox_user_dirs();
    let (mut wm, _dir) = raw_named("my proj");
    run(&mut wm, ":session next");
    assert_eq!(active(&wm), "other", "{}", status(&wm));
}
