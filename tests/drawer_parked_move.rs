//! DW2 (`docs/plans/research-drag-window-to-session.md` Phase DW2):
//! Moving windows (including browser windows and tray-minimized items) from a parked session via
//! `WindowManageOp::Move { from_session }`, drawer drag, colon, RPC, MCP, CLI, and move picker.
#![cfg(unix)]

use bilterm::action::Action;
use bilterm::api::{AutomationControlPlane, JsonValue};
use bilterm::colon_command::parse_colon_command;
use bilterm::pane::WindowKind;
use bilterm::wm::drawer::DrawerRowKind;
use bilterm::wm::drawer::nav::DrawerNavOp;
use bilterm::wm::drawer::navigator::DrawerStyle;
use bilterm::wm::tray::{TrayOp, TrayTarget};
use bilterm::wm::window_manage::WindowManageOp;
use bilterm::wm::{SplitDirection, WindowManager};

fn sandbox() -> (std::sync::MutexGuard<'static, ()>, tempfile::TempDir) {
    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let d = tempfile::tempdir().unwrap();
    // SAFETY: serialized by ENV_LOCK; every test calls sandbox() first.
    unsafe {
        std::env::set_var("XDG_STATE_HOME", d.path().join("state"));
        std::env::set_var("XDG_DATA_HOME", d.path().join("data"));
        std::env::set_var("XDG_CONFIG_HOME", d.path().join("config"));
        std::env::set_var("XDG_RUNTIME_DIR", d.path().join("run"));
        std::env::set_var("HOME", d.path());
        std::env::set_var("BILTERM_BROWSER_SYNTHETIC", "1");
    }
    (g, d)
}

fn colon(wm: &mut WindowManager, c: &str) -> Result<(), String> {
    let act = parse_colon_command(c)
        .ok_or_else(|| format!("not a colon cmd: {c}"))??;
    wm.apply(act).map(|_| ()).map_err(|e| e.to_string())
}

fn json(s: &str) -> JsonValue {
    JsonValue::parse(s).unwrap()
}

fn setup_three_sessions(d: &tempfile::TempDir) -> (WindowManager, String) {
    let mut wm = WindowManager::new_headless(30, 100);
    wm.config_mut().session_dir = Some(d.path().join("sessions").to_string_lossy().into_owned());
    let home = wm.config().history_session.clone();
    wm.split_focused(SplitDirection::Horizontal).unwrap();
    wm.create_new_session(Some("beta"), false).unwrap();
    wm.split_focused(SplitDirection::Vertical).unwrap();
    wm.create_new_session(Some("gamma"), false).unwrap();
    wm.switch_to_session_preserving_panes(&home).unwrap();
    (wm, home)
}

#[test]
fn move_from_parked_session_to_another_and_to_active_supports_undo() {
    let (_g, d) = sandbox();
    let (mut wm, home) = setup_three_sessions(&d);
    let home_before = wm.ordered_pane_ids();

    // Rename beta's pane #2 so we can identify it after any id remapping.
    wm.switch_to_session_preserving_panes("beta").unwrap();
    let beta_ids = wm.ordered_pane_ids();
    assert_eq!(beta_ids.len(), 2);
    let moved_orig_id = beta_ids[1];
    wm.pane_mut(moved_orig_id).unwrap().set_custom_title("beta-target".to_string());
    wm.switch_to_session_preserving_panes(&home).unwrap();

    // Move beta's pane into gamma without switching; active session home is untouched.
    let msg = wm
        .window_manage_apply(&WindowManageOp::Move {
            window_id: Some(moved_orig_id),
            from_session: Some("beta".into()),
            target_session: "gamma".into(),
            switch: false,
        })
        .unwrap();
    assert!(msg.contains("gamma"), "{msg}");
    assert_eq!(wm.config().history_session, home);
    assert_eq!(wm.ordered_pane_ids(), home_before, "active session panes must stay untouched");

    // Verify beta has 1 window left and gamma now has 2 windows including "beta-target".
    wm.switch_to_session_preserving_panes("beta").unwrap();
    assert_eq!(wm.pane_count(), 1);
    wm.switch_to_session_preserving_panes("gamma").unwrap();
    assert_eq!(wm.pane_count(), 2);
    assert!(wm.panes().values().any(|p| p.title() == "beta-target"));

    // Move "beta-target" from gamma (parked) into active home session.
    let gamma_target = wm
        .panes()
        .values()
        .find(|p| p.title() == "beta-target")
        .unwrap()
        .id();
    wm.switch_to_session_preserving_panes(&home).unwrap();
    wm.window_manage_apply(&WindowManageOp::Move {
        window_id: Some(gamma_target),
        from_session: Some("gamma".into()),
        target_session: home.clone(),
        switch: false,
    })
    .unwrap();
    assert_eq!(wm.pane_count(), home_before.len() + 1);
    assert!(wm.panes().values().any(|p| p.title() == "beta-target"));

    // Undo reverts the parked-to-active move back to gamma.
    wm.window_manage_apply(&WindowManageOp::Undo).unwrap();
    assert_eq!(wm.pane_count(), home_before.len());
    wm.switch_to_session_preserving_panes("gamma").unwrap();
    assert!(wm.panes().values().any(|p| p.title() == "beta-target"));
}

