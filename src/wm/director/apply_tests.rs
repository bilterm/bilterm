use super::*;
use crate::action::Action;
use crate::config::tools::ToolConfigEntry;
use crate::wm::director::types::{AdviceAction, AdviceProposal, PromptChoice};
use crate::wm::tool_registry::{
    ApprovalRule, BlockerKind, PromptChoiceTemplate, RiskClass, ToolDescriptor, ToolKind,
};
use crate::wm::window_manage::BackgroundSessionState;

fn blocked_snap(session: &str, pane_id: PaneId, pane_key: String, read_only: bool, password_locked: bool) -> BlockerSnapshot {
    BlockerSnapshot {
        origin: "local".into(),
        session: session.to_string(),
        pane_id,
        pane_key,
        coords: format!("D0:(W0,{session},Y{pane_id},P{pane_id})"),
        tool_id: None,
        binding_kind: "auto".into(),
        state: "blocked".into(),
        blocker_kind: if password_locked { BlockerKind::SudoPassword } else { BlockerKind::ToolApproval },
        password_locked,
        read_only,
        prompt_tail: vec!["prompt".into()],
        prompt_hash: 1,
        parsed_choices: vec![],
        blocked_since_ms: 1,
        snoozed_until_ms: None,
        advice: vec![],
    }
}

fn custom_tool(id: &str, pattern: &str, kind: BlockerKind) -> ToolDescriptor {
    ToolDescriptor {
        id: id.into(),
        label: id.into(),
        kind: ToolKind::Custom,
        match_argv: vec![id.into()],
        match_titles: vec![],
        match_env: vec![],
        working_patterns: vec![],
        blocked_patterns: vec![],
        error_patterns: vec![],
        approval_rules: vec![ApprovalRule {
            id: "r1".into(),
            blocker_kind: kind,
            line_pattern: pattern.into(),
            choices: vec![PromptChoiceTemplate {
                key: "1".into(),
                label: "Approve".into(),
                risk: RiskClass::SafeRead,
            }],
            allow_free_text: false,
        }],
        supports_osc133: false,
        supports_resume: false,
    }
}

#[test]
fn read_only_non_password_pane_is_refused_even_with_force_echo_lock() {
    let mut wm = WindowManager::new_headless(24, 80);
    let id = wm.active_pane_id();
    wm.pane_mut(id)
        .unwrap()
        .process_pty_output(b"Do you want to proceed? [y/N]\r\n");
    wm.pane_mut(id).unwrap().set_read_only(true);
    assert!(!wm.pane(id).unwrap().is_injection_password_locked());
    wm.refresh_director_snapshots(true);

    let session = wm.config().history_session.clone();
    let key = ("local".to_string(), session.clone(), id);
    let err_batch = wm
        .director_apply(DirectorOp::BatchUnblock {
            keys: vec![key.clone()],
            choice: "y".into(),
        })
        .unwrap_err();
    assert!(err_batch.contains("PROT"), "{err_batch}");

    let err_single = wm
        .director_apply(DirectorOp::Unblock {
            key: key.clone(),
            choice: Some("y".into()),
            text: None,
            force_echo_lock: false,
        })
        .unwrap_err();
    assert!(err_single.contains("PROT"), "{err_single}");

    let err_force = wm
        .director_apply(DirectorOp::Unblock {
            key,
            choice: Some("y".into()),
            text: None,
            force_echo_lock: true,
        })
        .unwrap_err();
    assert!(err_force.contains("PROT"), "{err_force}");
}

#[test]
fn password_locked_writable_pane_refuses_batch_and_unforced_but_allows_forced_single() {
    let mut wm = WindowManager::new_headless(24, 80);
    let id = wm.active_pane_id();
    {
        let p = wm.pane_mut(id).unwrap();
        p.process_pty_output(b"[sudo] password for root: ");
        p.prompt_mut().running_command = Some("sudo ls".into());
        assert!(!p.is_read_only());
        assert!(p.is_injection_password_locked());
    }
    wm.refresh_director_snapshots(true);

    let session = wm.config().history_session.clone();
    let key = ("local".to_string(), session, id);
    let err_batch = wm
        .director_apply(DirectorOp::BatchUnblock {
            keys: vec![key.clone()],
            choice: "secret".into(),
        })
        .unwrap_err();
    assert!(err_batch.contains("ECHO"), "{err_batch}");

    let err_single = wm
        .director_apply(DirectorOp::Unblock {
            key: key.clone(),
            choice: Some("secret".into()),
            text: None,
            force_echo_lock: false,
        })
        .unwrap_err();
    assert!(err_single.contains("ECHO"), "{err_single}");

    let ok = wm
        .director_apply(DirectorOp::Unblock {
            key,
            choice: None,
            text: Some("hunter2".into()),
            force_echo_lock: true,
        })
        .unwrap();
    assert!(ok.contains("\"sent\""), "{ok}");
    assert_eq!(wm.pane(id).unwrap().last_pty_write(), b"hunter2\r");
}

