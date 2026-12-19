//! 3X1: `explorer.graph` and `explorer.focus` (3D explorer data and focus).

use std::sync::Mutex;

use bilterm::api::{AutomationControlPlane, JsonValue, RPC_METHODS};
use bilterm::wm::WindowManager;
use bilterm::wm::split_tree::SplitDirection;

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn isolated<T>(f: impl FnOnce(&std::path::Path) -> T) -> T {
    let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    // Serialized by ENV_LOCK: every test in this file goes through here.
    unsafe {
        std::env::set_var("XDG_CONFIG_HOME", dir.path());
        std::env::set_var("XDG_STATE_HOME", dir.path());
    }
    f(dir.path())
}

fn plane(dir: &std::path::Path) -> AutomationControlPlane {
    let mut cp = AutomationControlPlane::new_headless(24, 80);
    cp.wm.config_mut().session_dir = Some(dir.join("sessions").to_string_lossy().into_owned());
    cp
}

fn save_on_disk(dir: &std::path::Path, name: &str) {
    let mut wm = WindowManager::new_headless(24, 80);
    wm.config_mut().session_dir = Some(dir.join("sessions").to_string_lossy().into_owned());
    wm.save_session(name).unwrap();
}

fn obj(entries: &[(&str, JsonValue)]) -> JsonValue {
    JsonValue::obj(entries.iter().map(|(k, v)| (k.to_string(), v.clone())).collect::<Vec<_>>())
}
fn s(v: &str) -> JsonValue {
    JsonValue::String(v.to_string())
}
fn none() -> JsonValue {
    obj(&[])
}
fn session<'a>(g: &'a JsonValue, name: &str) -> &'a JsonValue {
    g.get("sessions")
        .and_then(JsonValue::as_array)
        .unwrap()
        .iter()
        .find(|x| x.get("name").and_then(JsonValue::as_str) == Some(name))
        .unwrap_or_else(|| panic!("session {name} missing"))
}
fn windows(sess: &JsonValue) -> &[JsonValue] {
    sess.get("windows").and_then(JsonValue::as_array).unwrap()
}

#[test]
fn both_methods_are_registered_once_and_dispatchable() {
    isolated(|dir| {
        let mut cp = plane(dir);
        for m in ["explorer.graph", "explorer.focus"] {
            assert_eq!(RPC_METHODS.iter().filter(|x| **x == m).count(), 1, "{m}");
            if let Err(e) = cp.dispatch_method(m, &none()) {
                assert!(!e.starts_with("Method not found"), "{m} is not dispatched");
            }
        }
    });
}

#[test]
fn graph_lists_the_windows_of_a_parked_session() {
    isolated(|dir| {
        save_on_disk(dir, "other");
        let mut cp = plane(dir);
        cp.wm.split_focused(SplitDirection::Vertical).unwrap();
        cp.wm.pane_mut(1).unwrap().set_title("alpha");
        cp.wm.pane_mut(2).unwrap().set_title("beta");
        cp.dispatch_method("workspace.select", &obj(&[("name", s("other"))])).unwrap();

        let g = cp.dispatch_method("explorer.graph", &none()).unwrap();
        assert_eq!(g.get("active_session").and_then(JsonValue::as_str), Some("other"));
        let parked = session(&g, "default");
        assert_eq!(parked.get("live").and_then(JsonValue::as_bool), Some(true));
        assert_eq!(parked.get("active").and_then(JsonValue::as_bool), Some(false));
        let titles: Vec<&str> = windows(parked).iter().filter_map(|w| w.get("title").and_then(JsonValue::as_str)).collect();
        assert_eq!(titles, ["alpha", "beta"], "the parked session's windows were not listed");
        assert_eq!(session(&g, "other").get("active").and_then(JsonValue::as_bool), Some(true));
    });
}

#[test]
fn graph_marks_a_saved_only_session_not_live_with_no_windows() {
    isolated(|dir| {
        save_on_disk(dir, "cold");
        let mut cp = plane(dir);
        let g = cp.dispatch_method("explorer.graph", &none()).unwrap();
        let cold = session(&g, "cold");
        assert_eq!(cold.get("live").and_then(JsonValue::as_bool), Some(false));
        assert!(windows(cold).is_empty());
    });
}

#[test]
fn graph_since_epoch_skips_an_unchanged_payload() {
    isolated(|dir| {
        let mut cp = plane(dir);
        let g = cp.dispatch_method("explorer.graph", &none()).unwrap();
        let epoch = g.get("epoch").and_then(JsonValue::as_str).unwrap().to_string();
        let again = cp.dispatch_method("explorer.graph", &obj(&[("since", s(&epoch))])).unwrap();
        assert_eq!(again.get("unchanged").and_then(JsonValue::as_bool), Some(true));
        assert!(again.get("sessions").is_none());
        cp.wm.pane_mut(1).unwrap().set_title("renamed");
        let changed = cp.dispatch_method("explorer.graph", &obj(&[("since", s(&epoch))])).unwrap();
        assert!(changed.get("sessions").is_some(), "a changed graph must be returned in full");
    });
}

