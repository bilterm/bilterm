//! QT1: per-session quick terminal, size presets and the UNI-R01 surfaces (key, colon, RPC, MCP, mouse).

use bilterm::action::Action;
use bilterm::api::{AutomationControlPlane, JsonValue};
use bilterm::colon_command::parse_colon_command;
use bilterm::config::QuickScope;
use bilterm::input::{handle_wm_key_event, handle_wm_mouse_event};
use bilterm::wm::WindowManager;
use bilterm::wm::quick_terminal::{QuickOp, QuickPreset};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

fn isolate() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let root = std::env::temp_dir().join(format!("bt-qt1-{}", std::process::id()));
        let _ = std::fs::create_dir_all(root.join("home"));
        // SAFETY: runs once before any WM exists in this test binary.
        unsafe {
            std::env::set_var("XDG_STATE_HOME", root.join("state"));
            std::env::set_var("XDG_CONFIG_HOME", root.join("config"));
            std::env::set_var("XDG_DATA_HOME", root.join("data"));
            std::env::set_var("HOME", root.join("home"));
        }
    });
}

fn marker(wm: &mut WindowManager, text: &str) {
    wm.quick_terminal_mut().pane.process_pty_output(format!("{text}\r\n").as_bytes());
}

fn has(wm: &WindowManager, text: &str) -> bool {
    wm.quick_terminal().pane.vt().contents().contains(text)
}

#[test]
fn each_session_keeps_its_own_quick_terminal() {
    isolate();
    let mut wm = WindowManager::new_headless(24, 80);
    let orig = wm.config().history_session.clone();
    marker(&mut wm, "ALPHA_MARK");
    wm.apply(Action::QuickTerminal(QuickOp::Size(QuickPreset::Full))).unwrap();
    assert!(wm.is_quick_terminal_visible());
    wm.switch_to_session_preserving_panes("qt-b").unwrap();
    assert!(!has(&wm, "ALPHA_MARK"), "new session starts with its own quick terminal");
    assert!(!wm.is_quick_terminal_visible());
    assert_eq!(wm.quick_terminal().preset, QuickPreset::Drop);
    marker(&mut wm, "BETA_MARK");
    // Back to the original session: its marker, visibility and preset follow it.
    wm.switch_to_session_preserving_panes(&orig).unwrap();
    assert!(has(&wm, "ALPHA_MARK") && !has(&wm, "BETA_MARK"));
    assert!(wm.is_quick_terminal_visible());
    assert_eq!(wm.quick_terminal().preset, QuickPreset::Full);
}

#[test]
fn global_scope_shares_one_quick_terminal() {
    isolate();
    let mut wm = WindowManager::new_headless(24, 80);
    let mut cfg = wm.config().clone();
    cfg.quick_terminal.scope = QuickScope::Global;
    wm.apply_config(cfg);
    marker(&mut wm, "SHARED_MARK");
    wm.switch_to_session_preserving_panes("qt-g").unwrap();
    assert!(has(&wm, "SHARED_MARK"));
}

#[test]
fn key_and_colon_and_action_lower_to_the_same_state() {
    isolate();
    let mut wm = WindowManager::new_headless(24, 80);
    handle_wm_key_event(&mut wm, KeyEvent::new(KeyCode::Char('`'), KeyModifiers::ALT)).unwrap();
    assert!(wm.is_quick_terminal_visible());
    let cmd = parse_colon_command(":quake size half-v left").unwrap().unwrap();
    wm.apply(cmd).unwrap();
    assert_eq!(wm.quick_terminal().preset, QuickPreset::HalfLeft);
    wm.apply(parse_colon_command(":quake hide").unwrap().unwrap()).unwrap();
    assert!(!wm.is_quick_terminal_visible());
    wm.apply(parse_colon_command(":quake").unwrap().unwrap()).unwrap();
    assert!(wm.is_quick_terminal_visible());
}