#[test]
fn batch_unblock_validates_snapshot_control_chars_and_uses_parsed_choices() {
    let mut wm = WindowManager::new_headless(24, 80);
    let id = wm.active_pane_id();
    let session = wm.config().history_session.clone();
    let key = ("local".to_string(), session.clone(), id);

    // Missing snapshot is refused.
    let err_missing = wm
        .director_apply(DirectorOp::BatchUnblock {
            keys: vec![key.clone()],
            choice: "1".into(),
        })
        .unwrap_err();
    assert!(err_missing.contains("no blocker snapshot"), "{err_missing}");

    // Control characters are refused for both BatchUnblock and Unblock choice mode.
    for bad in ["1\r", "1\n", "1\0"] {
        let eb = wm
            .director_apply(DirectorOp::BatchUnblock {
                keys: vec![key.clone()],
                choice: bad.into(),
            })
            .unwrap_err();
        assert!(eb.contains("control character"), "{eb}");
        let es = wm
            .director_apply(DirectorOp::Unblock {
                key: key.clone(),
                choice: Some(bad.into()),
                text: None,
                force_echo_lock: false,
            })
            .unwrap_err();
        assert!(es.contains("control character"), "{es}");
    }

    let mut snap = blocked_snap(&session, id, wm.pane_key(id).unwrap_or_default(), false, false);
    snap.parsed_choices.push(PromptChoice {
        key: "1".into(),
        label: "Allow once".into(),
        payload: "CUSTOM-1\r".into(),
        risk_hint: "safe_read".into(),
    });
    wm.director_mut().snapshots.insert(key.clone(), snap);

    let res = wm
        .director_apply(DirectorOp::BatchUnblock {
            keys: vec![key],
            choice: "1".into(),
        })
        .unwrap();
    assert!(res.contains("\"sent\""), "{res}");
    assert_eq!(wm.pane(id).unwrap().last_pty_write(), b"CUSTOM-1\r");
}

#[test]
fn refresh_force_all_reflects_tool_registry_changes_on_unchanged_stamp() {
    let mut wm = WindowManager::new_headless(24, 80);
    let id = wm.active_pane_id();
    let session = wm.config().history_session.clone();
    let key = ("local".to_string(), session, id);
    wm.pane_mut(id)
        .unwrap()
        .process_pty_output(b"Custom deploy gate ready?\r\n");

    // Initial forced scan sees no match under built-in rules.
    wm.refresh_director_snapshots(true);
    assert!(wm.director().snapshots().get(&key).is_none());

    // Register custom tool + bind without changing VT generation or pane flags.
    wm.tool_registry_apply(ToolRegistryOp::Register {
        tool: custom_tool("deploy-bot", "contains:deploy gate", BlockerKind::FileWrite),
    })
    .unwrap();
    wm.tool_registry_apply(ToolRegistryOp::Bind {
        pane_id: Some(id),
        tool_id: "deploy-bot".into(),
        registered_by: "test".into(),
    })
    .unwrap();

    let q = wm
        .director_apply(DirectorOp::Queue {
            filter: None,
            include_snoozed: false,
        })
        .unwrap();
    assert!(q.contains("deploy-bot"), "{q}");
    let snap = wm.director().snapshots().get(&key).expect("forced rescan snapshot");
    assert_eq!(snap.tool_id.as_deref(), Some("deploy-bot"));
    assert_eq!(snap.binding_kind, "pinned");
    assert_eq!(snap.blocker_kind, BlockerKind::FileWrite);
}