#[test]
fn graph_redacts_secret_titles_and_never_carries_screen_text() {
    isolated(|dir| {
        let mut cp = plane(dir);
        cp.wm.pane_mut(1).unwrap().set_title("ghp_abcdefghijklmnopqrstuvwxyz0123456789");
        cp.wm.pane_mut(1).unwrap().process_pty_output(b"SCREEN_TEXT_MARKER\r\n");
        let text = cp.dispatch_method("explorer.graph", &none()).unwrap().to_json_string();
        assert!(!text.contains("ghp_"), "secret-looking title leaked: {text}");
        assert!(text.contains("[redacted]"));
        assert!(!text.contains("SCREEN_TEXT_MARKER"), "pane content leaked");
    });
}

#[test]
fn focus_switches_session_and_focuses_the_window_in_one_call() {
    isolated(|dir| {
        save_on_disk(dir, "other");
        let mut cp = plane(dir);
        cp.wm.split_focused(SplitDirection::Vertical).unwrap();
        cp.dispatch_method("workspace.select", &obj(&[("name", s("other"))])).unwrap();
        assert_eq!(cp.wm.config().history_session, "other");

        let r = cp
            .dispatch_method("explorer.focus", &obj(&[("session", s("default")), ("window", JsonValue::Number(1))]))
            .unwrap();
        assert_eq!(r.get("status").and_then(JsonValue::as_str), Some("focused"));
        assert_eq!(cp.wm.config().history_session, "default");
        assert_eq!(cp.wm.active_pane_id(), 1);
        // And within the active session.
        cp.dispatch_method("explorer.focus", &obj(&[("session", s("default")), ("window", JsonValue::Number(2))])).unwrap();
        assert_eq!(cp.wm.active_pane_id(), 2);
    });
}

#[test]
fn focus_with_only_a_session_switches_to_it() {
    isolated(|dir| {
        save_on_disk(dir, "other");
        let mut cp = plane(dir);
        cp.dispatch_method("explorer.focus", &obj(&[("session", s("other"))])).unwrap();
        assert_eq!(cp.wm.config().history_session, "other");
    });
}

#[test]
fn focus_on_an_unknown_target_errors_and_changes_nothing() {
    isolated(|dir| {
        save_on_disk(dir, "other");
        let mut cp = plane(dir);
        cp.wm.split_focused(SplitDirection::Vertical).unwrap();
        cp.wm.focus_and_raise(1);
        for (params, why) in [
            (obj(&[("session", s("nope"))]), "unknown session"),
            (obj(&[("session", s("default")), ("window", JsonValue::Number(999))]), "unknown window, active session"),
            (obj(&[("session", s("other")), ("window", JsonValue::Number(999))]), "unknown window, other session"),
            (obj(&[("session", s("../etc"))]), "unsafe name"),
            (obj(&[("window", JsonValue::Number(1))]), "missing session"),
            (obj(&[("session", s("default")), ("window", s("x"))]), "non-numeric window"),
        ] {
            assert!(cp.dispatch_method("explorer.focus", &params).is_err(), "{why} must be an error");
            assert_eq!(cp.wm.config().history_session, "default", "{why} switched the session");
            assert_eq!(cp.wm.active_pane_id(), 1, "{why} moved focus");
        }
    });
}

#[test]
fn mcp_window_manage_reaches_both_methods() {
    isolated(|dir| {
        save_on_disk(dir, "other");
        let mut cp = plane(dir);
        let call = |cp: &mut AutomationControlPlane, args: &str| {
            let line = format!(
                r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"bilterm_window_manage","arguments":{args}}}}}"#
            );
            JsonValue::parse(&cp.handle_mcp_line(&line).expect("mcp response")).unwrap()
        };
        let r = call(&mut cp, r#"{"action":"explorer"}"#);
        assert_eq!(r.get("result").and_then(|x| x.get("isError")).and_then(JsonValue::as_bool), Some(false));
        let r = call(&mut cp, r#"{"action":"explorer_focus","session":"other"}"#);
        assert_eq!(r.get("result").and_then(|x| x.get("isError")).and_then(JsonValue::as_bool), Some(false));
        assert_eq!(cp.wm.config().history_session, "other");
    });
}

#[test]
fn colon_list_and_focus_agree_with_the_rpc() {
    use bilterm::colon_command::parse_colon_command;
    isolated(|dir| {
        save_on_disk(dir, "other");
        let mut cp = plane(dir);
        cp.wm.split_focused(SplitDirection::Vertical).unwrap();
        cp.dispatch_method("workspace.select", &obj(&[("name", s("other"))])).unwrap();

        let run = |cp: &mut AutomationControlPlane, cmd: &str| {
            let a = parse_colon_command(cmd).expect("colon command").expect("parses");
            cp.wm.apply(a).unwrap();
        };
        run(&mut cp, ":explorer list");
        let text = cp.wm.take_command_data().expect("list text");
        assert!(text.contains("default [live]") && text.contains("other [active]"), "{text}");

        run(&mut cp, ":explorer focus default 2");
        assert_eq!(cp.wm.config().history_session, "default");
        assert_eq!(cp.wm.active_pane_id(), 2);
        // An error leaves the workspace alone and says why on the status line.
        run(&mut cp, ":explorer focus default 99");
        assert_eq!(cp.wm.active_pane_id(), 2);
        assert!(cp.wm.active_pane().status_message().unwrap_or("").contains("not found"));
    });
}