#[test]
fn window_mode_size_keys_only_act_when_quick_terminal_focused() {
    isolate();
    let mut wm = WindowManager::new_headless(24, 80);
    wm.apply(Action::QuickTerminal(QuickOp::Show)).unwrap();
    wm.apply(Action::WindowMode(bilterm::action::WindowModeOp::Enter)).unwrap();
    handle_wm_key_event(&mut wm, KeyEvent::new(KeyCode::Char('F'), KeyModifiers::SHIFT)).unwrap();
    assert_eq!(wm.quick_terminal().preset, QuickPreset::Full);
    handle_wm_key_event(&mut wm, KeyEvent::new(KeyCode::Char('Y'), KeyModifiers::SHIFT)).unwrap();
    assert_eq!(wm.quick_terminal().preset, QuickPreset::Tl);
}

#[test]
fn rpc_and_mcp_surfaces() {
    isolate();
    let mut cp = AutomationControlPlane::new_headless(24, 80);
    let p = |k: &str, v: &str| JsonValue::obj([(k, JsonValue::String(v.to_string()))]);
    let r = cp.dispatch_method("quick.size", &p("preset", "half-h bottom")).unwrap();
    assert_eq!(r.get("preset").and_then(JsonValue::as_str), Some("half-h bottom"));
    assert_eq!(r.get("visible").and_then(JsonValue::as_bool), Some(true));
    assert_eq!(cp.wm.quick_terminal().preset, QuickPreset::HalfBottom);
    let r = cp.dispatch_method("quick.toggle", &p("op", "hide")).unwrap();
    assert_eq!(r.get("visible").and_then(JsonValue::as_bool), Some(false));
    let r = cp.dispatch_method("quick.state", &JsonValue::obj([] as [(&str, JsonValue); 0])).unwrap();
    assert_eq!(r.get("scope").and_then(JsonValue::as_str), Some("session"));
    assert!(cp.dispatch_method("quick.size", &p("preset", "nope")).is_err());
    // MCP: bilterm_window_manage quick_* actions reach the same handlers.
    let line = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"bilterm_window_manage","arguments":{"action":"quick_size","preset":"tl"}}}"#;
    let out = cp.handle_mcp_line(line).unwrap();
    assert!(out.contains("\\\"preset\\\":\\\"tl\\\""), "{out}");
    assert_eq!(cp.wm.quick_terminal().preset, QuickPreset::Tl);
}

#[test]
fn title_chips_and_badges_lower_to_actions() {
    isolate();
    let mut wm = WindowManager::new_headless(30, 120);
    wm.apply(Action::QuickTerminal(QuickOp::Show)).unwrap();
    let area = Rect::new(0, 0, 120, 30);
    let ws = wm.shell_layout(area).workspace;
    let outer = wm.quick_terminal().overlay_rect(ws);
    let badges = bilterm::ui::quick_terminal_ui::badge_cols(&wm.config().glyph_set());
    let chips = bilterm::ui::quick_terminal_ui::chip_layout(outer, badges);
    assert!(!chips.is_empty(), "120-column quick terminal shows chips");
    let (x, _, _) = chips.iter().find(|(_, l, _)| *l == "[full]").cloned().unwrap();
    let click = MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column: x + 1, row: outer.y, modifiers: KeyModifiers::NONE };
    handle_wm_mouse_event(&mut wm, click, area).unwrap();
    assert_eq!(wm.quick_terminal().preset, QuickPreset::Full);
    let outer = wm.quick_terminal().overlay_rect(ws);
    let chips = bilterm::ui::quick_terminal_ui::chip_layout(outer, badges);
    let (x, _, _) = chips.iter().find(|(_, l, _)| *l == "[x]").cloned().unwrap();
    let click = MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column: x + 1, row: outer.y, modifiers: KeyModifiers::NONE };
    handle_wm_mouse_event(&mut wm, click, area).unwrap();
    assert!(!wm.is_quick_terminal_visible());
}

#[test]
fn quick_terminal_preset_survives_session_snapshot() {
    isolate();
    let mut wm = WindowManager::new_headless(24, 80);
    assert!(wm.snapshot_session("s").quick_terminal.is_none(), "default quick terminal is not saved");
    wm.apply(Action::QuickTerminal(QuickOp::Size(QuickPreset::Br))).unwrap();
    let snap = wm.snapshot_session("s");
    let saved = snap.quick_terminal.clone().expect("preset saved");
    assert_eq!(saved.preset, "br");
    let toml = toml::to_string(&snap).unwrap();
    let back: bilterm::wm::SavedWorkspaceSession = toml::from_str(&toml).unwrap();
    assert_eq!(back.quick_terminal, Some(saved));
}

