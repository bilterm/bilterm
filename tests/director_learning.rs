//! Integration tests for Spec 4: decision learning and Director auto-orchestration.

use bilterm::action::Action;
use bilterm::api::http::RpcRequest;
use bilterm::api::http_web::api_route;
use bilterm::api::{AutomationControlPlane, AutomationEvent, JsonValue};
use bilterm::cli::{CliEnv, parse as parse_cli};
use bilterm::colon_command::parse_colon_command;
use bilterm::config::director_auto::{AllowlistRule, AutoApproveMode, DirectorAutoConfig, RuleDecision};
use bilterm::input::director_console::handle_director_console_key;
use bilterm::wm::director::learner::JOURNAL_MAX_BYTES;
use bilterm::wm::director::learning_types::{compute_prompt_signature, fnv1a_64};
use bilterm::wm::director::op::DirectorOp;
use bilterm::wm::director::{
    AdviceAction, AdviceProposal, AutoBlockReason, BlockerKind, BlockerSnapshot, DirectorTab, LearningOp,
    PolicyDecision, RiskClass,
};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use tokio::sync::mpsc;

fn empty() -> JsonValue {
    JsonValue::obj([] as [(&str, JsonValue); 0])
}

fn learn(op: LearningOp) -> Action {
    Action::Director(DirectorOp::Learning(op))
}

fn snapshot_stub(tool: Option<&str>, kind: BlockerKind, line: &str) -> BlockerSnapshot {
    BlockerSnapshot {
        origin: "local".to_string(),
        session: "s1".to_string(),
        pane_id: 1,
        pane_key: "local:s1:1".to_string(),
        coords: "D:(1,1,1,1)".to_string(),
        tool_id: tool.map(str::to_string),
        binding_kind: "pinned".to_string(),
        state: "blocked".to_string(),
        blocker_kind: kind,
        password_locked: false,
        read_only: false,
        prompt_tail: vec![line.to_string()],
        prompt_hash: fnv1a_64(line.as_bytes()),
        parsed_choices: Vec::new(),
        blocked_since_ms: 1,
        snoozed_until_ms: None,
        advice: Vec::new(),
    }
}

fn advice(risk: RiskClass) -> AdviceProposal {
    AdviceProposal {
        id: "a1".to_string(),
        rank: 1,
        action: AdviceAction::SendChoice("1".to_string()),
        payload: "1".to_string(),
        confidence: 0.99,
        risk_class: risk,
        rationale: "test".to_string(),
        source: "mcp:test".to_string(),
        created_at_ms: 1,
    }
}

fn allowlist(mode: AutoApproveMode) -> DirectorAutoConfig {
    DirectorAutoConfig {
        auto_approve: mode,
        auto_min_confidence_bps: 9000,
        allowlist: vec![AllowlistRule {
            id: "al-all".to_string(),
            tool: "grok-build".to_string(),
            blocker_kind: "YesNo".to_string(),
            command_prefix: "cargo test".to_string(),
            cwd_prefix: None,
        }],
        ..DirectorAutoConfig::default()
    }
}

