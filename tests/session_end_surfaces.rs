//! End or delete a session from every surface: drawer key, menu and `:drawer end`, the
//! `session.end` / `session.delete` RPC methods and their MCP tools.

use bilterm::api::{AutomationControlPlane, JsonValue, RPC_METHODS};
use bilterm::colon_command::parse_colon_command;
use bilterm::input::handle_wm_key_event;
use bilterm::wm::drawer::{DrawerNavOp, NavigatorMenuEntry};
use bilterm::wm::{DrawerRowKind, WindowManager};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

fn isolate_xdg() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let dir = std::env::temp_dir().join(format!("bilterm-session-end-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        unsafe {
            std::env::set_var("XDG_CONFIG_HOME", dir.join("config"));
            std::env::set_var("XDG_STATE_HOME", dir.join("state"));
            std::env::set_var("XDG_DATA_HOME", dir.join("data"));
        }
    });
}

fn run(wm: &mut WindowManager, cmd: &str) {
    let action = parse_colon_command(cmd).unwrap_or_else(|| panic!("unknown {cmd}")).unwrap();
    let _ = wm.apply(action);
}

/// Session `active` in front, every name in `running` parked with a live pane, `saved` on disk only.
fn workspace(wm: &mut WindowManager, dir: &std::path::Path, running: &[&str], saved: &[&str], active: &str) {
    wm.config_mut().session_dir = Some(dir.to_str().unwrap().to_string());
    let mut names = running.to_vec();
    names.push(active);
    wm.config_mut().history_session = names[0].to_string();
    for n in &names[1..] {
        wm.create_new_session(Some(n), false).unwrap();
    }
    for n in running.iter().chain(saved).chain([&active]) {
        std::fs::write(dir.join(format!("{n}.toml")), "").unwrap();
    }
}

fn setup(dir: &std::path::Path, running: &[&str], saved: &[&str], active: &str) -> WindowManager {
    isolate_xdg();
    let mut wm = WindowManager::new_headless(30, 100);
    run(&mut wm, ":set drawer.style navigator");
    workspace(&mut wm, dir, running, saved, active);
    run(&mut wm, ":drawer");
    wm
}

fn running(wm: &WindowManager, name: &str) -> bool {
    wm.config().history_session == name || wm.window_manage().background_sessions.contains_key(name)
}

fn status(wm: &WindowManager) -> String {
    wm.active_pane().status_message().unwrap_or("").to_string()
}

fn row_of(wm: &WindowManager, session: &str) -> usize {
    wm.drawer_rows()
        .iter()
        .position(|r| matches!(&r.kind, DrawerRowKind::SessionHeader(n) if n == session))
        .unwrap()
}

fn select(wm: &mut WindowManager, session: &str) {
    let idx = row_of(wm, session);
    let _ = wm.apply_drawer_nav(DrawerNavOp::Row(idx));
}

fn press_end_key(wm: &mut WindowManager) {
    let _ = handle_wm_key_event(wm, KeyEvent::new(KeyCode::Char('X'), KeyModifiers::SHIFT));
}

fn end_entry() -> NavigatorMenuEntry {
    *NavigatorMenuEntry::ALL
        .iter()
        .find(|e| e.label() == "End session")
        .expect("End session menu entry")
}

#[test]
fn drawer_end_colon_arms_then_ends_and_keeps_the_saved_layout() {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = setup(dir.path(), &["alpha"], &[], "beta");
    run(&mut wm, ":drawer end alpha");
    assert!(running(&wm, "alpha"), "the first request only arms");
    let armed = status(&wm);
    assert!(armed.contains("windows of session 'alpha'") && armed.contains("saved layout stays"), "{armed}");
    run(&mut wm, ":drawer end alpha");
    assert!(!running(&wm, "alpha"), "{}", status(&wm));
    assert!(dir.path().join("alpha.toml").exists(), "end keeps the saved layout");
}

#[test]
fn drawer_key_x_arms_then_ends_the_selected_session() {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = setup(dir.path(), &["alpha"], &[], "beta");
    run(&mut wm, ":drawer focus");
    select(&mut wm, "alpha");
    press_end_key(&mut wm);
    assert!(running(&wm, "alpha"));
    assert!(status(&wm).contains("alpha"), "{}", status(&wm));
    press_end_key(&mut wm);
    assert!(!running(&wm, "alpha"), "{}", status(&wm));
    assert!(dir.path().join("alpha.toml").exists());
}