#[test]
fn move_restores_tray_minimized_and_preserves_browser_windows_across_parked_sessions() {
    let (_g, d) = sandbox();
    let (mut wm, home) = setup_three_sessions(&d);

    // Put a minimized tray window and a floated browser window in parked session beta.
    wm.switch_to_session_preserving_panes("beta").unwrap();
    wm.config_mut().tray.enabled = Some(true);
    let tray_id = wm.ordered_pane_ids()[1];
    wm.pane_mut(tray_id).unwrap().set_custom_title("tray-traveler".to_string());
    wm.apply(Action::Tray(TrayOp::Minimize { target: Some(TrayTarget::Window(tray_id)) })).unwrap();
    assert!(wm.is_minimized(tray_id));

    colon(&mut wm, ":browser window https://example.com/dw2").unwrap();
    let browser_id = wm.active_pane_id();
    colon(&mut wm, &format!(":window float {browser_id} on")).unwrap();
    assert!(wm.is_floated(browser_id));
    wm.switch_to_session_preserving_panes(&home).unwrap();

    // Move the minimized tray item from parked beta into gamma: restore-then-move inside one apply.
    wm.window_manage_apply(&WindowManageOp::Move {
        window_id: Some(tray_id),
        from_session: Some("beta".into()),
        target_session: "gamma".into(),
        switch: false,
    })
    .unwrap();
    wm.switch_to_session_preserving_panes("gamma").unwrap();
    assert!(
        wm.panes().values().any(|p| p.title() == "tray-traveler" && !wm.is_minimized(p.id())),
        "moved tray item lands live and unminimized in gamma"
    );
    wm.switch_to_session_preserving_panes("beta").unwrap();
    assert!(!wm.is_minimized(tray_id));
    assert!(wm.pane(tray_id).is_none());

    // Move the floated browser window from parked beta into gamma with switch=true.
    wm.switch_to_session_preserving_panes(&home).unwrap();
    wm.window_manage_apply(&WindowManageOp::Move {
        window_id: Some(browser_id),
        from_session: Some("beta".into()),
        target_session: "gamma".into(),
        switch: true,
    })
    .unwrap();
    assert_eq!(wm.config().history_session, "gamma");
    let moved_browser = wm
        .panes()
        .values()
        .find(|p| p.window_kind() == WindowKind::Browser)
        .expect("browser window moved into gamma");
    assert_eq!(moved_browser.browser_canvas().unwrap().current_url(), "https://example.com/dw2");
}