#[test]
fn modal_director_console_toggle_is_mutually_exclusive_and_esc_closes() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let mut wm = WindowManager::new_headless(24, 80);
    wm.apply(Action::HelpToggle).unwrap();
    assert!(wm.is_help_visible());
    wm.apply(Action::Director(DirectorOp::Open)).unwrap();
    assert!(wm.is_director_console_visible());
    assert!(
        !wm.is_help_visible(),
        "Modal::DirectorConsole must replace Help"
    );
    crate::input::handle_wm_key_event(&mut wm, KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
        .unwrap();
    assert!(!wm.is_director_console_visible(), "Esc must close DirectorConsole");

    wm.apply(Action::Director(DirectorOp::Toggle)).unwrap();
    assert!(wm.is_director_console_visible());
    wm.apply(Action::Director(DirectorOp::Toggle)).unwrap();
    assert!(!wm.is_director_console_visible());
}

#[test]
fn tool_registry_bind_uses_active_session_and_removal_cleans_state() {
    let mut wm = WindowManager::new_headless(24, 80);
    let id = wm.active_pane_id();
    let session = wm.config().history_session.clone();
    wm.tool_registry_apply(ToolRegistryOp::Bind {
        pane_id: Some(id),
        tool_id: "pi".into(),
        registered_by: "test".into(),
    })
    .unwrap();
    assert_eq!(
        wm.director()
            .tools()
            .binding_in(&session, id)
            .map(|b| b.kind_str()),
        Some("pinned")
    );
    wm.pane_mut(id)
        .unwrap()
        .process_pty_output(b"Do you want to proceed? [y/N]\r\n");
    wm.refresh_director_snapshots(true);
    let key = ("local".to_string(), session.clone(), id);
    let snap = wm.director().snapshots().get(&key).expect("blocked snapshot");
    assert_eq!(snap.tool_id.as_deref(), Some("pi"));
    assert_eq!(snap.binding_kind, "pinned");

    wm.director_mut().console.multi_select.insert(key.clone());
    wm.director_on_pane_removed(id);
    assert!(wm.director().tools().binding_in(&session, id).is_none());
    assert!(!wm.director().snapshots().contains_key(&key));
    assert!(!wm.director().console.multi_select.contains(&key));
}

#[test]
fn tick_director_respects_parked_cadence_and_reports_in_place_updates() {
    let mut wm = WindowManager::new_headless(24, 80);
    let id = wm.active_pane_id();
    let now = Instant::now();
    wm.config_mut().director.enabled = false;
    wm.director_mut().mark_active_dirty();
    assert!(!wm.tick_director(now));

    wm.config_mut().director.enabled = true;
    wm.config_mut().director.sweep_interval_ms = 60_000;
    // Insert a blocked parked session pane.
    let mut bg_pane = CompositePane::new_headless(99, 24, 80);
    bg_pane.process_pty_output(b"Do you want to proceed? [y/N]\r\n");
    let mut bg_panes = BTreeMap::new();
    bg_panes.insert(99, bg_pane);
    let bg = BackgroundSessionState {
        panes: bg_panes,
        split_tree: crate::wm::split_tree::SplitTree::new(99),
        z_stack: crate::wm::z_stack::ZStack::new(99),
        zoomed_pane: None,
        selected_windows: BTreeSet::new(),
        layout_mode: crate::wm::WorkspaceLayoutMode::Tiled,
        pane_chrome: BTreeMap::new(),
        parked_seq: 1,
        window_order: vec![99],
        quick_terminal: None,
        tray: crate::wm::tray::TrayState::default(),
        float_layer: crate::wm::float_layer::FloatLayer::default(),
        pane_state: Default::default(),
    };
    wm.window_manage
        .background_sessions
        .insert("parked-1".into(), bg);

    wm.pane_mut(id)
        .unwrap()
        .process_pty_output(b"Do you want to proceed? [y/N]\r\n");
    wm.apply(Action::Director(DirectorOp::Open)).unwrap();
    let parked_key = ("local".to_string(), "parked-1".to_string(), 99);
    assert!(wm.director().snapshots().contains_key(&parked_key));

    // Drop parked snapshot and set last_sweep_ms to now: dirty_active must NOT sweep parked or reset last_sweep_ms.
    let sweep_before = now_epoch_ms();
    wm.director_mut().scanner.last_sweep_ms = sweep_before;
    wm.director_mut().snapshots.remove(&parked_key);
    wm.director_mut().scanner.forget_key(&parked_key);

    // Modify active blocked prompt IN PLACE (snapshots.len() stays 1): tick must still return true!
    wm.pane_mut(id)
        .unwrap()
        .process_pty_output(b"\r\nAllow MCP tool read_file?\r\n");
    wm.director_mut().mark_active_dirty();
    assert!(wm.tick_director(now), "in-place prompt update must trigger redraw");
    assert!(!wm.director().dirty_active);
    assert_eq!(wm.director().scanner.last_sweep_ms, sweep_before);
    assert!(!wm.director().snapshots().contains_key(&parked_key));
}