/// `K` moves the selected session up in the drawer: pressing it twice must never end a session.
#[test]
fn key_k_keeps_moving_rows_and_never_ends_a_session() {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = setup(dir.path(), &["alpha"], &[], "beta");
    run(&mut wm, ":drawer focus");
    let last = wm.ordered_sessions_with_active().last().cloned().unwrap();
    select(&mut wm, &last);
    for press in 0..2 {
        let _ = handle_wm_key_event(&mut wm, KeyEvent::new(KeyCode::Char('K'), KeyModifiers::SHIFT));
        assert!(!status(&wm).contains("End session"), "{}", status(&wm));
        if press == 0 {
            let order = wm.ordered_sessions_with_active();
            assert_eq!(order.first(), Some(&last), "K moves the selected session up: {order:?}");
        }
    }
    assert!(running(&wm, "alpha") && running(&wm, "beta"), "{}", status(&wm));
}

/// The prompt says "any other key cancels": a key that is not a drawer navigation op counts too.
#[test]
fn a_key_that_is_not_a_navigation_op_cancels_a_pending_end() {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = setup(dir.path(), &["alpha"], &[], "beta");
    run(&mut wm, ":drawer focus");
    let last = wm.ordered_sessions_with_active().last().cloned().unwrap();
    select(&mut wm, &last);
    press_end_key(&mut wm);
    let _ = handle_wm_key_event(&mut wm, KeyEvent::new(KeyCode::Char('K'), KeyModifiers::SHIFT));
    press_end_key(&mut wm);
    assert!(running(&wm, &last), "the press after another key only arms again: {}", status(&wm));
    assert!(status(&wm).contains(&format!("End session '{last}'?")), "{}", status(&wm));
    press_end_key(&mut wm);
    assert!(!running(&wm, &last), "{}", status(&wm));
}

#[test]
fn drawer_menu_end_session_sits_before_delete_and_ends_after_a_repeat() {
    let all = NavigatorMenuEntry::ALL;
    let at = all.iter().position(|e| *e == end_entry()).unwrap();
    assert_eq!(all[at + 1], NavigatorMenuEntry::DeleteSession);
    let dir = tempfile::tempdir().unwrap();
    let mut wm = setup(dir.path(), &["alpha"], &[], "beta");
    select(&mut wm, "alpha");
    end_entry().apply(&mut wm);
    assert!(running(&wm, "alpha"));
    end_entry().apply(&mut wm);
    assert!(!running(&wm, "alpha"), "{}", status(&wm));
    assert!(dir.path().join("alpha.toml").exists());
}

#[test]
fn another_key_cancels_a_pending_end() {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = setup(dir.path(), &["alpha"], &[], "beta");
    run(&mut wm, ":drawer end alpha");
    let _ = wm.apply_drawer_nav(DrawerNavOp::Next);
    run(&mut wm, ":drawer end alpha");
    assert!(running(&wm, "alpha"));
    assert!(status(&wm).contains("confirm"), "{}", status(&wm));
}

#[test]
fn a_pending_end_times_out() {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = setup(dir.path(), &["alpha"], &[], "beta");
    run(&mut wm, ":drawer end alpha");
    for _ in 0..301 {
        wm.update_drawer_telemetry();
    }
    run(&mut wm, ":drawer end alpha");
    assert!(running(&wm, "alpha"), "a late repeat only arms again");
    run(&mut wm, ":drawer end alpha");
    assert!(!running(&wm, "alpha"));
}

#[test]
fn an_armed_end_never_confirms_a_delete_and_the_reverse() {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = setup(dir.path(), &["alpha"], &[], "beta");
    run(&mut wm, ":drawer end alpha");
    run(&mut wm, ":drawer delete alpha");
    assert!(running(&wm, "alpha") && dir.path().join("alpha.toml").exists());
    run(&mut wm, ":drawer end alpha");
    assert!(running(&wm, "alpha") && dir.path().join("alpha.toml").exists());
    run(&mut wm, ":drawer end alpha");
    assert!(!running(&wm, "alpha") && dir.path().join("alpha.toml").exists());
}

#[test]
fn the_only_session_is_never_ended_from_the_drawer() {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = setup(dir.path(), &[], &[], "solo");
    run(&mut wm, ":drawer end solo");
    assert!(status(&wm).contains("only session"), "{}", status(&wm));
    run(&mut wm, ":drawer end solo");
    assert!(!wm.quit_requested() && running(&wm, "solo"));
}

