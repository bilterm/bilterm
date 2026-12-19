use super::*;
use crate::wm::WindowManager;

#[test]
fn duplicate_active_job_id_is_rejected_and_batch_rolls_back_on_error() {
    let mut wm = WindowManager::new_headless(24, 80);
    let j1 = DispatchJobSpec {
        job_id: "b1".into(),
        kind: DispatchKind::Build,
        session: None,
        placement: DispatchPlacement::SplitV,
        cwd: None,
        title: Some("build-1".into()),
        command: Some("echo hi".into()),
        agent: None,
        prompt: None,
        env: Default::default(),
        worktree: None,
        remote: None,
        status_file: None,
        on_done: None,
        focus: false,
    };
    let res = wm
        .dispatch_apply(DispatchOp::Spawn(Box::new(j1.clone())))
        .unwrap();
    assert_eq!(res.get("job_id").and_then(JsonValue::as_str), Some("b1"));
    assert!(wm.dispatch_apply(DispatchOp::Spawn(Box::new(j1))).is_err());

    let before = wm.window_count();
    let bad_batch = DispatchBatchSpec {
        version: 1,
        batch_id: Some("batch-fail".into()),
        best_effort: false,
        jobs: vec![
            DispatchJobSpec {
                job_id: "b2".into(),
                cwd: None,
                ..DispatchJobSpec::default_build("b2")
            },
            DispatchJobSpec {
                job_id: "b3".into(),
                cwd: Some("/nonexistent/bilterm/dispatch/dir".into()),
                ..DispatchJobSpec::default_build("b3")
            },
        ],
    };
    assert!(wm.dispatch_apply(DispatchOp::Batch(bad_batch)).is_err());
    assert_eq!(
        wm.window_count(),
        before,
        "batch failure rolled back spawned panes"
    );
    assert!(wm.dispatch_job("b2").is_none());
}

#[test]
fn placement_minimized_and_float_work_per_job() {
    let mut wm = WindowManager::new_headless(24, 80);
    wm.config_mut().tray.enabled = Some(true);
    let job = DispatchJobSpec {
        placement: DispatchPlacement::Minimized,
        ..DispatchJobSpec::default_build("min-1")
    };
    wm.dispatch_apply(DispatchOp::Spawn(Box::new(job))).unwrap();
    let pane_id = wm.dispatch_job("min-1").unwrap().pane_id;
    assert!(wm.is_minimized(pane_id));

    let float_job = DispatchJobSpec {
        placement: DispatchPlacement::Float,
        title: Some("float-win".into()),
        ..DispatchJobSpec::default_build("flt-1")
    };
    wm.dispatch_apply(DispatchOp::Spawn(Box::new(float_job)))
        .unwrap();
    let float_pane_id = wm.dispatch_job("flt-1").unwrap().pane_id;
    assert!(wm.is_floated(float_pane_id));
    assert_eq!(wm.pane(float_pane_id).unwrap().title(), "float-win");
}