#[test]
fn apply_config_merges_tools_section_into_registry() {
    let mut wm = WindowManager::new_headless(24, 80);
    let mut cfg = wm.config().clone();
    cfg.tools.0.insert(
        "cfg-bot".into(),
        ToolConfigEntry {
            label: Some("Config Bot".into()),
            ..Default::default()
        },
    );
    wm.apply_config(cfg);
    assert_eq!(
        wm.director().tools().get("cfg-bot").map(|d| d.label.as_str()),
        Some("Config Bot")
    );
}

#[test]
fn director_ops_and_tool_crud_round_trip() {
    let mut wm = WindowManager::new_headless(24, 80);
    let id = wm.active_pane_id();
    let session = wm.config().history_session.clone();
    let key = ("local".to_string(), session, id);

    wm.tool_registry_apply(ToolRegistryOp::Register {
        tool: custom_tool("my-tool", "contains:my-tool", BlockerKind::ToolApproval),
    })
    .unwrap();
    wm.tool_registry_apply(ToolRegistryOp::Bind {
        pane_id: None,
        tool_id: "my-tool".into(),
        registered_by: "rpc".into(),
    })
    .unwrap();
    assert!(wm.tool_registry_apply(ToolRegistryOp::List).unwrap().contains("my-tool"));
    assert!(wm.tool_registry_apply(ToolRegistryOp::Status).unwrap().contains("\"runtime\":1"));
    wm.tool_registry_apply(ToolRegistryOp::Unbind { pane_id: None }).unwrap();
    wm.tool_registry_apply(ToolRegistryOp::Unregister { id: "my-tool".into() }).unwrap();

    wm.pane_mut(id)
        .unwrap()
        .process_pty_output(b"Do you want to proceed? [y/N]\r\n");
    let q = wm
        .director_apply(DirectorOp::Queue { filter: None, include_snoozed: false })
        .unwrap();
    assert!(q.contains("proceed"));
    let inspected = wm.director_apply(DirectorOp::Inspect { key: key.clone() }).unwrap();
    let hash = wm.director().snapshots().get(&key).unwrap().prompt_hash;
    assert!(inspected.contains("proceed"));

    let op = DirectorOp::SetAdvice {
        target: key.clone(),
        prompt_hash: hash,
        proposals: vec![AdviceProposal {
            id: "p1".into(),
            rank: 1,
            action: AdviceAction::SendChoice("y".into()),
            payload: "y".into(),
            confidence: 0.9,
            risk_class: RiskClass::SafeRead,
            rationale: "ok".into(),
            source: "test".into(),
            created_at_ms: 1,
        }],
    };
    assert_eq!(op, op.clone());
    wm.director_apply(op).unwrap();
    wm.director_apply(DirectorOp::Snooze { key, secs: Some(60) }).unwrap();
    let st = wm.director_apply(DirectorOp::Status).unwrap();
    assert!(st.contains("\"blocked_count\":0"));
}

