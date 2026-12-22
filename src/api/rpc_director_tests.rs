use super::*;
use crate::api::http::RpcRequest;
use crate::api::http_web::api_route;
use tokio::sync::mpsc;

fn sample_tool_json(id: &str) -> JsonValue {
    JsonValue::parse(&format!(
        r#"{{"id":"{id}","label":"Custom","kind":"custom","match_argv":["{id}"],"match_titles":[],"match_env":[],"working_patterns":[],"blocked_patterns":[],"error_patterns":[],"approval_rules":[],"supports_osc133":false,"supports_resume":false}}"#
    ))
    .unwrap()
}

fn blocker_plane() -> (AutomationControlPlane, String, u64) {
    let mut p = AutomationControlPlane::new_headless(24, 80);
    let id = p.wm.active_pane_id();
    let session = p.wm.config().history_session.clone();
    p.wm.pane_mut(id)
        .unwrap()
        .process_pty_output(b"Do you want to proceed? [y/N]\r\n");
    let q = p
        .dispatch_method("director.queue", &JsonValue::obj([] as [(&str, JsonValue); 0]))
        .unwrap();
    let item = &q.get("items").and_then(JsonValue::as_array).unwrap()[0];
    let hash = parse_prompt_hash(item).unwrap();
    (p, format!("local:{session}:{id}"), hash)
}

#[test]
fn parse_target_key_validates_origins_and_ascii_digits() {
    assert_eq!(
        parse_target_key("local:main:2").unwrap(),
        ("local".into(), "main".into(), 2)
    );
    assert_eq!(
        parse_target_key("daemon:node2:main:3").unwrap(),
        ("daemon:node2".into(), "main".into(), 3)
    );
    for bad in [
        "",
        ":main:2",
        "local::2",
        "a:b",
        "local:main:xyz",
        "local:main:+2",
        "daemon:../evil:main:1",
        "daemon::main:1",
        "other:main:1",
    ] {
        assert!(parse_target_key(bad).is_err(), "expected err for {bad:?}");
    }
    assert!(parse_target(&JsonValue::obj([
        ("origin", JsonValue::String("daemon:../evil".into())),
        ("session", JsonValue::String("main".into())),
        ("pane_id", JsonValue::Number(1)),
    ]))
    .is_err());
    assert!(parse_prompt_hash(&JsonValue::obj([("prompt_hash", JsonValue::Number(-1))])).is_err());
}

#[test]
fn prompt_hash_above_i64_max_roundtrips_through_queue_inspect_advice_and_serde() {
    let (mut p, key, _) = blocker_plane();
    let pane_id = p.wm.active_pane_id();
    let session = p.wm.config().history_session.clone();
    let target_key = ("local".to_string(), session, pane_id);
    let big_hash: u64 = u64::MAX - 7;
    // Inject a snapshot whose hash exceeds i64::MAX to verify Inspect + serde round-trip.
    p.wm.director_mut()
        .snapshots
        .get_mut(&target_key)
        .unwrap()
        .prompt_hash = big_hash;

    let inspected = p
        .dispatch_method("director.inspect", &JsonValue::obj([("key", JsonValue::String(key.clone()))]))
        .unwrap();
    assert_eq!(
        inspected.get("prompt_hash").and_then(JsonValue::as_str),
        Some(big_hash.to_string().as_str())
    );
    let roundtripped: crate::wm::director::BlockerSnapshot =
        serde_json::from_str(&inspected.to_json_string()).unwrap();
    assert_eq!(roundtripped.prompt_hash, big_hash);

    let proposal = JsonValue::parse(
        r#"{"id":"a-big","rank":1,"action":{"send_choice":"y"},"payload":"y","confidence":0.95,"risk_class":"safe_read","rationale":"big","source":"adv","created_at_ms":1}"#,
    )
    .unwrap();
    p.dispatch_method(
        "director.advice.set",
        &JsonValue::obj([
            ("key", JsonValue::String(key)),
            ("prompt_hash", JsonValue::String(big_hash.to_string())),
            ("proposal", proposal),
        ]),
    )
    .unwrap();

    // Also test queue serialization conversion with a hash > i64::MAX.
    let raw_queue = serde_json::json!({
        "items": [serde_json::to_value(roundtripped).unwrap()],
        "daemons": {}
    })
    .to_string();
    let parsed = serde_to_json(serde_json::from_str(&raw_queue).unwrap());
    let q_hash = parsed.get("items").and_then(JsonValue::as_array).unwrap()[0]
        .get("prompt_hash")
        .and_then(JsonValue::as_str);
    assert_eq!(q_hash, Some(big_hash.to_string().as_str()));

    // Verify a real prompt whose fnv1a_prompt_hash > i64::MAX flows through live director.queue.
    let mut p2 = AutomationControlPlane::new_headless(24, 80);
    let id2 = p2.wm.active_pane_id();
    let s2 = p2.wm.config().history_session.clone();
    let mut found = None;
    for i in 0..64 {
        let text = format!("\x1b[2J\x1b[HDo you want to proceed? case-{i} [y/N]\r\n");
        p2.wm.pane_mut(id2).unwrap().process_pty_output(text.as_bytes());
        let (tail, _) = crate::wm::director::scanner::extract_prompt_tail(p2.wm.pane(id2).unwrap());
        let h = crate::wm::director::scanner::fnv1a_prompt_hash(
            &tail,
            &crate::wm::tool_registry::BlockerKind::ToolApproval,
        );
        if h > i64::MAX as u64 {
            found = Some(h);
            break;
        }
    }
    let live_hash = found.expect("expected a prompt with fnv1a_prompt_hash > i64::MAX");
    let q = p2
        .dispatch_method("director.queue", &JsonValue::obj([] as [(&str, JsonValue); 0]))
        .unwrap();
    let q_item = &q.get("items").and_then(JsonValue::as_array).unwrap()[0];
    assert_eq!(
        q_item.get("prompt_hash").and_then(JsonValue::as_str),
        Some(live_hash.to_string().as_str())
    );
    let key2 = format!("local:{s2}:{id2}");
    let insp2 = p2
        .dispatch_method("director.inspect", &JsonValue::obj([("key", JsonValue::String(key2.clone()))]))
        .unwrap();
    assert_eq!(
        insp2.get("prompt_hash").and_then(JsonValue::as_str),
        Some(live_hash.to_string().as_str())
    );
    let prop2 = JsonValue::parse(
        r#"{"id":"a-live","rank":1,"action":{"send_choice":"y"},"payload":"y","confidence":0.9,"risk_class":"safe_read","rationale":"live","source":"adv","created_at_ms":1}"#,
    )
    .unwrap();
    p2.dispatch_method(
        "director.advice.set",
        &JsonValue::obj([
            ("key", JsonValue::String(key2)),
            ("prompt_hash", JsonValue::String(live_hash.to_string())),
            ("proposal", prop2),
        ]),
    )
    .unwrap();
}