#[test]
fn mid_batch_worktree_failure_rolls_back_earlier_spawned_pane() {
    let mut wm = WindowManager::new_headless(24, 80);
    let before = wm.window_count();
    let non_git = std::env::temp_dir().join(format!(
        "bilterm-dispatch-nogit-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&non_git).unwrap();

    let batch = DispatchBatchSpec {
        version: 1,
        batch_id: Some("mid-fail".into()),
        best_effort: false,
        jobs: vec![
            DispatchJobSpec::default_build("ok-first"),
            DispatchJobSpec {
                cwd: Some(non_git.to_string_lossy().into_owned()),
                worktree: Some(crate::wm::dispatch::WorktreeTarget {
                    slug: "wt-fail".into(),
                    branch: Some("feat/ok".into()),
                }),
                ..DispatchJobSpec::default_build("wt-second")
            },
        ],
    };
    let err = wm.dispatch_apply(DispatchOp::Batch(batch)).unwrap_err();
    let _ = std::fs::remove_dir_all(&non_git);
    assert!(!err.is_empty());
    assert_eq!(wm.window_count(), before);
    assert!(wm.dispatch_job("ok-first").is_none());
    assert!(wm.dispatch_job("wt-second").is_none());
}

#[test]
fn status_list_cancel_and_agent_prompt_queue_work() {
    let mut wm = WindowManager::new_headless(24, 80);
    let orig_pane = wm.active_pane_id();
    let agent_job = DispatchJobSpec {
        job_id: "ag-1".into(),
        kind: DispatchKind::Agent,
        agent: Some("claude".into()),
        prompt: Some("fix failing tests".into()),
        focus: false,
        ..DispatchJobSpec::default_build("ag-1")
    };
    wm.dispatch_apply(DispatchOp::Spawn(Box::new(agent_job)))
        .unwrap();
    assert_eq!(wm.active_pane_id(), orig_pane);

    let pane_id = wm.dispatch_job("ag-1").unwrap().pane_id;
    assert_eq!(wm.prompt_queue().items(pane_id), vec!["fix failing tests"]);

    let status = wm
        .dispatch_apply(DispatchOp::Status {
            job_id: "ag-1".into(),
        })
        .unwrap();
    assert_eq!(
        status.get("state").and_then(JsonValue::as_str),
        Some("running")
    );

    let list = wm.dispatch_apply(DispatchOp::List).unwrap();
    assert_eq!(
        list.get("jobs")
            .and_then(JsonValue::as_array)
            .map(<[JsonValue]>::len),
        Some(1)
    );

    let cancelled = wm
        .dispatch_apply(DispatchOp::Cancel {
            job_id: "ag-1".into(),
            signal_only: true,
        })
        .unwrap();
    assert_eq!(
        cancelled.get("state").and_then(JsonValue::as_str),
        Some("cancelled")
    );
    assert_eq!(
        wm.dispatch_job("ag-1").unwrap().state,
        DispatchState::Cancelled
    );
    assert!(wm.pane(pane_id).is_some(), "signal_only keeps pane alive");
}

#[test]
fn action_dispatch_executes_via_window_manager_apply() {
    let mut wm = WindowManager::new_headless(24, 80);
    let action = crate::action::Action::Dispatch(DispatchOp::Spawn(Box::new(
        DispatchJobSpec::default_build("act-1"),
    )));
    wm.apply(action).unwrap();
    assert!(wm.dispatch_job("act-1").is_some());
    let data = wm.take_command_data().expect("command_data populated");
    assert!(data.contains("\"act-1\""));
}

#[test]
fn rejects_leading_dash_worktree_branch_and_unsafe_session() {
    let mut wm = WindowManager::new_headless(24, 80);
    let bad_branch = DispatchJobSpec {
        worktree: Some(crate::wm::dispatch::WorktreeTarget {
            slug: "wt-dash".into(),
            branch: Some("--upload-pack=evil".into()),
        }),
        ..DispatchJobSpec::default_build("dash-1")
    };
    assert!(
        wm.dispatch_apply(DispatchOp::Spawn(Box::new(bad_branch)))
            .is_err()
    );

    let bad_session = DispatchJobSpec {
        session: Some("../escape".into()),
        ..DispatchJobSpec::default_build("sess-1")
    };
    assert!(
        wm.dispatch_apply(DispatchOp::Spawn(Box::new(bad_session)))
            .is_err()
    );
}

#[test]
fn cancel_cross_session_signals_and_removes_background_pane() {
    let mut wm = WindowManager::new_headless(24, 80);
    let orig_session = wm.config.history_session.clone();

    let sig_job = DispatchJobSpec {
        session: Some("bg-sig".into()),
        focus: false,
        ..DispatchJobSpec::default_build("bg-sig-1")
    };
    wm.dispatch_apply(DispatchOp::Spawn(Box::new(sig_job)))
        .unwrap();
    assert_eq!(wm.config.history_session, orig_session);
    let bg_pane_id = wm.dispatch_job("bg-sig-1").unwrap().pane_id;
    wm.dispatch_apply(DispatchOp::Cancel {
        job_id: "bg-sig-1".into(),
        signal_only: true,
    })
    .unwrap();
    assert_eq!(wm.config.history_session, orig_session);
    assert_eq!(
        wm.dispatch_job("bg-sig-1").unwrap().state,
        DispatchState::Cancelled
    );
    wm.switch_or_create_session("bg-sig").unwrap();
    assert_eq!(wm.pane(bg_pane_id).unwrap().last_pty_write(), b"\x03");
    wm.switch_or_create_session(&orig_session).unwrap();

    let rm_job = DispatchJobSpec {
        session: Some("bg-rm".into()),
        focus: false,
        ..DispatchJobSpec::default_build("bg-rm-1")
    };
    wm.dispatch_apply(DispatchOp::Spawn(Box::new(rm_job)))
        .unwrap();
    let rm_pane_id = wm.dispatch_job("bg-rm-1").unwrap().pane_id;
    wm.dispatch_apply(DispatchOp::Cancel {
        job_id: "bg-rm-1".into(),
        signal_only: false,
    })
    .unwrap();
    assert_eq!(wm.config.history_session, orig_session);
    assert_eq!(
        wm.dispatch_job("bg-rm-1").unwrap().state,
        DispatchState::Cancelled
    );
    wm.switch_or_create_session("bg-rm").unwrap();
    assert!(wm.pane(rm_pane_id).is_none());
}

#[test]
fn rollback_deletes_newly_created_session_and_cancel_refuses_sole_pane_without_peers() {
    let mut wm = WindowManager::new_headless(24, 80);
    let orig_session = wm.config.history_session.clone();
    let non_git = std::env::temp_dir().join(format!(
        "bilterm-dispatch-sess-rb-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&non_git).unwrap();

    let batch = DispatchBatchSpec {
        version: 1,
        batch_id: Some("sess-rb".into()),
        best_effort: false,
        jobs: vec![
            DispatchJobSpec {
                session: Some("ephemeral-sess".into()),
                ..DispatchJobSpec::default_build("s-ok")
            },
            DispatchJobSpec {
                session: Some("ephemeral-sess".into()),
                cwd: Some(non_git.to_string_lossy().into_owned()),
                worktree: Some(crate::wm::dispatch::WorktreeTarget {
                    slug: "wt-rb".into(),
                    branch: None,
                }),
                ..DispatchJobSpec::default_build("s-fail")
            },
        ],
    };
    assert!(wm.dispatch_apply(DispatchOp::Batch(batch)).is_err());
    let _ = std::fs::remove_dir_all(&non_git);
    assert_eq!(wm.config.history_session, orig_session);
    assert!(
        !wm.window_manage
            .background_sessions
            .contains_key("ephemeral-sess"),
        "newly created session must be deleted on rollback"
    );
    assert!(wm.dispatch_job("s-ok").is_none());

    let mut solo = WindowManager::new_headless(24, 80);
    solo.enter_empty_session();
    solo.dispatch_apply(DispatchOp::Spawn(Box::new(DispatchJobSpec::default_build(
        "solo-1",
    ))))
    .unwrap();
    assert_eq!(solo.pane_count(), 1);
    assert!(
        solo.dispatch_apply(DispatchOp::Cancel {
            job_id: "solo-1".into(),
            signal_only: false,
        })
        .is_err()
    );
    assert_eq!(
        solo.dispatch_job("solo-1").unwrap().state,
        DispatchState::Running
    );
}

#[test]
fn non_headless_remote_rejects_before_session_or_pane_side_effects() {
    let mut wm = WindowManager::new_headless(24, 80);
    wm.host_ptys = true; // Simulate non-headless without spawning OS PTYs.
    let orig_session = wm.config.history_session.clone();
    let before = wm.window_count();

    let job = DispatchJobSpec {
        session: Some("never-created".into()),
        remote: Some("prod-box".into()),
        ..DispatchJobSpec::default_build("rem-1")
    };
    let err = wm
        .dispatch_apply(DispatchOp::Spawn(Box::new(job)))
        .unwrap_err();
    assert!(
        err.contains("remote dispatch is not yet implemented"),
        "{err}"
    );
    assert_eq!(wm.config.history_session, orig_session);
    assert_eq!(wm.window_count(), before);
    assert!(
        !wm.window_manage
            .background_sessions
            .contains_key("never-created")
    );
    assert!(wm.dispatch_job("rem-1").is_none());
}

#[test]
fn best_effort_preserves_layout_and_mixed_focus_plus_allow_dispatch_hooks() {
    let mut wm = WindowManager::new_headless(24, 80);
    let batch = DispatchBatchSpec {
        version: 1,
        batch_id: Some("mixed-batch".into()),
        best_effort: true,
        jobs: vec![
            DispatchJobSpec {
                placement: DispatchPlacement::Tab,
                focus: true,
                ..DispatchJobSpec::default_build("tab-focus")
            },
            DispatchJobSpec {
                cwd: Some("/nonexistent/bilterm/best-effort".into()),
                focus: false,
                ..DispatchJobSpec::default_build("bad-mid")
            },
            DispatchJobSpec {
                placement: DispatchPlacement::SplitV,
                focus: false,
                ..DispatchJobSpec::default_build("unfocused-last")
            },
        ],
    };
    let res = wm.dispatch_apply(DispatchOp::Batch(batch)).unwrap();
    assert_eq!(
        res.get("errors")
            .and_then(JsonValue::as_array)
            .map(<[JsonValue]>::len),
        Some(1)
    );
    assert_eq!(wm.layout_mode(), WorkspaceLayoutMode::Tabbed);
    let focused_id = wm.dispatch_job("tab-focus").unwrap().pane_id;
    assert_eq!(wm.active_pane_id(), focused_id);

    let hook_job = DispatchJobSpec {
        on_done: Some(crate::wm::dispatch::OnDoneSpec {
            webhook: None,
            hook: Some("echo done".into()),
        }),
        ..DispatchJobSpec::default_build("hook-1")
    };
    assert!(
        wm.dispatch_apply(DispatchOp::Spawn(Box::new(hook_job.clone())))
            .is_err()
    );
    wm.config_mut().api.allow_dispatch_hooks = true;
    assert!(
        wm.dispatch_apply(DispatchOp::Spawn(Box::new(hook_job)))
            .is_ok()
    );
}

#[test]
fn float_and_minimized_placements_reflow_remaining_tiled_pane() {
    let mut wm = WindowManager::new_headless(24, 80);
    wm.config_mut().tray.enabled = Some(true);
    let orig_id = wm.active_pane_id();
    wm.resize_all(ratatui::layout::Rect::new(0, 0, 80, 24))
        .unwrap();
    let initial_cols = wm.pane(orig_id).unwrap().vt().size().1;
    assert_eq!(initial_cols, 80);

    wm.dispatch_apply(DispatchOp::Spawn(Box::new(DispatchJobSpec {
        placement: DispatchPlacement::Float,
        ..DispatchJobSpec::default_build("flt-reflow")
    })))
    .unwrap();
    // Adding a second pane enables 1-cell borders (cols = 78), vs ~38 if still split side-by-side.
    let after_float = wm.pane(orig_id).unwrap().vt().size();
    assert_eq!(
        after_float.1, 78,
        "float placement must reflow tiled peer to full framed width: {after_float:?}"
    );

    wm.dispatch_apply(DispatchOp::Spawn(Box::new(DispatchJobSpec {
        placement: DispatchPlacement::Minimized,
        ..DispatchJobSpec::default_build("min-reflow")
    })))
    .unwrap();
    let after_min = wm.pane(orig_id).unwrap().vt().size();
    assert_eq!(
        after_min.1, 78,
        "minimized placement must reflow tiled peer to full framed width: {after_min:?}"
    );
}
