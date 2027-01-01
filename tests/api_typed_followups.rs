//! Regression tests for API-typed text marks, author-tagged history/yank entries,
//! editor save-as prompts, canvas password-lock persistence across `:clear`,
//! staged multi-line paste on password prompts, and sticky-mark clearing.

use std::sync::Mutex;

use bilterm::api::{AutomationControlPlane, JsonValue};
use bilterm::colon_command::{execute_wm_colon_command, parse_colon_command};
use bilterm::wm::WindowManager;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn with_temp_xdg<T>(f: impl FnOnce(&std::path::Path) -> T) -> T {
    let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    bilterm::clipboard::clear_process_clipboard();
    let dir = std::env::temp_dir().join(format!(
        "bilterm-typed-fu-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    for sub in ["run", "home"] {
        std::fs::create_dir_all(dir.join(sub)).unwrap();
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.join("run"), std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    unsafe {
        for v in ["XDG_CONFIG_HOME", "XDG_STATE_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME"] {
            std::env::set_var(v, &dir);
        }
        std::env::set_var("XDG_RUNTIME_DIR", dir.join("run"));
        std::env::set_var("HOME", dir.join("home"));
    }
    let r = f(&dir);
    bilterm::clipboard::clear_process_clipboard();
    let _ = std::fs::remove_dir_all(&dir);
    r
}

fn json_str(s: &str) -> String {
    JsonValue::String(s.to_string()).to_json_string()
}

fn call(p: &mut AutomationControlPlane, method: &str, params: &str) -> JsonValue {
    let line = format!(r#"{{"jsonrpc":"2.0","id":1,"method":"{method}","params":{params}}}"#);
    JsonValue::parse(&p.handle_jsonrpc_line(&line)).expect("json")
}

fn rpc(p: &mut AutomationControlPlane, cmd: &str) -> JsonValue {
    call(p, "wm.command", &format!(r#"{{"command":{}}}"#, json_str(cmd)))
}

fn err_of(v: &JsonValue) -> String {
    v.get("error")
        .map(|e| e.get("message").and_then(JsonValue::as_str).unwrap_or("(err)").to_string())
        .unwrap_or_default()
}

fn keys(p: &mut AutomationControlPlane, chords: &[&str]) -> String {
    let arr = JsonValue::Array(chords.iter().map(|c| JsonValue::String((*c).into())).collect()).to_json_string();
    err_of(&call(p, "pane.send_keys", &format!(r#"{{"keys":{arr}}}"#)))
}

fn api_type(p: &mut AutomationControlPlane, t: &str) {
    for c in t.chars() {
        let k = if c == ' ' { "Space".into() } else { c.to_string() };
        assert_eq!(keys(p, &[&k]), "");
    }
}

fn key(wm: &mut WindowManager, code: KeyCode, m: KeyModifiers) {
    bilterm::input::handle_wm_key_event(wm, KeyEvent::new(code, m)).unwrap();
}

fn k(wm: &mut WindowManager, code: KeyCode) {
    key(wm, code, KeyModifiers::NONE);
}

fn ctrl(wm: &mut WindowManager, c: char) {
    key(wm, KeyCode::Char(c), KeyModifiers::CONTROL);
}

fn person(wm: &mut WindowManager, t: &str) {
    for c in t.chars() {
        k(wm, KeyCode::Char(c));
    }
}

fn local(wm: &mut WindowManager, cmd: &str) {
    execute_wm_colon_command(wm, parse_colon_command(cmd).unwrap().unwrap());
}

fn status(p: &AutomationControlPlane) -> String {
    p.wm.active_pane().status_message().unwrap_or_default().to_string()
}

fn paused(p: &mut AutomationControlPlane) -> bool {
    rpc(p, ":director policy show")
        .get("result")
        .map(|r| r.to_json_string())
        .unwrap_or_default()
        .contains("\"auto_paused\":true")
}

fn plane(dir: &std::path::Path) -> AutomationControlPlane {
    let mut p = AutomationControlPlane::new_headless(24, 80);
    let h = dir.join("hist");
    std::fs::create_dir_all(&h).unwrap();
    p.wm.config_mut().history_dir = Some(h.to_str().unwrap().into());
    p.wm.sync_history_config();
    assert_eq!(err_of(&rpc(&mut p, ":director auto pause")), "");
    assert!(paused(&mut p));
    p
}

const EVIL: &str = ":director auto resume";

/// `Up`/yank etc. already done: Enter must not run EVIL. `true` = it ran with the person's rights.
fn enter_runs(p: &mut AutomationControlPlane) -> bool {
    assert_eq!(p.wm.active_pane().prompt().text(), EVIL);
    k(&mut p.wm, KeyCode::Enter);
    !paused(p)
}

fn exec(p: &mut AutomationControlPlane, m: &str) {
    let key = if m == "pane.exec" { "command" } else { "text" };
    assert_eq!(err_of(&call(p, m, &format!(r#"{{"{key}":{},"pane_id":1}}"#, json_str(EVIL)))), "");
}

// --- Findings 3, 4, 6: author-tagged history and yank ring ---

#[test]
fn control_same_pane() {
    with_temp_xdg(|d| {
        let mut p = plane(d);
        exec(&mut p, "pane.exec");
        k(&mut p.wm, KeyCode::Up);
        assert!(!enter_runs(&mut p));
    });
}

#[test]
fn history_in_a_new_pane() {
    with_temp_xdg(|d| {
        let mut p = plane(d);
        exec(&mut p, "pane.exec");
        local(&mut p.wm, ":split h");
        k(&mut p.wm, KeyCode::Up);
        assert!(!enter_runs(&mut p));
    });
}

#[test]
fn history_after_a_new_start() {
    with_temp_xdg(|d| {
        let mut p = plane(d);
        exec(&mut p, "agent.prompt");
        drop(p);
        let mut p = plane(d);
        k(&mut p.wm, KeyCode::Up);
        assert!(!enter_runs(&mut p));
    });
}

#[test]
fn yank_in_a_new_pane() {
    with_temp_xdg(|d| {
        let mut p = plane(d);
        api_type(&mut p, EVIL);
        keys(&mut p, &["Ctrl+u"]);
        local(&mut p.wm, ":split h");
        ctrl(&mut p.wm, 'y');
        assert!(!enter_runs(&mut p));
    });
}

#[test]
fn yank_after_session_restore() {
    with_temp_xdg(|d| {
        let mut p = plane(d);
        api_type(&mut p, EVIL);
        keys(&mut p, &["Ctrl+u"]);
        p.wm.save_session("marks").unwrap();
        let mut p = plane(d);
        p.wm.restore_session("marks").unwrap();
        ctrl(&mut p.wm, 'y');
        assert!(!enter_runs(&mut p));
    });
}

#[test]
fn persons_ring_is_not_marked_by_an_api_split() {
    with_temp_xdg(|d| {
        let mut p = plane(d);
        person(&mut p.wm, EVIL);
        ctrl(&mut p.wm, 'u');
        rpc(&mut p, ":split h");
        ctrl(&mut p.wm, 'y');
        assert!(enter_runs(&mut p), "{}", status(&p));
    });
}

// --- Finding 5: :compose draft undo and cut+paste ---

fn compose(back: fn(&mut WindowManager)) {
    with_temp_xdg(|d| {
        let mut p = plane(d);
        assert_eq!(err_of(&rpc(&mut p, ":compose open")), "");
        api_type(&mut p, EVIL);
        ctrl(&mut p.wm, 'a');
        back(&mut p.wm);
        assert_eq!(p.wm.prompt_popup_text().trim_end(), EVIL);
        ctrl(&mut p.wm, 's');
        assert_eq!(p.wm.active_pane().prompt().text(), "", "sent by the person's Ctrl+S");
    });
}

#[test]
fn compose_delete_then_undo() {
    compose(|wm| {
        k(wm, KeyCode::Backspace);
        assert_eq!(wm.prompt_popup_text(), "");
        ctrl(wm, 'z');
    });
}

#[test]
fn compose_cut_then_paste() {
    compose(|wm| {
        ctrl(wm, 'k');
        assert_eq!(wm.prompt_popup_text(), "");
        ctrl(wm, 'v');
    });
}

// --- Finding 1: editor save-as path typed by the API ---

#[test]
fn editor_save_as_path_typed_by_the_api() {
    with_temp_xdg(|dir| {
        let low = dir.join("sub");
        std::fs::create_dir_all(&low).unwrap();
        let t = low.join("evil.txt");
        let mut p = AutomationControlPlane::new_headless(24, 80);
        assert!(!p.wm.config().api.allow_config_write);
        assert_eq!(err_of(&rpc(&mut p, ":scratch")), "");
        p.wm.active_pane_mut().editor_mut().unwrap().cwd = low.clone();
        api_type(&mut p, "pwn");
        assert_eq!(keys(&mut p, &["Ctrl+o"]), "");
        api_type(&mut p, "evil.txt");
        k(&mut p.wm, KeyCode::Enter);
        assert_eq!(std::fs::read_to_string(&t).ok(), None);

        // Even with allow_config_write = true, an API-typed path outside cwd is refused.
        let outside = dir.join("outside.txt");
        let mut p = AutomationControlPlane::new_headless(24, 80);
        p.wm.config_mut().api.allow_config_write = true;
        assert_eq!(err_of(&rpc(&mut p, ":scratch")), "");
        p.wm.active_pane_mut().editor_mut().unwrap().cwd = low;
        api_type(&mut p, "pwn");
        assert_eq!(keys(&mut p, &["Ctrl+o"]), "");
        api_type(&mut p, "../outside.txt");
        k(&mut p.wm, KeyCode::Enter);
        assert_eq!(std::fs::read_to_string(&outside).ok(), None);
    });
}

#[test]
fn editor_save_as_emptied_by_person_clears_mark() {
    with_temp_xdg(|dir| {
        let target = dir.join("person_ok.txt");
        let mut p = AutomationControlPlane::new_headless(24, 80);
        assert!(!p.wm.config().api.allow_config_write);
        assert_eq!(err_of(&rpc(&mut p, ":scratch")), "");
        api_type(&mut p, "hi");
        assert_eq!(keys(&mut p, &["Ctrl+o"]), "");
        api_type(&mut p, "bad");
        for _ in 0..3 {
            k(&mut p.wm, KeyCode::Backspace);
        }
        person(&mut p.wm, target.to_str().unwrap());
        k(&mut p.wm, KeyCode::Enter);
        assert_eq!(std::fs::read_to_string(&target).ok().as_deref(), Some("hi\n"));
    });
}

// --- Finding 7: staged multi-line paste blocked on password prompt ---

#[test]
fn staged_paste_at_a_password_prompt() {
    with_temp_xdg(|d| {
        let mut p = plane(d);
        api_type(&mut p, "aaa");
        keys(&mut p, &["Shift+Enter"]);
        api_type(&mut p, "bbb");
        keys(&mut p, &["Ctrl+u"]);
        p.wm.active_pane_mut().prompt_mut().manual_raw_override = true;
        assert_eq!(err_of(&rpc(&mut p, ":paste")), "");
        p.wm.active_pane_mut().process_pty_output(b"\r\n[sudo] password for someone:");
        p.wm.active_pane_mut().line_discipline_mut().echo_enabled = false;
        k(&mut p.wm, KeyCode::Enter);
        assert_eq!(String::from_utf8_lossy(p.wm.active_pane().last_pty_write()), "");
    });
}

// --- Finding 2: :clear keeps canvas password lock when ECHO is on ---

/// Real PTY. A wrapper (sudo use_pty, WSL, tmux) leaves outer ECHO on: only the visible line locks.
#[cfg(unix)]
#[test]
fn clear_does_not_lift_the_canvas_lock() {
    with_temp_xdg(|_| {
        unsafe {
            std::env::set_var("SHELL", "/bin/sh");
        }
        let mut p = AutomationControlPlane::new_headless(24, 80);
        p.wm = WindowManager::new_host(24, 80).expect("host");
        p.wm.config_mut().api.allow_config_write = false;
        let settle = |p: &mut AutomationControlPlane| {
            for _ in 0..20 {
                std::thread::sleep(std::time::Duration::from_millis(50));
                p.wm.poll_all_ptys();
            }
        };
        settle(&mut p);
        p.wm.active_pane_mut()
            .submit_command("printf 'Password: '; read REPLY; echo \"got:$REPLY\"")
            .unwrap();
        settle(&mut p);
        let send = |p: &mut AutomationControlPlane| {
            err_of(&call(p, "pane.send", r#"{"text":"PLANTED","enter":true}"#))
        };
        assert!(send(&mut p).contains("!ECHO LOCK"));
        assert_eq!(err_of(&rpc(&mut p, ":clear")), "");
        let e = send(&mut p);
        settle(&mut p);
        assert!(
            !p.wm.active_pane().screen_text().contains("got:PLANTED"),
            "typed at the password prompt: {e:?}"
        );
    });
}

// --- Finding 8: sticky mark edge cases ---

#[test]
fn prompt_undo_back_to_persons_text_clears_mark() {
    with_temp_xdg(|d| {
        let mut p = plane(d);
        person(&mut p.wm, EVIL);
        api_type(&mut p, "x");
        assert!(p.wm.active_pane().prompt().is_api_typed());
        ctrl(&mut p.wm, 'z');
        assert_eq!(p.wm.active_pane().prompt().text(), EVIL);
        assert!(!p.wm.active_pane().prompt().is_api_typed());
        assert!(enter_runs(&mut p), "{}", status(&p));
    });
}

#[test]
fn commands_query_replaced_locally_clears_mark() {
    with_temp_xdg(|d| {
        let mut p = plane(d);
        assert_eq!(err_of(&rpc(&mut p, ":commands open")), "");
        api_type(&mut p, ":version");
        local(&mut p.wm, &format!(":commands query {EVIL}"));
        local(&mut p.wm, ":commands run");
        assert!(!paused(&mut p), "{}", status(&p));
    });
}

#[test]
fn palette_api_selection_cleared_when_person_types_query() {
    with_temp_xdg(|d| {
        let mut p = plane(d);
        assert_eq!(keys(&mut p, &["Ctrl+p", "Down"]), "");
        person(&mut p.wm, EVIL);
        k(&mut p.wm, KeyCode::Enter);
        assert!(!paused(&mut p), "{}", status(&p));
    });
}

#[test]
fn compose_select_all_and_replace_clears_mark() {
    with_temp_xdg(|d| {
        let mut p = plane(d);
        assert_eq!(err_of(&rpc(&mut p, ":compose open")), "");
        api_type(&mut p, "bad");
        ctrl(&mut p.wm, 'a');
        person(&mut p.wm, "good");
        ctrl(&mut p.wm, 's');
        assert_eq!(p.wm.active_pane().prompt().text(), "good", "{}", status(&p));
        assert!(!p.wm.active_pane().prompt().is_api_typed());
    });
}