// ---- QT2: session_cwds, FindKind::Dir, quoting, idle/refusals, API gate, pane_id=0 refusal ----

#[test]
fn qt2_cd_quoting_covers_shells_and_hostile_characters() {
    use bilterm::wm::quick_terminal::format_cd_command;
    use std::path::Path;

    let spaced = Path::new("/tmp/my 'repo'/-dir/café");
    assert_eq!(
        format_cd_command("/bin/zsh", spaced).unwrap(),
        "cd -- '/tmp/my '\\''repo'\\''/-dir/café'"
    );
    assert_eq!(
        format_cd_command("fish", Path::new("/tmp/-dash")).unwrap(),
        "cd -- '/tmp/-dash'"
    );
    assert_eq!(
        format_cd_command("pwsh", Path::new("C:\\Users\\O'Brien\\dir")).unwrap(),
        "Set-Location -LiteralPath 'C:\\Users\\O''Brien\\dir'"
    );
    assert_eq!(
        format_cd_command("cmd.exe", Path::new("C:\\work dir")).unwrap(),
        "cd /d \"C:\\work dir\""
    );
    assert!(format_cd_command("cmd.exe", Path::new("C:\\bad\"quote")).is_err());
    assert!(format_cd_command("cmd.exe", Path::new("C:\\bad%VAR%")).is_err());
    assert!(format_cd_command("bash", Path::new("/tmp/line1\nline2")).is_err());
    assert!(format_cd_command("bash", Path::new("/tmp/line1\rline2")).is_err());
}

#[test]
fn qt2_cwd_collection_dedups_ranks_and_extracts_git_root() {
    isolate();
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("project");
    let sub = repo.join("crates/core");
    let other = tmp.path().join("other");
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::create_dir_all(&other).unwrap();

    let mut wm = WindowManager::new_headless(24, 80);
    // Window 1 uses `other`; split to create window 2 and point it to `sub` inside `repo`.
    let osc7 = |p: &std::path::Path| format!("\x1b]7;file://localhost{}\x07", p.display()).into_bytes();
    wm.active_pane_mut().process_pty_output(&osc7(&other));
    wm.split_focused(bilterm::wm::SplitDirection::Vertical).unwrap();
    let p2 = wm.active_pane_id();
    wm.active_pane_mut().process_pty_output(&osc7(&sub));

    // Add a remote SSH pane on window 3 so remote listing + unselectability are covered.
    wm.split_focused(bilterm::wm::SplitDirection::Horizontal).unwrap();
    let p3 = wm.active_pane_id();
    wm.pane_mut(p3).unwrap().set_remote_target(Some("ops@prod".to_string()));
    wm.pane_mut(p3).unwrap().process_pty_output(b"\x1b]7;file://prod/srv/app\x07");

    // Refocus p2 so its dir (`sub`) must rank #1, with `repo` added as secondary git root.
    wm.focus_and_raise(p2);
    let cwds = wm.session_cwds(None);
    assert_eq!(cwds[0].path, sub, "focused window cwd ranks first: {cwds:?}");
    assert!(cwds[0].local && cwds[0].focused);
    assert!(cwds.iter().any(|e| e.path == repo && e.is_git_root && e.local), "git root extracted: {cwds:?}");
    let remote = cwds.iter().find(|e| !e.local).expect("remote entry listed");
    assert!(remote.display.starts_with("ops@prod:"), "{}", remote.display);

    // Dedup: two panes sharing canonical `other` collapse into one entry referencing both windows.
    let sub_link = tmp.path().join("other_alias");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&other, &sub_link).unwrap();
    #[cfg(unix)]
    {
        wm.pane_mut(p3).unwrap().set_remote_target(None);
        wm.pane_mut(p3).unwrap().process_pty_output(&osc7(&sub_link));
        let cwds2 = wm.session_cwds(None);
        let other_canon = std::fs::canonicalize(&other).unwrap();
        let count = cwds2
            .iter()
            .filter(|e| std::fs::canonicalize(&e.path).ok().as_ref() == Some(&other_canon))
            .count();
        assert_eq!(count, 1, "canonical paths dedup cleanly");
    }
}