/// With the other session ended earlier in this run, the active one has no session to move to.
/// The drawer refuses, where it used to say "quitting" while bilterm stayed up.
#[test]
fn the_drawer_never_ends_or_deletes_the_last_running_session() {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = setup(dir.path(), &["alpha"], &[], "beta");
    run(&mut wm, ":drawer end alpha");
    run(&mut wm, ":drawer end alpha");
    assert!(!running(&wm, "alpha") && dir.path().join("alpha.toml").exists());
    for cmd in [":drawer end beta", ":drawer delete beta"] {
        for _ in 0..2 {
            run(&mut wm, cmd);
            assert!(status(&wm).contains("no other session"), "{cmd}: {}", status(&wm));
        }
    }
    assert!(running(&wm, "beta") && !wm.quit_requested());
    assert!(dir.path().join("beta.toml").exists(), "a refused delete keeps the saved layout");
}

/// A saved session that cannot be loaded is no place to move to: the executor ends the last
/// session and says "quitting", so the drawer quits as `:session kill` does.
#[test]
fn the_drawer_quits_when_the_only_other_session_cannot_be_loaded() {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = setup(dir.path(), &[], &["broken"], "beta");
    std::fs::write(dir.path().join("broken.toml"), "[[[ not toml").unwrap();
    run(&mut wm, ":drawer end beta");
    run(&mut wm, ":drawer end beta");
    assert!(status(&wm).contains("quitting"), "{}", status(&wm));
    assert!(wm.quit_requested());
}

/// A name without a letter or digit used to be read as `default`.
#[test]
fn a_name_made_of_symbols_never_means_the_default_session() {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = setup(dir.path(), &["alpha"], &[], "default");
    for cmd in [":drawer end ///", ":drawer delete ///", ":session kill ///", ":session delete ///"] {
        for _ in 0..2 {
            run(&mut wm, cmd);
            assert!(status(&wm).contains("not a session name"), "{cmd}: {}", status(&wm));
        }
    }
    assert_eq!(wm.config().history_session, "default");
    assert!(dir.path().join("default.toml").exists());
}

#[test]
fn a_session_that_is_not_running_is_refused_and_not_armed() {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = setup(dir.path(), &[], &["alpha"], "beta");
    for _ in 0..2 {
        run(&mut wm, ":drawer end alpha");
        assert!(status(&wm).contains("not running"), "{}", status(&wm));
    }
    assert!(dir.path().join("alpha.toml").exists());
}

#[test]
fn end_without_a_selected_session_row_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let mut wm = setup(dir.path(), &["alpha"], &[], "beta");
    let idx = wm.drawer_rows().iter().position(|r| matches!(r.kind, DrawerRowKind::Pane(_))).unwrap();
    let _ = wm.apply_drawer_nav(DrawerNavOp::Row(idx));
    run(&mut wm, ":drawer end");
    assert_eq!(status(&wm), "Select a session row to end it");
}

fn plane(dir: &std::path::Path, running: &[&str], saved: &[&str], active: &str) -> AutomationControlPlane {
    isolate_xdg();
    let mut p = AutomationControlPlane::new_headless(30, 100);
    workspace(&mut p.wm, dir, running, saved, active);
    p
}

fn call(p: &mut AutomationControlPlane, method: &str, params: &str) -> Result<JsonValue, String> {
    p.dispatch_method(method, &JsonValue::parse(params).unwrap())
}

fn text<'a>(v: &'a JsonValue, key: &str) -> Option<&'a str> {
    v.get(key).and_then(JsonValue::as_str)
}

#[test]
fn rpc_lists_both_methods() {
    for m in ["session.end", "session.delete"] {
        assert!(RPC_METHODS.contains(&m), "{m}");
    }
}