#[test]
fn director_advice_ops_enforce_redaction_stale_hash_and_auto_accept_guards() {
    let mut wm = WindowManager::new_headless(24, 80);
    let id = wm.active_pane_id();
    let session = wm.config().history_session.clone();
    let key = ("local".to_string(), session, id);

    wm.pane_mut(id)
        .unwrap()
        .process_pty_output(b"Do you want to proceed? [y/N]\r\nAPI_KEY=hunter2secret123\r\n");
    wm.refresh_director_snapshots(true);
    let hash = wm.director().snapshots().get(&key).unwrap().prompt_hash;

    // Inspect scrubs secret lines.
    let inspected = wm.director_apply(DirectorOp::Inspect { key: key.clone() }).unwrap();
    assert!(!inspected.contains("hunter2secret123"));

    // Stale advice is ignored with Ok(false) / status stale_advice_ignored.
    let prop_safe = AdviceProposal {
        id: "p1".into(),
        rank: 1,
        action: AdviceAction::SendChoice("y".into()),
        payload: "y".into(),
        confidence: 0.9,
        risk_class: RiskClass::SafeRead,
        rationale: "ok".into(),
        source: "test".into(),
        created_at_ms: 1,
    };
    let stale_res = wm
        .director_apply(DirectorOp::SetAdvice {
            target: key.clone(),
            prompt_hash: hash.wrapping_add(1),
            proposals: vec![prop_safe.clone()],
        })
        .unwrap();
    assert!(stale_res.contains("stale_advice_ignored"), "{stale_res}");
    assert!(wm.director().snapshots().get(&key).unwrap().advice.is_empty());

    // Valid advice attaches, RequestAdvice queues, CopyTopAdviceToReply populates reply bar.
    let attached_res = wm
        .director_apply(DirectorOp::SetAdvice {
            target: key.clone(),
            prompt_hash: hash,
            proposals: vec![prop_safe],
        })
        .unwrap();
    assert!(attached_res.contains("advice_attached"), "{attached_res}");

    let req = wm
        .director_apply(DirectorOp::RequestAdvice { target: None })
        .unwrap();
    assert!(req.contains("\"queued\":true"), "{req}");
    assert_eq!(wm.director_mut().take_advice_requests(), vec![key.clone()]);

    wm.director_apply(DirectorOp::CopyTopAdviceToReply).unwrap();
    assert!(wm.director().console.reply_open);
    assert_eq!(wm.director().console.reply_text, "y");
    wm.clear_director_reply();

    // Safe advice auto-accepts and writes to PTY.
    let acc = wm.director_apply(DirectorOp::AcceptTopAdvice).unwrap();
    assert!(acc.contains("\"accepted\""), "{acc}");
    assert_eq!(wm.pane(id).unwrap().last_pty_write(), b"y\r");

    // Destructive advice requires manual review instead of auto-accepting.
    let prop_destr = AdviceProposal {
        id: "p2".into(),
        rank: 1,
        action: AdviceAction::SendText("rm -rf /".into()),
        payload: "rm -rf /".into(),
        confidence: 0.9,
        risk_class: RiskClass::Destructive,
        rationale: "danger".into(),
        source: "test".into(),
        created_at_ms: 2,
    };
    wm.director_apply(DirectorOp::SetAdvice {
        target: key.clone(),
        prompt_hash: hash,
        proposals: vec![prop_destr],
    })
    .unwrap();
    let rev = wm.director_apply(DirectorOp::AcceptTopAdvice).unwrap();
    assert!(rev.contains("review_required"), "{rev}");
    assert!(rev.contains("destructive"), "{rev}");
    assert!(wm.director().console.reply_open);
    assert_eq!(wm.director().console.reply_text, "rm -rf /");
    assert_eq!(wm.pane(id).unwrap().last_pty_write(), b"y\r");

    // ClearAdvice drops proposals.
    wm.director_apply(DirectorOp::ClearAdvice { target: key.clone() }).unwrap();
    assert!(wm.director().snapshots().get(&key).unwrap().advice.is_empty());

    // !ECHO lock redacts inspect and skips advice request.
    {
        let p = wm.pane_mut(id).unwrap();
        p.process_pty_output(b"[sudo] password for root: ");
        p.prompt_mut().running_command = Some("sudo ls".into());
    }
    wm.refresh_director_snapshots(true);
    let locked_insp = wm.director_apply(DirectorOp::Inspect { key: key.clone() }).unwrap();
    assert!(locked_insp.contains(advisor::REDACTED_ECHO_TAIL), "{locked_insp}");
    let skipped = wm
        .director_apply(DirectorOp::RequestAdvice { target: Some(key.clone()) })
        .unwrap();
    assert!(skipped.contains("skipped_echo_lock"), "{skipped}");
    assert!(wm.director_mut().take_advice_requests().is_empty());

    // Eq invariant holds across new DirectorOp variants.
    let ops = [
        DirectorOp::ClearAdvice { target: key.clone() },
        DirectorOp::RequestAdvice { target: Some(key) },
        DirectorOp::RequestAdvice { target: None },
        DirectorOp::AcceptTopAdvice,
        DirectorOp::CopyTopAdviceToReply,
    ];
    for op in &ops {
        assert_eq!(op, &op.clone());
    }
}