#[test]
fn drawer_drag_moves_unfolded_parked_session_window() {
    let (_g, d) = sandbox();
    let (mut wm, home) = setup_three_sessions(&d);
    let home_before = wm.ordered_pane_ids();

    wm.switch_to_session_preserving_panes("beta").unwrap();
    let beta_id = wm.ordered_pane_ids()[0];
    wm.pane_mut(beta_id).unwrap().set_custom_title("beta-dragged".to_string());
    wm.switch_to_session_preserving_panes(&home).unwrap();

    wm.set_drawer_style(Some(DrawerStyle::Navigator));
    wm.apply(Action::DrawerNav(DrawerNavOp::ExpandAll)).unwrap();

    let rows = wm.drawer_rows();
    let beta_hdr = rows.iter().position(|r| r.kind == DrawerRowKind::SessionHeader("beta".into())).unwrap();
    let beta_pane_row = beta_hdr
        + rows[beta_hdr..]
            .iter()
            .position(|r| r.kind == DrawerRowKind::Pane(beta_id))
            .unwrap();
    let gamma_hdr = rows.iter().position(|r| r.kind == DrawerRowKind::SessionHeader("gamma".into())).unwrap();

    wm.drawer_drag_begin_row(beta_pane_row);
    wm.drawer_drag_update(Some(gamma_hdr));
    let hint = wm.drawer_drop_hint(gamma_hdr).unwrap();
    assert!(hint.ok, "{hint:?}");
    assert_eq!(hint.text, "Drop to move into gamma");
    assert!(wm.drawer_drag_drop());
    wm.commit_rename_dialog().expect("confirm the move");

    // Active home session is untouched; beta-dragged is now in gamma.
    assert_eq!(wm.ordered_pane_ids(), home_before);
    wm.switch_to_session_preserving_panes("gamma").unwrap();
    assert!(wm.panes().values().any(|p| p.title() == "beta-dragged"));
}

#[test]
fn every_surface_supports_from_session_on_window_move() {
    let (_g, d) = sandbox();

    // Colon parsing & colon_form_or_summary parity
    let act = parse_colon_command(":window move 2 gamma --from beta").unwrap().unwrap();
    assert_eq!(
        act,
        Action::WindowManage(WindowManageOp::Move {
            window_id: Some(2),
            from_session: Some("beta".into()),
            target_session: "gamma".into(),
            switch: false,
        })
    );
    assert_eq!(act.colon_form_or_summary(), ":window move 2 gamma --from beta");

    let act_eq = parse_colon_command(":window move --switch --from=beta 2 gamma").unwrap().unwrap();
    assert_eq!(
        act_eq,
        Action::WindowManage(WindowManageOp::Move {
            window_id: Some(2),
            from_session: Some("beta".into()),
            target_session: "gamma".into(),
            switch: true,
        })
    );

    // RPC & MCP parity
    let mut cp = AutomationControlPlane::new_headless(30, 100);
    cp.wm.config_mut().session_dir = Some(d.path().join("rpc_sess").to_string_lossy().into_owned());
    let home = cp.wm.config().history_session.clone();
    cp.wm.create_new_session(Some("beta"), false).unwrap();
    cp.wm.split_focused(SplitDirection::Vertical).unwrap();
    cp.wm.pane_mut(2).unwrap().set_custom_title("rpc-moved".to_string());
    cp.wm.create_new_session(Some("gamma"), false).unwrap();
    cp.wm.switch_to_session_preserving_panes(&home).unwrap();

    let res = cp
        .dispatch_method(
            "window.move",
            &json(r#"{"window_id":2,"from_session":"beta","target_session":"gamma"}"#),
        )
        .unwrap();
    assert_eq!(res.get("source_session").and_then(JsonValue::as_str), Some("beta"));
    assert_eq!(res.get("target_session").and_then(JsonValue::as_str), Some("gamma"));

    let mcp_out = cp
        .handle_mcp_line(
            r#"{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"bilterm_window_manage","arguments":{"action":"move","window_id":1,"from_session":"beta","target_session":"gamma"}}}"#,
        )
        .unwrap();
    assert!(!mcp_out.contains("\"isError\":true"), "{mcp_out}");
    cp.wm.switch_to_session_preserving_panes("gamma").unwrap();
    assert!(cp.wm.panes().values().any(|p| p.title() == "rpc-moved"));

    // CLI parity
    let argv: Vec<String> = ["window", "move", "--switch", "--from", "beta", "1", "gamma"]
        .into_iter()
        .map(str::to_string)
        .collect();
    let cli_call = bilterm::cli::parse(&argv, &bilterm::cli::CliEnv::default()).unwrap();
    assert_eq!(cli_call.method, "window.move");
    assert_eq!(cli_call.params.get("from_session").and_then(JsonValue::as_str), Some("beta"));
    assert_eq!(cli_call.params.get("target_session").and_then(JsonValue::as_str), Some("gamma"));
    assert_eq!(cli_call.params.get("window_id").and_then(JsonValue::as_usize), Some(1));
    assert_eq!(cli_call.params.get("switch").and_then(JsonValue::as_bool), Some(true));
    let mcp_src = include_str!("../src/api/mcp.rs");
    assert!(mcp_src.contains("from_session"));
}