#[test]
fn qt2_cd_refuses_busy_password_altscreen_remote_and_bad_paths() {
    isolate();
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("target");
    std::fs::create_dir_all(&dir).unwrap();
    let file = tmp.path().join("plain.txt");
    std::fs::write(&file, b"hi").unwrap();

    let mut wm = WindowManager::new_headless(24, 80);
    // Non-existent, plain file, control chars, remote syntax
    for bad in [
        tmp.path().join("missing").display().to_string(),
        file.display().to_string(),
        format!("{}\n", dir.display()),
        "ops@prod:/srv/app".to_string(),
    ] {
        let cmd = Action::QuickTerminal(QuickOp::Cd { path: bad.clone(), new: false });
        assert!(wm.apply_automation(cmd, None).is_err(), "expected err for {bad}");
    }

    // Alt-screen refusal
    wm.quick_terminal_mut().pane.process_pty_output(b"\x1b[?1049h");
    assert_eq!(
        wm.apply_automation(
            Action::QuickTerminal(QuickOp::Cd { path: dir.display().to_string(), new: false }),
            None
        )
        .unwrap_err(),
        "quick terminal busy"
    );
    wm.quick_terminal_mut().pane.process_pty_output(b"\x1b[?1049l");

    // OSC 133 CommandExecuted refusal -> returns to CommandFinished -> succeeds
    wm.quick_terminal_mut().pane.process_pty_output(b"\x1b]133;C\x07");
    assert_eq!(
        wm.apply_automation(
            Action::QuickTerminal(QuickOp::Cd { path: dir.display().to_string(), new: false }),
            None
        )
        .unwrap_err(),
        "quick terminal busy"
    );
    wm.quick_terminal_mut().pane.process_pty_output(b"\x1b]133;D;0\x07");

    // Non-empty floating prompt refusal
    wm.quick_terminal_mut().pane.prompt_mut().insert_str("partial");
    assert_eq!(
        wm.apply_automation(
            Action::QuickTerminal(QuickOp::Cd { path: dir.display().to_string(), new: false }),
            None
        )
        .unwrap_err(),
        "quick terminal busy"
    );
    wm.quick_terminal_mut().pane.prompt_mut().set_text("");

    // Password prompt refusal
    wm.quick_terminal_mut().pane.line_discipline_mut().echo_enabled = false;
    wm.quick_terminal_mut().pane.line_discipline_mut().canonical_mode = true;
    assert_eq!(
        wm.apply_automation(
            Action::QuickTerminal(QuickOp::Cd { path: dir.display().to_string(), new: false }),
            None
        )
        .unwrap_err(),
        "quick terminal busy"
    );
    wm.quick_terminal_mut().pane.line_discipline_mut().echo_enabled = true;

    // --new confirmation when busy, then success on repeat
    wm.quick_terminal_mut().spawned = true;
    wm.quick_terminal_mut().pane.line_discipline_mut().shell_pgid = Some(100);
    wm.quick_terminal_mut().pane.line_discipline_mut().foreground_pgid = Some(200);
    let err = wm
        .apply_automation(
            Action::QuickTerminal(QuickOp::Cd { path: dir.display().to_string(), new: true }),
            None,
        )
        .unwrap_err();
    assert!(err.contains("confirm respawn"), "{err}");
    wm.apply_automation(
        Action::QuickTerminal(QuickOp::Cd { path: dir.display().to_string(), new: true }),
        None,
    )
    .unwrap();
    assert_eq!(wm.quick_terminal().spawn_cwd.as_deref(), Some(dir.as_path()));
}

