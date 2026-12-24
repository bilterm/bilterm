//! Tests for `on` forwarding and host-prefixed selectors.

use super::super::json::JsonValue;
use super::super::rpc::AutomationControlPlane;
use crate::wm::WindowManager;

fn plane() -> AutomationControlPlane {
    AutomationControlPlane::new(WindowManager::new_headless(80, 24), ratatui::layout::Rect::new(0, 0, 80, 24))
}

fn rpc(p: &mut AutomationControlPlane, method: &str, params: &str) -> Result<String, String> {
    let line = format!("{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"{method}\",\"params\":{params}}}");
    let v = JsonValue::parse(&p.handle_jsonrpc_line_with_peer(&line, None)).unwrap();
    match v.get("result") {
        Some(r) => Ok(r.to_json_string()),
        None => Err(v.get("error").and_then(|e| e.get("message")).and_then(JsonValue::as_str).unwrap().to_string()),
    }
}

/// Links `a` and `b` (tag `gpu`) to the echoing fake remote, `dead` to nothing; write gate open.
#[cfg(unix)]
async fn linked(dir: &std::path::Path) -> AutomationControlPlane {
    let fake = crate::hosts::test_support::echo_remote(dir);
    let mut p = plane();
    p.wm.config_mut().api.allow_config_write = true;
    for (name, template) in [("a", fake.as_str()), ("b", fake.as_str()), ("dead", "/nonexistent/fake {dest}")] {
        p.wm.host_links_mut().connect_with_template(name, template, crate::hosts::LinkConfig::default()).unwrap();
        if name != "dead" {
            let mut profile = crate::remote::RemoteHostProfile::new(name, name);
            profile.tags = vec!["gpu".into()];
            p.wm.config_mut().remotes.insert(name.into(), profile);
        }
    }
    for _ in 0..200 {
        if p.wm.host_links().snapshots().iter().filter(|s| s.state == "up").count() == 2 {
            return p;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("fake links never came up");
}

/// The request the fake remote saw, from its echoed reply.
#[cfg(unix)]
fn seen(reply: &str) -> (String, String) {
    let v = JsonValue::parse(reply).unwrap();
    let req = v.get("saw").unwrap_or_else(|| panic!("{reply}"));
    (req.get("method").and_then(JsonValue::as_str).unwrap().to_string(), req.get("params").unwrap().to_json_string())
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn on_forwards_to_one_host_or_a_tag() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = linked(dir.path()).await;
    let one = rpc(&mut p, "workspace.status", r#"{"on":"a","x":1,"from_pane":7}"#).unwrap();
    assert_eq!(seen(&one), ("workspace.status".into(), r#"{"x":1}"#.into()), "`on` and the local `from_pane` stay here");
    let tag = rpc(&mut p, "workspace.status", r#"{"on":"@gpu"}"#).unwrap();
    assert!(tag.starts_with(r#"{"results":[{"host":"a","ok":true,"result":"#) && tag.contains(r#""host":"b""#), "{tag}");
    let failed = rpc(&mut p, "x.boom", r#"{"on":"@gpu"}"#).unwrap();
    assert!(failed.contains(r#"{"error":"bad boom","host":"a","ok":false}"#), "{failed}");
    // `ui.repaint` needs no PTY, `pane.send` does: forwarding happens before local checks.
    assert!(rpc(&mut p, "pane.send", r#"{"on":"a","text":"hi","selector":"@claude"}"#).unwrap().contains("@claude"));
    let err = rpc(&mut p, "x.boom", r#"{"on":"a"}"#).unwrap_err();
    assert!(err.contains("bad boom"), "{err}");
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn host_prefixed_selectors_forward_and_local_ones_do_not() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = linked(dir.path()).await;
    let forwarded = |p: &mut AutomationControlPlane, m: &str, params: &str| seen(&rpc(p, m, params).unwrap()).1;
    assert_eq!(forwarded(&mut p, "pane.send", r#"{"selector":"a:w1:p2","text":"x"}"#), r#"{"selector":"w1:p2","text":"x"}"#);
    assert_eq!(forwarded(&mut p, "pane.read", r#"{"selector":"a"}"#), "{}");
    assert_eq!(forwarded(&mut p, "pane.read", r#"{"pane_id":"a:2"}"#), r#"{"pane_id":2}"#);
    assert_eq!(forwarded(&mut p, "agent.prompt", r#"{"selector":"a:@claude","text":"x","from_pane":1}"#), r#"{"selector":"@claude","text":"x"}"#);
    assert_eq!(forwarded(&mut p, "coords.resolve", r#"{"coord":"a:d0:w1:main:y2"}"#), r#"{"coord":"d0:w1:main:y2"}"#);
    let tag = rpc(&mut p, "pane.read", r#"{"selector":"@GPU:p1"}"#).unwrap();
    assert!(tag.starts_with(r#"{"results":[{"host":"a""#), "{tag}");

    // A down link is still a host: never silently resolved on this machine.
    let down = rpc(&mut p, "pane.read", r#"{"selector":"dead:p1"}"#).unwrap_err();
    assert!(down.contains("dead"), "{down}");

    // Local selectors behave as before: same answer with and without links.
    let mut bare = plane();
    for params in [r#"{}"#, r#"{"selector":"w1:p1"}"#, r#"{"selector":"p1"}"#, r#"{"selector":"@focused"}"#] {
        assert_eq!(rpc(&mut p, "pane.read", params), rpc(&mut bare, "pane.read", params), "{params}");
    }
    for params in [r#"{"selector":"@nobody"}"#, r#"{"selector":"@idle"}"#, r#"{"selector":"-x"}"#] {
        assert_eq!(rpc(&mut p, "pane.read", params), rpc(&mut bare, "pane.read", params), "{params}");
    }
    // A mistyped host is resolved locally and says which selector failed.
    let typo = rpc(&mut p, "pane.read", r#"{"selector":"aa:w1:p2"}"#).unwrap_err();
    assert!(typo.contains("aa:w1:p2"), "{typo}");

    let keys = rpc(&mut p, "pane.send_keys", r#"{"selector":"a:p2","keys":"enter"}"#).unwrap_err();
    assert!(keys.contains("bytes") && keys.contains("on"), "{keys}");
    assert_eq!(forwarded(&mut p, "pane.send_keys", r#"{"selector":"a:p2","hex":"0d"}"#), r#"{"hex":"0d","selector":"p2"}"#);

    // The write gate covers rewritten selectors too.
    p.wm.config_mut().api.allow_config_write = false;
    let denied = rpc(&mut p, "pane.read", r#"{"selector":"a:p1"}"#).unwrap_err();
    assert!(denied.contains("allow_config_write"), "{denied}");
}

#[test]
fn on_is_refused_where_it_must_be() {
    let mut p = plane();
    let gated = rpc(&mut p, "workspace.status", r#"{"on":"box"}"#).unwrap_err();
    assert!(gated.contains("no host link named box (see :hosts list)"), "{gated}");
    p.wm.config_mut().api.allow_config_write = true;
    for (params, want) in [
        (r#"{"on":"box"}"#, "no host link named box"),
        (r#"{"on":"@none"}"#, "no host links tagged @none"),
        (r#"{"on":5}"#, "'on' must be"),
        (r#"{"on":true}"#, "'on' must be"),
        (r#"{"on":"bad name"}"#, "name"),
        (r#"{"on":""}"#, "name"),
    ] {
        let err = rpc(&mut p, "workspace.status", params).unwrap_err();
        assert!(err.to_lowercase().contains(want), "{params}: {err}");
    }
    for method in ["hosts.list", "hosts.call", "hosts.result"] {
        let err = rpc(&mut p, method, r#"{"on":"@gpu"}"#).unwrap_err();
        assert!(err.contains("cannot be forwarded"), "{method}: {err}");
    }
    // `window.float` already has a boolean `on`.
    assert!(rpc(&mut p, "window.float", r#"{"on":false}"#).is_ok());
    assert!(rpc(&mut p, "workspace.status", r#"{"on":null}"#).is_ok());
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn forwarding_needs_the_write_gate() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = linked(dir.path()).await;
    p.wm.config_mut().api.allow_config_write = false;
    for params in [r#"{"on":"a"}"#, r#"{"on":"@gpu"}"#] {
        let err = rpc(&mut p, "workspace.status", params).unwrap_err();
        assert!(err.contains("allow_config_write"), "{err}");
    }
}

#[test]
fn a_waiting_call_with_on_is_never_parked_locally() {
    let p = plane();
    let params = |s: &str| JsonValue::parse(s).unwrap();
    assert!(p.forwards("agent.wait", &params(r#"{"on":"a"}"#)));
    assert!(p.forwards("agent.events", &params(r#"{"on":"a"}"#)));
    assert!(!p.forwards("agent.wait", &params(r#"{"name":"x"}"#)));
}

#[test]
fn mcp_tools_accept_on() {
    let tools = AutomationControlPlane::mcp_tools_list().to_json_string();
    assert!(tools.contains("Host link name or @tag"), "schema");
    let mut p = plane();
    p.wm.config_mut().api.allow_config_write = true;
    let out = p.handle_mcp_line(r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"bilterm_workspace_status","arguments":{"on":"box"}}}"#).unwrap();
    assert!(out.contains("no host link named box"), "{out}");
}