#[test]
fn director_recent_context_ignores_remote_origins() {
    let wm = WindowManager::new_headless(24, 80);
    let remote = ("daemon:node2".to_string(), "main".to_string(), wm.active_pane_id());
    let ctx = wm.director_recent_context(&remote);
    assert_eq!(ctx, advisor::AdviceRecentContext::default());
}

#[test]
fn queue_and_inspect_redact_advice_and_echo_lock_and_secret_input_warning_matches() {
    let mut wm = WindowManager::new_headless(24, 80);
    let id = wm.active_pane_id();
    let session = wm.config().history_session.clone();
    let key = ("local".to_string(), session, id);
    wm.pane_mut(id)
        .unwrap()
        .process_pty_output(b"Do you want to proceed? [y/N]\r\n");
    wm.refresh_director_snapshots(true);
    let hash = wm.director().snapshots().get(&key).unwrap().prompt_hash;

    wm.director_apply(DirectorOp::SetAdvice {
        target: key.clone(),
        prompt_hash: hash,
        proposals: vec![AdviceProposal {
            id: "sec1".into(),
            rank: 1,
            action: AdviceAction::SendText("TOKEN=hunter2secret".into()),
            payload: "TOKEN=hunter2secret".into(),
            confidence: 0.8,
            risk_class: RiskClass::SecretInput,
            rationale: "API_KEY=rationale_secret".into(),
            source: "PASSWORD=source_secret".into(),
            created_at_ms: 1,
        }],
    })
    .unwrap();

    for op in [
        DirectorOp::Queue {
            filter: None,
            include_snoozed: false,
        },
        DirectorOp::Inspect { key: key.clone() },
    ] {
        let out = wm.director_apply(op).unwrap();
        assert!(!out.contains("hunter2secret"), "{out}");
        assert!(!out.contains("rationale_secret"), "{out}");
        assert!(!out.contains("source_secret"), "{out}");
    }
    let insp: serde_json::Value =
        serde_json::from_str(&wm.director_apply(DirectorOp::Inspect { key: key.clone() }).unwrap())
            .unwrap();
    assert!(insp["advice_bundle"].is_object(), "{insp}");

    let rev = wm.director_apply(DirectorOp::AcceptTopAdvice).unwrap();
    assert!(rev.contains("warning: confirm manually (secret input)"), "{rev}");
    assert_eq!(wm.pane(id).unwrap().last_pty_write(), b"");

    // !ECHO lock redacts queue and sets advice_bundle to null on inspect.
    {
        let p = wm.pane_mut(id).unwrap();
        p.process_pty_output(b"[sudo] password for root: ");
        p.prompt_mut().running_command = Some("sudo ls".into());
    }
    let q = wm
        .director_apply(DirectorOp::Queue {
            filter: None,
            include_snoozed: false,
        })
        .unwrap();
    assert!(q.contains(advisor::REDACTED_ECHO_TAIL), "{q}");
    let locked_insp: serde_json::Value =
        serde_json::from_str(&wm.director_apply(DirectorOp::Inspect { key }).unwrap()).unwrap();
    assert!(locked_insp["advice_bundle"].is_null(), "{locked_insp}");
}

#[test]
fn director_on_pane_removed_preserves_empty_session_binding_while_borrowed_active() {
    let mut wm = WindowManager::new_headless(24, 80);
    let id = wm.active_pane_id();
    let borrowed_session = "parked-borrowed".to_string();
    wm.config_mut().history_session = borrowed_session.clone();
    wm.director_mut()
        .tools
        .bind_pinned_in(&borrowed_session, id, "pi", "test".into(), BTreeMap::new())
        .unwrap();
    wm.director_mut()
        .tools
        .bind_pinned(id, "claude", "test".into(), BTreeMap::new())
        .unwrap();

    wm.window_manage.borrowed_active = true;
    wm.director_on_pane_removed(id);
    assert!(wm.director().tools().binding_in(&borrowed_session, id).is_none());
    assert_eq!(
        wm.director().tools().binding(id).map(|b| b.tool_id()),
        Some("claude")
    );

    wm.director_mut()
        .tools
        .bind_pinned_in(&borrowed_session, id, "pi", "test".into(), BTreeMap::new())
        .unwrap();
    wm.window_manage.borrowed_active = false;
    wm.director_on_pane_removed(id);
    assert!(wm.director().tools().binding_in(&borrowed_session, id).is_none());
    assert!(wm.director().tools().binding(id).is_none());
}