#[test]
fn qt2_api_write_gate_and_pane_zero_refusal() {
    isolate();
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("api_dir");
    std::fs::create_dir_all(&dir).unwrap();

    let mut cp = AutomationControlPlane::new_headless(24, 80);
    cp.wm.active_pane_mut().process_pty_output(
        format!("\x1b]7;file://localhost{}\x07", dir.display()).as_bytes(),
    );

    // Reads are always allowed.
    let listed = cp.dispatch_method("quick.cwds", &JsonValue::obj([] as [(&str, JsonValue); 0])).unwrap();
    let arr = listed.get("cwds").and_then(JsonValue::as_array).unwrap();
    assert!(!arr.is_empty());

    // Writes (`quick.cd`, `:quake cd` via wm.command, MCP `quick_cd`) are denied by default.
    let cd_params = JsonValue::obj([("path", JsonValue::String(dir.display().to_string()))]);
    let err = cp.dispatch_method("quick.cd", &cd_params).unwrap_err();
    assert!(err.contains("allow_quick_terminal_write"), "{err}");
    let wm_cmd_err = cp
        .dispatch_method(
            "wm.command",
            &JsonValue::obj([("command", JsonValue::String(format!(":quake cd {}", dir.display())))]),
        )
        .unwrap_err();
    assert!(wm_cmd_err.contains("allow_quick_terminal_write"), "{wm_cmd_err}");

    // Opting in locally via config allows `quick.cd` (and MCP `quick_cd`).
    cp.wm.config_mut().api.allow_quick_terminal_write = true;
    let res = cp.dispatch_method("quick.cd", &cd_params).unwrap();
    assert_eq!(res.get("visible").and_then(JsonValue::as_bool), Some(true));
    assert_eq!(cp.wm.quick_terminal().pane.tracked_cwd(), Some(dir.as_path()));

    // pane.send / pane.list never expose or write to quick terminal id 0.
    let plist = cp.dispatch_method("pane.list", &JsonValue::obj([] as [(&str, JsonValue); 0])).unwrap();
    assert!(
        plist
            .get("panes")
            .and_then(JsonValue::as_array)
            .unwrap()
            .iter()
            .all(|p| p.get("id").and_then(JsonValue::as_i64) != Some(0))
    );
    let send0 = cp.dispatch_method(
        "pane.send",
        &JsonValue::obj([("pane_id", JsonValue::Number(0)), ("text", JsonValue::String("id\n".into()))]),
    );
    assert!(send0.is_err());
}

#[test]
fn qt2_picker_surfaces_open_dir_find_and_cd() {
    isolate();
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("picked");
    std::fs::create_dir_all(&dir).unwrap();

    let mut wm = WindowManager::new_headless(30, 120);
    wm.active_pane_mut().process_pty_output(
        format!("\x1b]7;file://localhost{}\x07", dir.display()).as_bytes(),
    );

    // 1. Colon `:quake cd` (no arg) opens FindKind::Dir.
    wm.apply(parse_colon_command(":quake cd").unwrap().unwrap()).unwrap();
    assert_eq!(wm.find_modal_state().map(|s| s.0), Some(bilterm::wm::find_cmd::FindKind::Dir));
    wm.close_modal();

    // 2. Window mode `g` when Focus::Quick opens FindKind::Dir.
    wm.apply(Action::QuickTerminal(QuickOp::Show)).unwrap();
    wm.apply(Action::WindowMode(bilterm::action::WindowModeOp::Enter)).unwrap();
    handle_wm_key_event(&mut wm, KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE)).unwrap();
    assert_eq!(wm.find_modal_state().map(|s| s.0), Some(bilterm::wm::find_cmd::FindKind::Dir));
    wm.close_modal();

    // 3. `[cd]` title chip opens FindKind::Dir, Enter activates quick_cd.
    let area = Rect::new(0, 0, 120, 30);
    let ws = wm.shell_layout(area).workspace;
    let outer = wm.quick_terminal().overlay_rect(ws);
    let badges = bilterm::ui::quick_terminal_ui::badge_cols(&wm.config().glyph_set());
    let chips = bilterm::ui::quick_terminal_ui::chip_layout(outer, badges);
    let (x, _, _) = chips.iter().find(|(_, l, _)| *l == "[cd]").cloned().unwrap();
    let click = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: x + 1,
        row: outer.y,
        modifiers: KeyModifiers::NONE,
    };
    handle_wm_mouse_event(&mut wm, click, area).unwrap();
    assert_eq!(wm.find_modal_state().map(|s| s.0), Some(bilterm::wm::find_cmd::FindKind::Dir));
    assert_eq!(wm.find_results().rows.first().unwrap().label, dir.display().to_string());
    wm.apply(Action::Find(bilterm::wm::find_cmd::FindOp::Activate)).unwrap();
    assert!(!wm.is_find_visible());
    assert_eq!(wm.quick_terminal().pane.tracked_cwd(), Some(dir.as_path()));
}

