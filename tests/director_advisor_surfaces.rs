//! Integration parity & safety tests for Spec 3 (Pluggable Advisor Agent).

use std::time::Duration;

use bilterm::action::Action;
use bilterm::api::{AutomationControlPlane, AutomationEvent, JsonValue};
use bilterm::cli::{parse as parse_cli, CliEnv};
use bilterm::colon_command::parse_colon_command;
use bilterm::config::BiltermConfig;
use bilterm::pane::redact::scrub_lines;
use bilterm::wm::director::advisor::{
    build_advice_bundle, can_auto_accept, redact_inspect_snapshot, AdviceRecentContext,
};
use bilterm::wm::director::advisor_worker::run_advisor_cmd;
use bilterm::wm::director::op::DirectorOp;
use bilterm::wm::director::{AdviceAction, AdviceProposal, BlockerKind, BlockerSnapshot, RiskClass};
use bilterm::wm::WindowManager;

fn make_blocker(pane_id: usize, hash: u64, locked: bool, read_only: bool) -> BlockerSnapshot {
    BlockerSnapshot {
        origin: "local".into(),
        session: "main".into(),
        pane_id,
        pane_key: format!("local:main:{pane_id}"),
        coords: format!("D:(1,0,0,{pane_id})"),
        tool_id: Some("claude".into()),
        binding_kind: "auto".into(),
        state: "blocked".to_string(),
        blocker_kind: BlockerKind::ToolApproval,
        password_locked: locked,
        read_only,
        prompt_tail: vec![
            "Run tool?".into(),
            "PASSWORD=topsecret".into(),
            "1. Allow once".into(),
        ],
        prompt_hash: hash,
        parsed_choices: Vec::new(),
        blocked_since_ms: 100,
        snoozed_until_ms: None,
        advice: Vec::new(),
    }
}

#[test]
fn director_config_is_not_api_writable_and_validates() {
    let mut wm = WindowManager::new_headless(24, 80);
    wm.config_mut().api.allow_config_write = true;
    assert!(wm
        .config_write_denied(&Action::ConfigSet("director.advisor_cmd".into(), "[\"sh\"]".into()))
        .is_some());
    assert!(BiltermConfig::from_toml_str("[director]\nmax_concurrent_advisor = 2\n")
        .unwrap()
        .director
        .validate()
        .is_ok());
}

#[test]
fn stale_hash_and_echo_lock_enforced_across_rpc_mcp_cli_and_colon() {
    let mut plane = AutomationControlPlane::new_headless(24, 80);
    let target = ("local".to_string(), "main".to_string(), 1usize);
    plane.wm.director_mut().upsert_snapshot(make_blocker(1, 500, false, false));

    let set_params = JsonValue::parse(
        r#"{"target":"local:main:1","prompt_hash":999,"proposals":[{"id":"p1","rank":1,"action":{"send_choice":"1"},"payload":"1","confidence":0.8,"risk_class":"safe_read","rationale":"stale","source":"mcp:test","created_at_ms":10}]}"#,
    )
    .unwrap();
    let stale_res = plane.dispatch_method("director.advice.set", &set_params).unwrap();
    assert_eq!(stale_res.get("status").and_then(JsonValue::as_str), Some("stale_advice_ignored"));
    assert_eq!(stale_res.get("attached").and_then(JsonValue::as_bool), Some(false));
    assert_eq!(stale_res.get("count").and_then(JsonValue::as_usize), Some(0));
    assert!(plane.wm.director().snapshots().get(&target).unwrap().advice.is_empty());

    let fresh_params = JsonValue::parse(
        r#"{"target":"local:main:1","prompt_hash":500,"proposals":[{"id":"p1","rank":1,"action":{"send_choice":"1"},"payload":"1","confidence":0.95,"risk_class":"safe_read","rationale":"ok","source":"mcp:test","created_at_ms":10}]}"#,
    )
    .unwrap();
    let ok_res = plane.dispatch_method("director.advice.set", &fresh_params).unwrap();
    assert_eq!(ok_res.get("status").and_then(JsonValue::as_str), Some("advice_attached"));
    assert_eq!(ok_res.get("attached").and_then(JsonValue::as_bool), Some(true));
    assert_eq!(ok_res.get("count").and_then(JsonValue::as_usize), Some(1));
    assert_eq!(plane.wm.director().snapshots().get(&target).unwrap().advice.len(), 1);

    let mcp_req = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"bilterm_director","arguments":{"action":"advice_clear","target":"local:main:1"}}}"#;
    let resp = plane.handle_mcp_line(mcp_req).unwrap();
    assert!(resp.contains("cleared"), "unexpected MCP reply: {resp}");
    assert!(plane.wm.director().snapshots().get(&target).unwrap().advice.is_empty());

    // CLI & colon lowering parity
    let env = CliEnv::default();
    assert_eq!(
        parse_cli(
            &[
                "director".into(),
                "advice-set".into(),
                "local:main:1".into(),
                "--json".into(),
                r#"{"prompt_hash":500,"proposals":[]}"#.into(),
            ],
            &env,
        )
        .unwrap()
        .method,
        "director.advice.set"
    );
    assert_eq!(
        parse_cli(&["director".into(), "advice-clear".into(), "local:main:1".into()], &env)
            .unwrap()
            .method,
        "director.advice.clear"
    );
    assert_eq!(
        parse_cli(&["director".into(), "advice-request".into(), "local:main:1".into()], &env)
            .unwrap()
            .method,
        "director.advice.request"
    );
    assert!(matches!(
        parse_colon_command(":director advice accept"),
        Some(Ok(Action::Director(DirectorOp::AcceptTopAdvice)))
    ));
    assert!(matches!(
        parse_colon_command(":director advice copy"),
        Some(Ok(Action::Director(DirectorOp::CopyTopAdviceToReply)))
    ));
    assert!(matches!(
        parse_colon_command(":director advice request"),
        Some(Ok(Action::Director(DirectorOp::RequestAdvice { target: None })))
    ));

    // !ECHO lock exclusion
    let locked_snap = make_blocker(2, 600, true, false);
    assert!(build_advice_bundle(&locked_snap, AdviceRecentContext::default(), Vec::new()).is_none());
    assert_eq!(
        redact_inspect_snapshot(&locked_snap).prompt_tail,
        vec!["[redacted: !ECHO password prompt]"]
    );
    plane.wm.director_mut().upsert_snapshot(locked_snap);
    let req_res = plane
        .dispatch_method(
            "director.advice.request",
            &JsonValue::parse(r#"{"target":"local:main:2"}"#).unwrap(),
        )
        .unwrap();
    assert_eq!(req_res.get("status").and_then(JsonValue::as_str), Some("skipped_echo_lock"));

    // Scrubbing & destructive / secret-input gates
    let scrubbed = scrub_lines(&["ok".into(), "PASSWORD=secret".into()]);
    assert_eq!(scrubbed, vec!["ok", "[redacted]"]);
    let base_snap = make_blocker(1, 500, false, false);
    let destr = AdviceProposal {
        id: "d1".into(),
        rank: 1,
        action: AdviceAction::SendText("rm -rf /tmp/x".into()),
        payload: "rm -rf /tmp/x".into(),
        confidence: 0.9,
        risk_class: RiskClass::Destructive,
        rationale: "deletes files".into(),
        source: "mcp:test".into(),
        created_at_ms: 1,
    };
    assert!(!can_auto_accept(&base_snap, &destr));
    let secret = AdviceProposal {
        id: "s1".into(),
        rank: 1,
        action: AdviceAction::SendText("tok_secret".into()),
        payload: "tok_secret".into(),
        confidence: 0.9,
        risk_class: RiskClass::SecretInput,
        rationale: "enters secret".into(),
        source: "mcp:test".into(),
        created_at_ms: 1,
    };
    assert!(!can_auto_accept(&base_snap, &secret));

    // AutomationEvent JSON contract
    let ev = AutomationEvent::DirectorBlockerDetected {
        origin: "local".into(),
        session: "main".into(),
        pane_id: 1,
        tool_id: Some("claude".into()),
        blocker_kind: "ToolApproval".into(),
    };
    assert_eq!(
        ev.to_json().get("type").and_then(JsonValue::as_str),
        Some("director_blocker_detected")
    );
}