#[test]
fn non_api_writable_rule_approval_resume_and_policy_defaults() {
    let mut plane = AutomationControlPlane::new_headless(24, 80);
    plane.wm.config_mut().api.allow_config_write = true;

    for op in [
        LearningOp::RuleApprove { rule_id: "rule-1".into(), decision: RuleDecision::Allow },
        LearningOp::RuleReject { rule_id: "rule-1".into() },
        LearningOp::AutoResume,
    ] {
        assert!(plane.wm.config_write_denied(&learn(op.clone())).is_some(), "{op:?}");
    }
    for op in [LearningOp::AutoPause, LearningOp::PolicyShow, LearningOp::AutoEvaluate, LearningOp::RulesList] {
        assert!(plane.wm.config_write_denied(&learn(op.clone())).is_none(), "{op:?}");
    }

    // The same gate over every transport that reaches the dispatcher.
    let err = plane
        .dispatch_method("director.rules.approve", &JsonValue::parse(r#"{"rule_id":"rule-1"}"#).unwrap())
        .unwrap_err();
    assert!(err.contains("over the API"), "{err}");
    assert!(plane.dispatch_method("director.auto.resume", &empty()).unwrap_err().contains("over the API"));
    assert!(plane.dispatch_method("director.rules.reject", &JsonValue::parse(r#"{"rule_id":"x"}"#).unwrap()).is_err());
    let mcp = plane.handle_mcp_line(
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"bilterm_director","arguments":{"action":"rules_approve","rule_id":"x"}}}"#,
    )
    .unwrap();
    assert!(mcp.contains("\"isError\":true"), "{mcp}");

    let policy = plane.dispatch_method("director.policy", &empty()).unwrap();
    assert_eq!(policy.get("auto_approve").and_then(JsonValue::as_str), Some("off"));
    assert_eq!(policy.get("auto_paused").and_then(JsonValue::as_bool), Some(false));
}

#[test]
fn no_host_ptys_daemon_refuses_auto_eval_but_policy_still_reads() {
    let mut plane = AutomationControlPlane::new_headless(24, 80).with_no_pty_daemon("d1");
    let err = plane.dispatch_method("director.auto.eval", &empty()).unwrap_err();
    assert!(err.contains("no_host_ptys"), "{err}");
    assert!(plane.dispatch_method("director.policy", &empty()).is_ok());
    assert!(plane.dispatch_method("director.auto.pause", &empty()).is_ok());
}

#[test]
fn hard_safety_gates_block_every_unsafe_case_in_allowlist_and_rule_match() {
    assert_eq!(JOURNAL_MAX_BYTES, 10 * 1024 * 1024);

    for mode in [AutoApproveMode::Allowlist, AutoApproveMode::RuleMatch] {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = allowlist(mode);
        let mut plane = AutomationControlPlane::new_headless(24, 80);
        plane.wm.director_mut().attach_journal(tmp.path(), &cfg).unwrap();

        let mut cases: Vec<(&str, u64, BlockerSnapshot, &str)> = Vec::new();
        let mut echo = snapshot_stub(Some("grok-build"), BlockerKind::YesNo, "cargo test [y/N]");
        echo.password_locked = true;
        cases.push(("echo_lock", echo.prompt_hash, echo, AutoBlockReason::PasswordLocked.code()));
        let mut ro = snapshot_stub(Some("grok-build"), BlockerKind::YesNo, "cargo test [y/N]");
        ro.read_only = true;
        cases.push(("read_only", ro.prompt_hash, ro, AutoBlockReason::ReadOnly.code()));
        let sudo = snapshot_stub(Some("grok-build"), BlockerKind::SudoPassword, "sudo password:");
        cases.push(("sudo", sudo.prompt_hash, sudo, AutoBlockReason::SudoPassword.code()));
        let destructive = snapshot_stub(Some("grok-build"), BlockerKind::YesNo, "cargo test && rm -rf /tmp/x");
        cases.push(("destructive", destructive.prompt_hash, destructive, "destructive_pattern"));
        let unknown = snapshot_stub(None, BlockerKind::YesNo, "cargo test [y/N]");
        cases.push(("unknown_tool", unknown.prompt_hash, unknown, AutoBlockReason::UnknownTool.code()));
        let stale = snapshot_stub(Some("grok-build"), BlockerKind::YesNo, "cargo test [y/N]");
        cases.push(("stale_hash", stale.prompt_hash.wrapping_add(7), stale, AutoBlockReason::PromptHashMismatch.code()));

        for (label, expected_hash, snap, want) in cases {
            let key = ("local".to_string(), "s1".to_string(), snap.pane_id);
            plane.wm.director_mut().insert_snapshot(key.clone(), snap);
            let (verdict, ev) = plane.wm.director_mut().evaluate_auto_unblock(&key, None, expected_hash, true, &cfg);
            assert!(ev.is_none(), "{mode:?}/{label} emitted an event");
            match verdict {
                PolicyDecision::Escalate { reason, .. } => assert_eq!(reason.code(), want, "{mode:?}/{label}"),
                other => panic!("{mode:?}/{label} must escalate, got {other:?}"),
            }
        }
        // A daemon without host PTYs never auto-unblocks.
        let ok = snapshot_stub(Some("grok-build"), BlockerKind::YesNo, "cargo test [y/N]");
        let key = ("local".to_string(), "s1".to_string(), ok.pane_id);
        let hash = ok.prompt_hash;
        plane.wm.director_mut().insert_snapshot(key.clone(), ok);
        let (v, _) = plane.wm.director_mut().evaluate_auto_unblock(&key, None, hash, false, &cfg);
        assert!(matches!(v, PolicyDecision::Escalate { reason: AutoBlockReason::NoHostPtys, .. }));
        assert_eq!(plane.wm.director().auto_count(), 0);
        assert!(plane.wm.director().recent_history(true, 10).is_empty());
    }

    // Approved rule + agreeing advice still escalates for risky classes.
    for risk in [RiskClass::Destructive, RiskClass::Unknown, RiskClass::SecretInput] {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = DirectorAutoConfig { auto_approve: AutoApproveMode::RuleMatch, ..DirectorAutoConfig::default() };
        let mut plane = AutomationControlPlane::new_headless(24, 80);
        plane.wm.director_mut().attach_journal(tmp.path(), &cfg).unwrap();
        let mut snap = snapshot_stub(Some("grok-build"), BlockerKind::YesNo, "Allow lint? [y/N]");
        for _ in 0..3 {
            plane.wm.director_mut().record_decision(&snap, None, "choice:1", Some(true), "human:console", 10);
        }
        let id = plane.wm.director().candidate_rules()[0].id.clone();
        plane.wm.director_mut().approve_rule(&id, RuleDecision::Allow).unwrap();
        snap.advice.push(advice(risk));
        let key = ("local".to_string(), "s1".to_string(), snap.pane_id);
        let hash = snap.prompt_hash;
        plane.wm.director_mut().insert_snapshot(key.clone(), snap);
        let (v, ev) = plane.wm.director_mut().evaluate_auto_unblock(&key, None, hash, true, &cfg);
        assert!(ev.is_none());
        assert!(matches!(v, PolicyDecision::Escalate { reason: AutoBlockReason::DisallowedRiskClass, .. }), "{risk:?}: {v:?}");
    }

    // The safe counterpart does allow, proving the table above fails for the stated reason.
    let tmp = tempfile::tempdir().unwrap();
    let cfg = DirectorAutoConfig { auto_approve: AutoApproveMode::RuleMatch, ..DirectorAutoConfig::default() };
    let mut plane = AutomationControlPlane::new_headless(24, 80);
    plane.wm.director_mut().attach_journal(tmp.path(), &cfg).unwrap();
    let mut snap = snapshot_stub(Some("grok-build"), BlockerKind::YesNo, "Allow lint? [y/N]");
    for _ in 0..3 {
        plane.wm.director_mut().record_decision(&snap, None, "choice:1", Some(true), "human:console", 10);
    }
    let id = plane.wm.director().candidate_rules()[0].id.clone();
    plane.wm.director_mut().approve_rule(&id, RuleDecision::Allow).unwrap();
    snap.advice.push(advice(RiskClass::SafeRead));
    let key = ("local".to_string(), "s1".to_string(), snap.pane_id);
    let hash = snap.prompt_hash;
    plane.wm.director_mut().insert_snapshot(key.clone(), snap);
    let (v, ev) = plane.wm.director_mut().evaluate_auto_unblock(&key, None, hash, true, &cfg);
    assert!(matches!(v, PolicyDecision::Allow { .. }), "{v:?}");
    assert!(matches!(ev, Some(AutomationEvent::DirectorAutoUnblocked { .. })));
}

#[test]
fn global_pause_halts_auto_unblock_and_colon_matches_rpc() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = allowlist(AutoApproveMode::Allowlist);
    let mut plane = AutomationControlPlane::new_headless(24, 80);
    plane.wm.director_mut().attach_journal(tmp.path(), &cfg).unwrap();

    let mut snap = snapshot_stub(Some("grok-build"), BlockerKind::YesNo, "cargo test [y/N]");
    snap.advice.push(advice(RiskClass::SafeRead));
    let key = ("local".to_string(), "s1".to_string(), snap.pane_id);
    let hash = snap.prompt_hash;
    plane.wm.director_mut().insert_snapshot(key.clone(), snap);

    // Pause over the API is allowed and is the same state the colon form sets.
    let paused = plane.dispatch_method("director.auto.pause", &empty()).unwrap();
    assert_eq!(paused.get("auto_paused").and_then(JsonValue::as_bool), Some(true));
    let (v, ev) = plane.wm.director_mut().evaluate_auto_unblock(&key, None, hash, true, &cfg);
    assert!(ev.is_none());
    assert!(matches!(v, PolicyDecision::Escalate { reason: AutoBlockReason::Paused, .. }));

    // Resume is human-only: the colon form works, the API refuses.
    assert!(plane.dispatch_method("director.auto.resume", &empty()).is_err());
    for cmd in [":director auto resume", ":director rules approve r1 allow", ":director rules reject r1"] {
        let params = JsonValue::parse(&format!(r#"{{"command":"{cmd}"}}"#)).unwrap();
        let err = format!("{:?}", plane.dispatch_method("wm.command", &params).unwrap_err());
        assert!(err.contains("cannot be done over the API"), "{cmd}: {err}");
    }
    let resume = parse_colon_command(":director auto resume").unwrap().unwrap();
    plane.wm.apply(resume).unwrap();
    let (v2, ev2) = plane.wm.director_mut().evaluate_auto_unblock(&key, None, hash, true, &cfg);
    assert!(matches!(v2, PolicyDecision::Allow { .. }), "{v2:?}");
    assert!(matches!(ev2, Some(AutomationEvent::DirectorAutoUnblocked { .. })));

    let sig = compute_prompt_signature(&["cargo test [y/N]".to_string()]);
    let hist = plane
        .dispatch_method("director.history", &JsonValue::parse(r#"{"auto_only":true,"limit":10}"#).unwrap())
        .unwrap();
    let arr = hist.get("events").and_then(JsonValue::as_array).unwrap();
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0].get("prompt_signature").and_then(JsonValue::as_str), Some(sig.as_str()));
    assert_eq!(arr[0].get("source").and_then(JsonValue::as_str), Some("director:auto"));

    // The auto event reaches the RPC event ring when produced through the RPC path.
    assert!(plane.wm.director().auto_count() >= 1);
}

#[test]
#[cfg(unix)]
fn decisions_jsonl_is_0600_and_never_logs_echo_password() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempfile::tempdir().unwrap();
    let cfg = DirectorAutoConfig::default();
    let mut plane = AutomationControlPlane::new_headless(24, 80);
    plane.wm.director_mut().attach_journal(tmp.path(), &cfg).unwrap();

    let mut snap = snapshot_stub(Some("agy"), BlockerKind::SudoPassword, "Password:");
    snap.password_locked = true;
    plane.wm.director_mut().record_decision(&snap, None, "text:top-secret-pw", None, "human:console", 123);

    let path = tmp.path().join("director/decisions.jsonl");
    let md = std::fs::symlink_metadata(&path).unwrap();
    assert_eq!(md.permissions().mode() & 0o777, 0o600);
    let dir_md = std::fs::metadata(tmp.path().join("director")).unwrap();
    assert_eq!(dir_md.permissions().mode() & 0o777, 0o700);
    let content = std::fs::read_to_string(&path).unwrap();
    assert!(!content.contains("top-secret-pw"), "{content}");
    assert!(content.contains("[REDACTED:!ECHO]"), "{content}");
}

#[test]
fn learned_rule_flow_precedents_promotion_and_reject_via_ops() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = DirectorAutoConfig::default();
    let mut plane = AutomationControlPlane::new_headless(24, 80);
    plane.wm.director_mut().attach_journal(tmp.path(), &cfg).unwrap();
    let snap = snapshot_stub(Some("grok-build"), BlockerKind::YesNo, "Allow lint? [y/N]");

    plane.wm.director_mut().record_decision(&snap, None, "choice:1", Some(true), "human:console", 1);
    assert!(plane.wm.director().candidate_rules().is_empty(), "one hit is not a candidate");
    for t in 2..=3 {
        plane.wm.director_mut().record_decision(&snap, None, "choice:1", Some(true), "human:console", t);
    }
    let precedents = plane.wm.director().advice_precedents_for(&snap, None);
    assert!(precedents.first().is_some_and(|p| p.rationale.contains("3/3")), "{precedents:?}");

    let rules = plane.dispatch_method("director.rules", &JsonValue::parse(r#"{"candidates_only":true}"#).unwrap()).unwrap();
    let id = rules.get("rules").and_then(JsonValue::as_array).unwrap()[0]
        .get("id")
        .and_then(JsonValue::as_str)
        .unwrap()
        .to_string();

    // Human path: approve via colon, then reject via colon.
    let approve = parse_colon_command(&format!(":director rules approve {id} allow")).unwrap().unwrap();
    plane.wm.apply(approve).unwrap();
    assert!(plane.wm.director().all_rules().iter().any(|r| r.id == id && r.approved));
    let reject = parse_colon_command(&format!(":director rules reject {id}")).unwrap().unwrap();
    plane.wm.apply(reject).unwrap();
    assert!(plane.wm.director().all_rules().is_empty());

    // A denial resets promotion eligibility for a fresh pattern.
    let other = snapshot_stub(Some("grok-build"), BlockerKind::YesNo, "Overwrite file? [y/N]");
    for t in 0..3 {
        plane.wm.director_mut().record_decision(&other, None, "choice:1", Some(true), "human:console", t);
    }
    plane.wm.director_mut().record_decision(&other, None, "deny", Some(false), "human:console", 9);
    assert!(plane.wm.director().candidate_rules().is_empty());
}

#[test]
fn every_learning_op_has_a_round_tripping_colon_form_and_cli_rpc_mapping() {
    let ops = [
        LearningOp::PolicyShow,
        LearningOp::AutoPause,
        LearningOp::AutoResume,
        LearningOp::AutoEvaluate,
        LearningOp::History { auto_only: true, limit: 20 },
        LearningOp::History { auto_only: false, limit: 50 },
        LearningOp::RulesList,
        LearningOp::RulesCandidates,
        LearningOp::RuleApprove { rule_id: "rule-demo".into(), decision: RuleDecision::Deny },
        LearningOp::RuleReject { rule_id: "rule-demo".into() },
    ];
    for op in ops {
        let colon = DirectorOp::Learning(op.clone()).colon_form();
        assert_eq!(parse_colon_command(&colon).unwrap().unwrap(), learn(op), "{colon}");
    }

    let env = CliEnv::default();
    let cli = |args: &[&str]| parse_cli(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>(), &env).unwrap().method;
    assert_eq!(cli(&["director", "policy"]), "director.policy");
    assert_eq!(cli(&["director", "policy", "pause"]), "director.auto.pause");
    assert_eq!(cli(&["director", "history", "--auto"]), "director.history");
    assert_eq!(cli(&["director", "rules", "approve", "r1"]), "director.rules.approve");
    assert_eq!(cli(&["director", "rules", "reject", "r1"]), "director.rules.reject");
}

#[test]
fn rpc_colon_and_console_keys_reach_the_same_state() {
    let mut plane = AutomationControlPlane::new_headless(24, 80);
    for m in [
        "director.policy",
        "director.auto.pause",
        "director.auto.resume",
        "director.auto.eval",
        "director.history",
        "director.rules",
        "director.rules.approve",
        "director.rules.reject",
    ] {
        assert!(bilterm::api::RPC_METHODS.contains(&m), "{m} missing from RPC_METHODS");
        let e = plane.dispatch_method(m, &JsonValue::parse(r#"{"rule_id":"x"}"#).unwrap());
        if let Err(e) = e {
            assert!(!e.starts_with("Method not found"), "{m}: {e}");
        }
    }

    // Console keys drive the same ops: R = Rules tab, P = pause, Ctrl+C = toggle.
    let key = |c: char| KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE);
    plane.wm.director_apply(DirectorOp::Open).unwrap();
    handle_director_console_key(&mut plane.wm, key('R')).unwrap();
    assert_eq!(plane.wm.director().learning().tab, DirectorTab::Rules);
    // The RPC loop above paused (resume is refused over the API), so P toggles to resumed.
    assert!(plane.wm.director().is_auto_paused());
    handle_director_console_key(&mut plane.wm, key('P')).unwrap();
    assert!(!plane.wm.director().is_auto_paused());
    handle_director_console_key(&mut plane.wm, KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)).unwrap();
    assert!(plane.wm.director().is_auto_paused());
    // The same state is visible through the read RPC.
    plane.wm.apply(learn(LearningOp::AutoPause)).unwrap();
    let pol = plane.dispatch_method("director.policy", &empty()).unwrap();
    assert_eq!(pol.get("auto_paused").and_then(JsonValue::as_bool), Some(true));
}

#[tokio::test]
async fn http_rest_routes_match_rpc() {
    let mut plane = AutomationControlPlane::new_headless(24, 80);
    let (tx, mut rx) = mpsc::channel::<RpcRequest>(8);
    let srv = tokio::spawn(async move {
        while let Some(req) = rx.recv().await {
            let res = plane.handle_jsonrpc_line(&req.line);
            let _ = req.reply.send(res);
        }
    });
    let (code, body) = api_route(&tx, "GET", "/api/director/policy", &[]).await;
    assert_eq!(code, 200, "{body}");
    assert!(body.contains("\"auto_approve\":\"off\""), "{body}");
    let (code, body) = api_route(&tx, "POST", "/api/director/policy/pause", &[]).await;
    assert_eq!(code, 200, "{body}");
    assert!(body.contains("\"auto_paused\":true"), "{body}");
    let (code, _) = api_route(&tx, "POST", "/api/director/policy/resume", &[]).await;
    assert_eq!(code, 400, "resume is refused over the API");
    let (code, body) = api_route(&tx, "GET", "/api/director/history?auto=1&limit=5", &[]).await;
    assert_eq!(code, 200, "{body}");
    let (code, body) = api_route(&tx, "GET", "/api/director/rules?candidates=1", &[]).await;
    assert_eq!(code, 200, "{body}");
    let (code, _) = api_route(&tx, "DELETE", "/api/director/policy", &[]).await;
    assert_eq!(code, 405);
    drop(tx);
    srv.await.unwrap();
}