#[test]
fn qt3_minimize_to_tray_and_restore_preserves_pty_and_preset() {
    isolate();
    let mut wm = WindowManager::new_headless(30, 120);
    wm.config_mut().tray.enabled = Some(true);

    // Put quick terminal in HalfRight and write persistent PTY output.
    wm.apply(Action::QuickTerminal(QuickOp::Size(QuickPreset::HalfRight))).unwrap();
    wm.quick_terminal_mut().pane.process_pty_output(b"QT3_PERSIST_MARKER\r\n");
    assert!(wm.is_quick_terminal_visible());

    // 1. `:quake min` minimizes into the tray, keeps PTY, hides overlay.
    wm.apply(parse_colon_command(":quake min").unwrap().unwrap()).unwrap();
    assert!(!wm.is_quick_terminal_visible());
    assert_eq!(wm.quick_terminal().preset, QuickPreset::Minimize);
    assert!(wm.tray().contains_quick());
    let ws = wm.shell_layout(Rect::new(0, 0, 120, 30)).workspace;
    let layout = wm.tray_layout(ws).expect("tray strip shown");
    assert!(layout.chips.iter().any(|c| c.text.contains("Q quick")));

    // 2. `:quake restore` restores previous preset and preserves PTY output.
    wm.apply(parse_colon_command(":quake restore").unwrap().unwrap()).unwrap();
    assert!(wm.is_quick_terminal_visible());
    assert_eq!(wm.quick_terminal().preset, QuickPreset::HalfRight);
    assert!(!wm.tray().contains_quick());
    assert!(wm.quick_terminal().pane.vt().contents().contains("QT3_PERSIST_MARKER"));

    // 3. `[_]` title chip click minimizes to tray (use Drop so full 120-col width renders chips); TrayOp::Restore brings it back.
    wm.apply(Action::QuickTerminal(QuickOp::Size(QuickPreset::Drop))).unwrap();
    let area = Rect::new(0, 0, 120, 30);
    let ws = wm.shell_layout(area).workspace;
    let outer = wm.quick_terminal().overlay_rect(ws);
    let badges = bilterm::ui::quick_terminal_ui::badge_cols(&wm.config().glyph_set());
    let chips = bilterm::ui::quick_terminal_ui::chip_layout(outer, badges);
    let (x, _, _) = chips.iter().find(|(_, l, _)| *l == "[_]").cloned().unwrap();
    handle_wm_mouse_event(
        &mut wm,
        MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column: x + 1, row: outer.y, modifiers: KeyModifiers::NONE },
        area,
    )
    .unwrap();
    assert!(!wm.is_quick_terminal_visible());
    assert!(wm.tray().contains_quick());
    wm.apply(Action::Tray(bilterm::wm::tray::TrayOp::Restore {
        item: None,
        target: Some(bilterm::wm::tray::TrayTarget::QuickTerminal),
    }))
    .unwrap();
    assert!(wm.is_quick_terminal_visible());
    assert_eq!(wm.quick_terminal().preset, QuickPreset::Drop);

    // 4. RPC `quick.size {preset: "min"}` and `quick.toggle {op: "restore"}` parity.
    let mut cp = AutomationControlPlane::new_headless(30, 120);
    cp.wm.config_mut().tray.enabled = Some(true);
    cp.dispatch_method("quick.size", &JsonValue::obj([("preset", JsonValue::String("tr".into()))])).unwrap();
    let res = cp
        .dispatch_method("quick.size", &JsonValue::obj([("preset", JsonValue::String("min".into()))]))
        .unwrap();
    assert_eq!(res.get("visible").and_then(JsonValue::as_bool), Some(false));
    assert_eq!(res.get("preset").and_then(JsonValue::as_str), Some("min"));
    assert!(cp.wm.tray().contains_quick());
    let res2 = cp
        .dispatch_method("quick.toggle", &JsonValue::obj([("op", JsonValue::String("restore".into()))]))
        .unwrap();
    assert_eq!(res2.get("visible").and_then(JsonValue::as_bool), Some(true));
    assert_eq!(res2.get("preset").and_then(JsonValue::as_str), Some("tr"));

    // 5. Legacy / tray disabled: `:quake min` hides without adding a tray item.
    let mut legacy = WindowManager::new_headless(30, 120);
    legacy.config_mut().tray.enabled = Some(false);
    legacy.apply(Action::QuickTerminal(QuickOp::Show)).unwrap();
    legacy.apply(Action::QuickTerminal(QuickOp::Minimize)).unwrap();
    assert!(!legacy.is_quick_terminal_visible());
    assert!(!legacy.tray().contains_quick());
}