#[cfg(unix)]
#[tokio::test]
async fn advisor_cmd_receives_redacted_stdin_and_timeout_kills_process() {
    let snap = make_blocker(3, 888, false, false);
    let bundle = build_advice_bundle(&snap, AdviceRecentContext::default(), Vec::new()).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let captured = dir.path().join("bundle.json");
    let script = format!(
        "cat > '{}' && printf '%s' '{{\"proposals\":[]}}'",
        captured.display()
    );
    let cmd = vec!["sh".into(), "-c".into(), script];
    let res = run_advisor_cmd(&cmd, &bundle, Duration::from_secs(5), "cmd:sh").await.unwrap();
    assert!(res.is_empty());
    let body = std::fs::read_to_string(&captured).unwrap();
    assert!(!body.contains("topsecret"));
    assert!(body.contains("[redacted]"));

    let slow = vec!["sh".into(), "-c".into(), "sleep 30".into()];
    let err = run_advisor_cmd(&slow, &bundle, Duration::from_millis(200), "cmd:slow")
        .await
        .unwrap_err();
    assert!(err.contains("timed out"));
}

#[cfg(unix)]
#[tokio::test]
async fn host_tick_pumps_advisor_requests_and_applies_outcomes() {
    let mut plane = AutomationControlPlane::new_headless(24, 80);
    plane.wm.config_mut().director.advisor_cmd = vec![
        "sh".into(),
        "-c".into(),
        r#"cat >/dev/null && printf '%s' '{"proposals":[{"id":"ht1","rank":1,"action":{"send_choice":"1"},"payload":"1","confidence":0.9,"risk_class":"safe_read","rationale":"tick ok","source":"","created_at_ms":1}]}'"#.into(),
    ];
    plane.wm.config_mut().director.advisor_debounce_ms = 0;

    let target = ("local".to_string(), "main".to_string(), 1usize);
    plane.wm.director_mut().upsert_snapshot(make_blocker(1, 777, false, false));
    plane
        .dispatch_method(
            "director.advice.request",
            &JsonValue::parse(r#"{"target":"local:main:1"}"#).unwrap(),
        )
        .unwrap();

    // First tick spawns worker and pumps the queued request.
    plane.host_tick();

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        plane.host_tick();
        if !plane.wm.director().snapshots().get(&target).unwrap().advice.is_empty() {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for host_tick to drain AdvisorOutcome"
        );
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    let top = &plane.wm.director().snapshots().get(&target).unwrap().advice[0];
    assert_eq!(top.id, "ht1");
    assert_eq!(top.rationale, "tick ok");
}
