//! R3: the `bilterm_restore` MCP tool mirrors `:restore status|now|all|pause|resume`
//! (`session.restore.*` RPC), and the leader chord lowers to the same `Action`.

use bilterm::action::Action;
use bilterm::api::{AutomationControlPlane, JsonValue};
use bilterm::input::keymap::DEFAULT_LEADER_BINDINGS;
use crossterm::event::KeyCode;

fn tool(p: &mut AutomationControlPlane, args: &str) -> (bool, String) {
    let line = format!(
        r#"{{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{{"name":"bilterm_restore","arguments":{args}}}}}"#
    );
    let resp = JsonValue::parse(&p.handle_mcp_line(&line).unwrap()).unwrap();
    let Some(result) = resp.get("result") else {
        return (true, resp.to_json_string());
    };
    let text = result.get("content").and_then(JsonValue::as_array).unwrap()[0].get("text").and_then(JsonValue::as_str).unwrap().to_string();
    (result.get("isError").and_then(JsonValue::as_bool).unwrap_or(false), text)
}

#[test]
fn mcp_tool_is_listed_and_status_matches_the_rpc() {
    let mut p = AutomationControlPlane::new_headless(24, 80);
    let list = p.handle_mcp_line(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#).unwrap();
    assert!(list.contains("bilterm_restore"));
    let (err, text) = tool(&mut p, "{}");
    assert!(!err, "{text}");
    let rpc = p.dispatch_method("session.restore.status", &JsonValue::parse("{}").unwrap()).unwrap();
    assert_eq!(text, rpc.to_json_string());
    let (err, text) = tool(&mut p, r#"{"action":"status"}"#);
    assert!(!err && text.contains("\"parked\""), "{text}");
}

#[test]
fn mcp_now_all_pause_resume_follow_the_same_gate_as_the_rpc() {
    let mut p = AutomationControlPlane::new_headless(24, 80);
    for a in [r#"{"action":"now"}"#, r#"{"action":"now","pane":1}"#, r#"{"action":"all"}"#] {
        let (err, text) = tool(&mut p, a);
        assert!(err && text.contains("allow_config_write"), "{a}: {text}");
    }
    p.wm.config_mut().api.allow_config_write = true;
    let (err, text) = tool(&mut p, r#"{"action":"all"}"#);
    assert!(!err && text.contains("nothing is parked"), "{text}");
    let (err, text) = tool(&mut p, r#"{"action":"now","pane":1}"#);
    assert!(!err && text.contains("nothing to restore"), "{text}");
    let (err, text) = tool(&mut p, r#"{"action":"pause"}"#);
    assert!(!err && text.contains("paused"), "{text}");
    let (err, text) = tool(&mut p, r#"{"action":"resume"}"#);
    assert!(!err && text.contains("resumed"), "{text}");
    let bad = p
        .handle_mcp_line(r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"bilterm_restore","arguments":{"action":"zzz"}}}"#)
        .unwrap();
    assert!(bad.contains("status, now, all"), "{bad}");
}

#[test]
fn leader_chord_lowers_to_restore_all() {
    assert!(DEFAULT_LEADER_BINDINGS.iter().any(|(k, a)| *k == KeyCode::Insert && *a == Action::RestoreAll));
    assert_eq!(Action::RestoreAll.colon_form_or_summary(), ":restore all");
}