#[test]
fn rpc_enforces_echo_lock_prot_tool_id_and_allows_writable_unblock() {
    let (mut p, key, _) = blocker_plane();
    let pane_id = p.wm.active_pane_id();

    let bad_tool = p.dispatch_method(
        "tool.register",
        &JsonValue::obj([("tool", sample_tool_json("../bad"))]),
    );
    assert!(bad_tool.is_err(), "invalid tool_id must be rejected over RPC");

    // Writable non-locked pane succeeds on director.unblock.
    let ok = p
        .dispatch_method(
            "director.unblock",
            &JsonValue::obj([
                ("key", JsonValue::String(key.clone())),
                ("choice", JsonValue::String("y".into())),
            ]),
        )
        .unwrap();
    assert_eq!(ok.get("status").and_then(JsonValue::as_str), Some("sent"));
    assert_eq!(p.wm.pane(pane_id).unwrap().last_pty_write(), b"y\r");

    // !ECHO LOCK password pane refuses unforced unblock and batch_unblock.
    {
        let pane = p.wm.pane_mut(pane_id).unwrap();
        pane.process_pty_output(b"[sudo] password for root: ");
        pane.prompt_mut().running_command = Some("sudo ls".into());
        assert!(pane.is_injection_password_locked());
    }
    p.wm.refresh_director_snapshots(true);
    let echo_single = p
        .dispatch_method(
            "director.unblock",
            &JsonValue::obj([
                ("key", JsonValue::String(key.clone())),
                ("choice", JsonValue::String("pw".into())),
                ("force_echo_lock", JsonValue::Bool(false)),
            ]),
        )
        .unwrap_err();
    assert!(echo_single.contains("ECHO"), "{echo_single}");
    let echo_batch = p
        .dispatch_method(
            "director.batch_unblock",
            &JsonValue::obj([
                ("keys", JsonValue::Array(vec![JsonValue::String(key)])),
                ("choice", JsonValue::String("pw".into())),
            ]),
        )
        .unwrap_err();
    assert!(echo_batch.contains("ECHO"), "{echo_batch}");
}