fn buffer_text(buf: &ratatui::buffer::Buffer) -> String {
    let mut out = String::new();
    for y in 0..buf.area.height {
        for x in 0..buf.area.width {
            out.push_str(buf[(x, y)].symbol());
        }
        out.push('\n');
    }
    out
}

#[test]
fn qt3_password_prompt_shows_qt_pw_badge_on_status_and_tray_until_cleared() {
    use ratatui::widgets::Widget;
    isolate();
    let mut wm = WindowManager::new_headless(24, 90);
    wm.config_mut().tray.enabled = Some(true);
    wm.apply(Action::QuickTerminal(QuickOp::Show)).unwrap();
    wm.quick_terminal_mut().pane.line_discipline_mut().echo_enabled = false;
    wm.quick_terminal_mut().pane.line_discipline_mut().canonical_mode = true;
    wm.apply(Action::QuickTerminal(QuickOp::Minimize)).unwrap();
    assert!(wm.quick_has_pending_password());

    // Tray chip shows `PW` badge.
    let area = Rect::new(0, 0, 90, 24);
    let ws = wm.shell_layout(area).workspace;
    let chips = wm.tray_layout(ws).unwrap().chips;
    assert!(chips.iter().any(|c| c.text.contains("Q quick") && c.text.contains("PW")), "{chips:?}");

    // Bottom status row renders `QT:PW` with fkey bar enabled...
    let mut buf = ratatui::buffer::Buffer::empty(area);
    bilterm::ui::WorkspaceWidget::new(&wm).render(area, &mut buf);
    assert!(buffer_text(&buf).contains("QT:PW"));

    // ...and on active pane's OIA row when bottom fkey bar is disabled.
    wm.config_mut().show_dos_fkey_bar = false;
    let mut buf2 = ratatui::buffer::Buffer::empty(area);
    bilterm::ui::WorkspaceWidget::new(&wm).render(area, &mut buf2);
    assert!(buffer_text(&buf2).contains("QT:PW"));

    // Clearing echo-off removes both badges.
    wm.quick_terminal_mut().pane.line_discipline_mut().echo_enabled = true;
    assert!(!wm.quick_has_pending_password());
    let mut buf3 = ratatui::buffer::Buffer::empty(area);
    bilterm::ui::WorkspaceWidget::new(&wm).render(area, &mut buf3);
    assert!(!buffer_text(&buf3).contains("QT:PW"));
    let chips2 = wm.tray_layout(ws).unwrap().chips;
    assert!(!chips2.iter().any(|c| c.text.contains("PW")), "{chips2:?}");
}

#[test]
fn qt3_saved_session_roundtrip_restores_minimized_quick_terminal() {
    isolate();
    let mut wm = WindowManager::new_headless(24, 80);
    wm.config_mut().tray.enabled = Some(true);
    wm.apply(Action::QuickTerminal(QuickOp::Size(QuickPreset::HalfTop))).unwrap();
    wm.apply(Action::QuickTerminal(QuickOp::Minimize)).unwrap();
    wm.save_session("qt3").unwrap();

    let mut wm2 = WindowManager::new_headless(24, 80);
    wm2.config_mut().tray.enabled = Some(true);
    wm2.restore_session("qt3").unwrap();
    assert_eq!(wm2.quick_terminal().preset, QuickPreset::Minimize);
    assert!(!wm2.is_quick_terminal_visible());
    assert!(wm2.tray().contains_quick());

    wm2.apply(Action::QuickTerminal(QuickOp::Restore)).unwrap();
    assert!(wm2.is_quick_terminal_visible());
    assert_eq!(wm2.quick_terminal().preset, QuickPreset::HalfTop);
    assert!(!wm2.tray().contains_quick());
}