#[test]
fn rpc_session_end_needs_a_name_and_ends_the_named_session() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = plane(dir.path(), &["alpha", "gamma"], &[], "beta");
    // `bilterm ctl` sends `{}` when its JSON argument does not parse: that must end nothing.
    for params in ["{}", r#"{"name":null}"#] {
        let e = call(&mut p, "session.end", params).unwrap_err();
        assert!(e.contains("missing 'name'"), "{params}: {e}");
    }
    assert!(running(&p.wm, "beta") && running(&p.wm, "alpha") && running(&p.wm, "gamma"));
    let r = call(&mut p, "session.end", r#"{"name":"beta"}"#).unwrap();
    assert_eq!((text(&r, "status"), text(&r, "name")), (Some("ok"), Some("beta")), "{}", r.to_json_string());
    assert_eq!(r.get("deleted").and_then(JsonValue::as_bool), Some(false));
    assert!(!running(&p.wm, "beta") && dir.path().join("beta.toml").exists());
    let other = if p.wm.config().history_session == "alpha" { "gamma" } else { "alpha" };
    let r = call(&mut p, "session.end", &format!("{{\"name\":\"{other}\"}}")).unwrap();
    assert_eq!(text(&r, "name"), Some(other));
    assert!(!running(&p.wm, other) && dir.path().join(format!("{other}.toml")).exists());
}

#[test]
fn rpc_session_delete_removes_the_saved_layout() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = plane(dir.path(), &["alpha"], &["old"], "beta");
    for name in ["alpha", "old"] {
        let r = call(&mut p, "session.delete", &format!("{{\"name\":\"{name}\"}}")).unwrap();
        assert_eq!(r.get("deleted").and_then(JsonValue::as_bool), Some(true));
        assert!(!dir.path().join(format!("{name}.toml")).exists());
    }
    assert!(!running(&p.wm, "alpha"));
}

#[test]
fn rpc_refusals_are_errors_and_change_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = plane(dir.path(), &["alpha"], &[], "default");
    let e = call(&mut p, "session.end", r#"{"name":"nope"}"#).unwrap_err();
    assert!(e.contains("not running"), "{e}");
    let e = call(&mut p, "session.delete", r#"{"name":"nope"}"#).unwrap_err();
    assert!(e.contains("not found"), "{e}");
    let e = call(&mut p, "session.delete", "{}").unwrap_err();
    assert!(e.contains("missing 'name'"), "{e}");
    // A bad or empty name must never fall back to the active session (or to `default`).
    for params in [r#"{"name":""}"#, r#"{"name":7}"#, r#"{"name":"///"}"#] {
        for method in ["session.end", "session.delete"] {
            assert!(call(&mut p, method, params).is_err(), "{method} {params}");
        }
    }
    assert!(running(&p.wm, "alpha") && running(&p.wm, "default"));
    assert!(dir.path().join("default.toml").exists());
}

#[test]
fn rpc_session_end_on_the_last_session_quits_like_the_colon_command() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = plane(dir.path(), &[], &[], "solo");
    // Saved layouts other than the ended one would be switched to; only `solo` exists here.
    let r = call(&mut p, "session.end", r#"{"name":"solo"}"#).unwrap();
    assert_eq!(text(&r, "status"), Some("quit"), "{}", r.to_json_string());
    assert!(p.wm.quit_requested());
}

#[test]
fn mcp_lists_and_calls_both_tools() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = plane(dir.path(), &["alpha", "gamma"], &[], "beta");
    let tools = AutomationControlPlane::mcp_tools_list().to_json_string();
    assert!(tools.contains("bilterm_session_end") && tools.contains("bilterm_session_delete"));
    assert!(tools.contains("cannot be undone"));
    let mut tool = |name: &str, args: &str| {
        let line = format!(
            r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"{name}","arguments":{args}}}}}"#
        );
        let out = p.handle_mcp_line(&line).unwrap();
        assert!(out.contains("\"isError\":false"), "{out}");
    };
    tool("bilterm_session_end", r#"{"name":"alpha"}"#);
    tool("bilterm_session_delete", r#"{"name":"gamma"}"#);
    assert!(dir.path().join("alpha.toml").exists() && !dir.path().join("gamma.toml").exists());
    assert!(!running(&p.wm, "alpha") && !running(&p.wm, "gamma"));
}

/// The API takes a session name as bilterm lists it: a path or a name with other symbols is not
/// quietly read as a different session.
#[test]
fn rpc_refuses_a_name_that_is_a_path_or_has_other_symbols() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = plane(dir.path(), &["alpha"], &["old"], "beta");
    for (method, name) in
        [("session.delete", "../alpha"), ("session.delete", "o.ld"), ("session.end", "al.pha"), ("session.end", "alpha/")]
    {
        let e = call(&mut p, method, &format!("{{\"name\":\"{name}\"}}")).unwrap_err();
        assert!(e.contains("session name"), "{method} {name}: {e}");
    }
    assert!(running(&p.wm, "alpha"));
    assert!(dir.path().join("alpha.toml").exists() && dir.path().join("old.toml").exists());
}