#[test]
fn rpc_tool_and_director_roundtrip_and_security_guards() {
    let (mut p, key, hash) = blocker_plane();
    let pane_id = p.wm.active_pane_id();

    let reg = p
        .dispatch_method(
            "tool.register",
            &JsonValue::obj([("tool", sample_tool_json("rpc-tool"))]),
        )
        .unwrap();
    assert_eq!(reg.get("status").and_then(JsonValue::as_str), Some("registered"));
    assert!(p.dispatch_method("tool.list", &JsonValue::Null).unwrap().to_json_string().contains("rpc-tool"));
    assert_eq!(
        p.dispatch_method("tool.status", &JsonValue::Null)
            .unwrap()
            .get("runtime")
            .and_then(JsonValue::as_i64),
        Some(1)
    );
    p.dispatch_method(
        "tool.bind",
        &JsonValue::obj([
            ("tool_id", JsonValue::String("rpc-tool".into())),
            ("pane_id", JsonValue::Number(pane_id as i64)),
        ]),
    )
    .unwrap();
    p.dispatch_method(
        "tool.unbind",
        &JsonValue::obj([("pane_id", JsonValue::Number(pane_id as i64))]),
    )
    .unwrap();
    p.dispatch_method(
        "tool.unregister",
        &JsonValue::obj([("id", JsonValue::String("rpc-tool".into()))]),
    )
    .unwrap();

    let inspected = p
        .dispatch_method("director.inspect", &JsonValue::obj([("key", JsonValue::String(key.clone()))]))
        .unwrap();
    assert_eq!(inspected.get("pane_id").and_then(JsonValue::as_usize), Some(pane_id));

    let proposal = JsonValue::parse(
        r#"{"id":"a1","rank":1,"action":{"send_choice":"y"},"payload":"y","confidence":0.9,"risk_class":"safe_read","rationale":"ok","source":"adv","created_at_ms":1}"#,
    )
    .unwrap();
    p.dispatch_method(
        "director.advice.set",
        &JsonValue::obj([
            ("key", JsonValue::String(key.clone())),
            ("prompt_hash", JsonValue::String(hash.to_string())),
            ("proposal", proposal),
        ]),
    )
    .unwrap();

    p.dispatch_method(
        "director.snooze",
        &JsonValue::obj([
            ("key", JsonValue::String(key.clone())),
            ("secs", JsonValue::Number(60)),
        ]),
    )
    .unwrap();
    let q_hidden = p.dispatch_method("director.queue", &JsonValue::Null).unwrap();
    assert!(q_hidden.get("items").and_then(JsonValue::as_array).unwrap().is_empty());
    let q_all = p
        .dispatch_method(
            "director.queue",
            &JsonValue::obj([("include_snoozed", JsonValue::Bool(true))]),
        )
        .unwrap();
    assert_eq!(q_all.get("items").and_then(JsonValue::as_array).unwrap().len(), 1);

    // batch_unblock must refuse force_echo_lock: true.
    let batch_err = p
        .dispatch_method(
            "director.batch_unblock",
            &JsonValue::obj([
                ("keys", JsonValue::Array(vec![JsonValue::String(key.clone())])),
                ("choice", JsonValue::String("y".into())),
                ("force_echo_lock", JsonValue::Bool(true)),
            ]),
        )
        .unwrap_err();
    assert!(batch_err.contains("force_echo_lock"), "{batch_err}");

    // PROT (read_only) panes must refuse both unblock and batch_unblock.
    p.wm.pane_mut(pane_id).unwrap().set_read_only(true);
    let prot_err = p
        .dispatch_method(
            "director.unblock",
            &JsonValue::obj([
                ("key", JsonValue::String(key.clone())),
                ("choice", JsonValue::String("y".into())),
                ("force_echo_lock", JsonValue::Bool(true)),
            ]),
        )
        .unwrap_err();
    assert!(prot_err.contains("PROT"), "{prot_err}");
    let prot_batch = p
        .dispatch_method(
            "director.batch_unblock",
            &JsonValue::obj([
                ("keys", JsonValue::Array(vec![JsonValue::String(key)])),
                ("choice", JsonValue::String("y".into())),
            ]),
        )
        .unwrap_err();
    assert!(prot_batch.contains("PROT"), "{prot_batch}");
}

#[test]
fn no_host_ptys_daemon_refuses_director_unblock_and_batch_unblock() {
    let mut p = AutomationControlPlane::new_headless(24, 80).with_no_pty_daemon("stub");
    assert!(p.dispatch_method("tool.list", &JsonValue::Null).is_ok());
    assert!(p.dispatch_method("director.queue", &JsonValue::Null).is_ok());
    for m in ["director.unblock", "director.batch_unblock"] {
        let err = p.dispatch_method(m, &JsonValue::Null).unwrap_err();
        assert!(err.starts_with("no_host_ptys:"), "{m}: {err}");
    }
}

#[test]
fn mcp_exposes_tool_registry_and_director_tools() {
    let mut p = AutomationControlPlane::new_headless(24, 80);
    let list = p
        .handle_mcp_line(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#)
        .unwrap();
    assert!(list.contains("bilterm_tool_registry") && list.contains("bilterm_director"));

    let ok = p
        .handle_mcp_line(
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"bilterm_tool_registry","arguments":{"action":"status"}}}"#,
        )
        .unwrap();
    assert!(ok.contains("\"isError\":false") && ok.contains("total"), "{ok}");

    let bad = p
        .handle_mcp_line(
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"bilterm_director","arguments":{"action":"bogus"}}}"#,
        )
        .unwrap();
    assert!(bad.contains("invalid 'action' parameter"), "{bad}");
}

#[tokio::test]
async fn http_api_routes_cover_tools_and_director() {
    let (tx, mut rx) = mpsc::channel::<RpcRequest>(8);
    let (mut plane, key, hash) = blocker_plane();
    let pane_id = plane.wm.active_pane_id();
    let srv = tokio::spawn(async move {
        while let Some(req) = rx.recv().await {
            let res = plane.handle_jsonrpc_line(&req.line);
            let _ = req.reply.send(res);
        }
    });

    let (code, body) = api_route(&tx, "GET", "/api/tools", &[]).await;
    assert_eq!(code, 200, "{body}");
    assert!(body.contains("claude"), "{body}");

    let reg_body = format!(r#"{{"tool":{}}}"#, sample_tool_json("http-tool").to_json_string());
    let (code, body) = api_route(&tx, "POST", "/api/tools/register", reg_body.as_bytes()).await;
    assert_eq!(code, 200, "{body}");
    assert!(body.contains("registered"), "{body}");

    let bind_body = format!(r#"{{"tool_id":"http-tool","pane_id":{pane_id}}}"#);
    let (code, body) = api_route(&tx, "POST", "/api/tools/bind", bind_body.as_bytes()).await;
    assert_eq!(code, 200, "{body}");

    let (code, body) = api_route(&tx, "GET", "/api/tools/status", &[]).await;
    assert_eq!(code, 200, "{body}");
    assert!(body.contains("\"runtime\":1"), "{body}");

    let unbind_body = format!(r#"{{"pane_id":{pane_id}}}"#);
    let (code, body) = api_route(&tx, "POST", "/api/tools/unbind", unbind_body.as_bytes()).await;
    assert_eq!(code, 200, "{body}");
    let (code, body) = api_route(&tx, "POST", "/api/tools/unregister", br#"{"id":"http-tool"}"#).await;
    assert_eq!(code, 200, "{body}");

    let snooze_body = format!(r#"{{"key":"{key}","secs":120}}"#);
    let (code, body) = api_route(&tx, "POST", "/api/director/snooze", snooze_body.as_bytes()).await;
    assert_eq!(code, 200, "{body}");
    let (code, body) = api_route(&tx, "GET", "/api/director/queue?include_snoozed=false", &[]).await;
    assert_eq!(code, 200, "{body}");
    assert!(body.contains(r#""items":[]"#), "{body}");
    let (code, body) = api_route(&tx, "GET", "/api/director/queue?include_snoozed=true", &[]).await;
    assert_eq!(code, 200, "{body}");
    let (_origin, session, _) = parse_target_key(&key).unwrap();
    assert!(body.contains(&format!(r#""session":"{session}""#)), "{body}");

    let advice_body = format!(
        r#"{{"key":"{key}","prompt_hash":"{hash}","proposal":{{"id":"h1","rank":1,"action":{{"send_choice":"y"}},"payload":"y","confidence":0.8,"risk_class":"safe_read","rationale":"http","source":"adv","created_at_ms":1}}}}"#
    );
    let (code, body) = api_route(&tx, "POST", "/api/director/advice/set", advice_body.as_bytes()).await;
    assert_eq!(code, 200, "{body}");

    let unblock_body = format!(r#"{{"key":"{key}","choice":"y"}}"#);
    let (code, body) = api_route(&tx, "POST", "/api/director/unblock", unblock_body.as_bytes()).await;
    assert_eq!(code, 200, "{body}");
    assert!(body.contains("sent"), "{body}");

    let (code, _) = api_route(&tx, "POST", "/api/tools/register", b"[]").await;
    assert_eq!(code, 400);

    let (code, _) = api_route(&tx, "POST", "/api/tools", &[]).await;
    assert_eq!(code, 405);

    let (code, _) = api_route(&tx, "GET", "/api/director/unblock", &[]).await;
    assert_eq!(code, 405);

    let (code, _) = api_route(&tx, "POST", "/api/director/advice/set", b"{}").await;
    assert_eq!(code, 400);

    drop(tx);
    srv.await.unwrap();
}
