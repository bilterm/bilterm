//! BW2 (`docs/plans/milestone-browser-window.md` 3.3 + 3.6):
//! Per-window float layer over a tiled session & occlusion-aware browser/video surfaces.
#![cfg(unix)]

use bilterm::action::{Action, BrowserOp, WindowModeOp};
use bilterm::api::{AutomationControlPlane, JsonValue, RPC_METHODS};
use bilterm::colon_command::parse_colon_command;
use bilterm::config::{BiltermConfig, FloatMode};
use bilterm::input::handle_wm_key_event;
use bilterm::pane::WindowKind;
use bilterm::ui::design::AppearanceProfile;
use bilterm::ui::menu_model::MENUBAR_CATEGORIES;
use bilterm::ui::modals::PALETTE_CATALOG;
use bilterm::ui::renderer::{GuiFrameSurface, GuiWorkspaceRenderer, WorkspaceFrameRenderer};
use bilterm::ui::surface_occlusion::{crop_rgba_to_subrect, largest_uncovered_rect};
use bilterm::ui::tui_media_gfx;
use bilterm::wm::drawer::menu::NavigatorMenuEntry;
use bilterm::wm::host_compose::ComposeSurface;
use bilterm::wm::window_drag::{DropZoneKind, float_zone_rect};
use bilterm::wm::window_manage::{WindowBulkOp, WindowManageOp};
use bilterm::wm::{SplitDirection, WindowManager, WorkspaceLayoutMode};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;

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

fn press(wm: &mut WindowManager, code: KeyCode) {
    let _ = handle_wm_key_event(wm, KeyEvent::new(code, KeyModifiers::NONE)).unwrap();
}

fn json(s: &str) -> JsonValue {
    JsonValue::parse(s).unwrap()
}

#[test]
fn float_mode_defaults_depend_on_profile_and_config() {
    let legacy = BiltermConfig::default();
    assert_eq!(legacy.effective_float_mode(), FloatMode::Session);

    let fresh = BiltermConfig::fresh_install();
    assert_eq!(fresh.effective_float_mode(), FloatMode::Window);

    let mut overridden = BiltermConfig::default();
    overridden.windows.float_mode = Some(FloatMode::Window);
    assert_eq!(overridden.effective_float_mode(), FloatMode::Window);

    let mut modern_session = BiltermConfig::default();
    modern_session.appearance.profile = Some(AppearanceProfile::Obsidian);
    modern_session.windows.float_mode = Some(FloatMode::Session);
    assert_eq!(modern_session.effective_float_mode(), FloatMode::Session);

    let parsed = BiltermConfig::from_toml_str("[windows]\nfloat_mode = \"window\"\n").unwrap();
    assert_eq!(parsed.windows.float_mode, Some(FloatMode::Window));
    assert_eq!(parsed.effective_float_mode(), FloatMode::Window);
}

#[test]
fn float_and_unfloat_restores_remembered_split_position_and_stays_tiled() {
    let (_g, _d) = sandbox();
    let screen = Rect::new(0, 0, 120, 36);
    let mut wm = WindowManager::new_headless(36, 120);
    let p1 = wm.active_pane_id();
    let p2 = wm.split_focused(SplitDirection::Vertical).unwrap();
    let p3 = wm.split_focused(SplitDirection::Horizontal).unwrap();
    wm.resize_all(screen).unwrap();

    let tiled_before = wm.compute_workspace_rects(screen);
    assert_eq!(tiled_before.len(), 3);
    let p2_rect_before = tiled_before.iter().find(|(id, _)| *id == p2).unwrap().1;

    // Float p2 over the tiled session.
    wm.apply(Action::WindowManage(WindowManageOp::Float {
        window_id: Some(p2),
        on: Some(true),
    }))
    .unwrap();
    assert_eq!(wm.layout_mode(), WorkspaceLayoutMode::Tiled);
    assert!(wm.is_floated(p2));
    assert!(!wm.is_floated(p1));
    assert!(!wm.is_floated(p3));
    assert!(!wm.split_tree().contains(p2), "floated window leaves the split tree");

    // Tiled panes expand to fill the workspace; p2 is rendered last (on top) as a float rect.
    let rects = wm.compute_workspace_rects(screen);
    assert_eq!(rects.len(), 3);
    assert_eq!(rects.last().unwrap().0, p2, "floated window draws on top of tiled windows");
    let p2_float_rect = rects.last().unwrap().1;
    assert!(
        p2_float_rect.width < screen.width && p2_float_rect.height < screen.height,
        "single floated window does not cover 100% of the tiled workspace: {p2_float_rect:?}"
    );
    let p1_rect_while_floated = rects.iter().find(|(id, _)| *id == p1).unwrap().1;
    assert!(p1_rect_while_floated.width >= p2_rect_before.width);

    // Focusing a tiled pane underneath keeps the floated pane above tiled panes in render order.
    assert!(wm.focus_and_raise(p1));
    let rects_after_focus = wm.compute_workspace_rects(screen);
    assert_eq!(rects_after_focus.last().unwrap().0, p2, "floated window stays above tiled panes");

    // Unfloat p2: returns to its remembered split position.
    wm.apply(Action::WindowManage(WindowManageOp::Unfloat {
        window_id: Some(p2),
    }))
    .unwrap();
    assert!(!wm.is_floated(p2));
    assert!(wm.split_tree().contains(p2));
    let rects_after = wm.compute_workspace_rects(screen);
    let p2_rect_after = rects_after.iter().find(|(id, _)| *id == p2).unwrap().1;
    assert_eq!(p2_rect_after, p2_rect_before, "unfloat must restore leaf split geometry");
}

#[test]
fn float_layer_persists_across_session_save_restore_and_session_parking() {
    let (_g, _d) = sandbox();
    let mut wm = WindowManager::new_headless(30, 100);
    let p1 = wm.active_pane_id();
    colon(&mut wm, ":browser window https://example.com").unwrap();
    let bw = wm.active_pane_id();
    assert_eq!(wm.pane(bw).unwrap().window_kind(), WindowKind::Browser);

    colon(&mut wm, &format!(":window float {bw} on")).unwrap();
    assert!(wm.is_floated(bw));

    // Move floated browser window to custom rect.
    wm.move_focused_pane_or_window(5, 3);
    assert_eq!(wm.layout_mode(), WorkspaceLayoutMode::Tiled, "moving a floated pane keeps Tiled mode");
    let expected_rect = wm.float_rect_for(bw, Rect::new(0, 0, 100, 30)).unwrap();

    // Park active session by switching to a new session, then switch back.
    let orig_session = wm.config().history_session.clone();
    colon(&mut wm, ":session new other").unwrap();
    assert!(!wm.is_floated(bw));
    colon(&mut wm, &format!(":session switch {orig_session}")).unwrap();
    assert!(wm.is_floated(bw));
    assert!(wm.pane(p1).is_some());
    assert_eq!(wm.float_rect_for(bw, Rect::new(0, 0, 100, 30)).unwrap(), expected_rect);

    // Save & restore snapshot round-trip.
    let saved = wm.snapshot_session("bw2");
    assert_eq!(saved.float_layer, vec![bw]);
    assert!(saved.split_tree.contains(bw), "saved split_tree holds full view for backward compat");
    let toml_text = toml::to_string_pretty(&saved).unwrap();
    assert!(toml_text.contains("float_layer"), "{toml_text}");

    let decoded: bilterm::wm::SavedWorkspaceSession = toml::from_str(&toml_text).unwrap();
    let mut fresh = WindowManager::new_headless(30, 100);
    fresh.apply_saved_session_snapshot(&decoded);
    assert_eq!(fresh.layout_mode(), WorkspaceLayoutMode::Tiled);
    assert!(fresh.is_floated(bw));
    assert!(!fresh.split_tree().contains(bw));
    assert_eq!(fresh.float_rect_for(bw, Rect::new(0, 0, 100, 30)).unwrap(), expected_rect);

    // Bulk tile unfloats all selected floated windows.
    fresh
        .apply(Action::WindowManage(WindowManageOp::Select(
            bilterm::wm::window_manage::WindowSelectTarget::All,
        )))
        .unwrap();
    fresh.apply(Action::WindowManage(WindowManageOp::Bulk(WindowBulkOp::Tile))).unwrap();
    assert!(!fresh.is_floated(bw));
    assert!(fresh.split_tree().contains(bw));
}

#[test]
fn drop_zone_float_respects_float_mode() {
    let (_g, _d) = sandbox();
    let area = Rect::new(0, 0, 100, 30);

    // Legacy ("session"): DropZoneKind::Float switches session to Stacked.
    let mut legacy = WindowManager::new_headless(30, 100);
    let a = legacy.active_pane_id();
    let _b = legacy.split_focused(SplitDirection::Vertical).unwrap();
    legacy.resize_all(area).unwrap();
    let f = float_zone_rect(area).unwrap();
    legacy.window_drag_update(a, f.x + 1, f.y + 1, area, None);
    assert_eq!(legacy.window_drag_view(area).unwrap().hover, Some(DropZoneKind::Float));
    legacy.window_drag_drop();
    assert_eq!(legacy.layout_mode(), WorkspaceLayoutMode::Stacked);
    assert!(!legacy.is_floated(a));

    // Modern ("window"): DropZoneKind::Float floats only the dragged window.
    let mut modern = WindowManager::new_headless(30, 100);
    modern.config_mut().windows.float_mode = Some(FloatMode::Window);
    let a = modern.active_pane_id();
    let b = modern.split_focused(SplitDirection::Vertical).unwrap();
    modern.resize_all(area).unwrap();
    let f = float_zone_rect(area).unwrap();
    modern.window_drag_update(a, f.x + 1, f.y + 1, area, None);
    assert_eq!(modern.window_drag_view(area).unwrap().hover, Some(DropZoneKind::Float));
    modern.window_drag_drop();
    assert_eq!(modern.layout_mode(), WorkspaceLayoutMode::Tiled);
    assert!(modern.is_floated(a));
    assert!(!modern.is_floated(b));
}

#[test]
fn every_surface_lowers_to_float_and_unfloat_with_same_result() {
    let (_g, _d) = sandbox();

    // 1. Action + colon parsing parity
    assert_eq!(
        parse_colon_command(":window float").unwrap().unwrap(),
        Action::WindowManage(WindowManageOp::Float { window_id: None, on: None })
    );
    assert_eq!(
        parse_colon_command(":window float 2 on").unwrap().unwrap(),
        Action::WindowManage(WindowManageOp::Float { window_id: Some(2), on: Some(true) })
    );
    assert_eq!(
        parse_colon_command(":window float 2 off").unwrap().unwrap(),
        Action::WindowManage(WindowManageOp::Float { window_id: Some(2), on: Some(false) })
    );
    assert_eq!(
        parse_colon_command(":window unfloat 2").unwrap().unwrap(),
        Action::WindowManage(WindowManageOp::Unfloat { window_id: Some(2) })
    );

    // 2. Keybindings, Palette, MenuBar, NavigatorMenu, RPC, MCP
    assert!(
        bilterm::input::window_mode_tables::WINDOW_MODE_BINDINGS
            .iter()
            .any(|(_, _, k, a)| *k == KeyCode::Char('O')
                && *a == Action::WindowManage(WindowManageOp::Float { window_id: None, on: None }))
    );
    assert!(PALETTE_CATALOG.iter().any(|e| e.0 == ":window float"));
    let win_menu = MENUBAR_CATEGORIES.iter().find(|c| c.title == "Window").unwrap();
    assert!(win_menu.items.iter().any(|i| i.command == ":window float"));
    assert!(NavigatorMenuEntry::ALL.iter().any(|e| e.label().to_lowercase().contains("float")));
    assert!(RPC_METHODS.contains(&"window.float"));
    let mcp_src = include_str!("../src/api/mcp.rs");
    assert!(mcp_src.contains("\"float\" => Some(\"window.float\")"));

    // 3. Window mode 'O' toggles float on active pane
    let mut wm = WindowManager::new_headless(30, 100);
    let p1 = wm.active_pane_id();
    let p2 = wm.split_focused(SplitDirection::Vertical).unwrap();
    wm.apply(Action::WindowMode(WindowModeOp::Enter)).unwrap();
    press(&mut wm, KeyCode::Char('O'));
    assert!(wm.is_floated(p2));
    assert!(!wm.is_floated(p1));
    press(&mut wm, KeyCode::Char('O'));
    assert!(!wm.is_floated(p2));

    // 4. RPC & MCP parity
    let mut cp = AutomationControlPlane::new_headless(30, 100);
    let _ = cp.wm.split_focused(SplitDirection::Vertical).unwrap();
    let res = cp.dispatch_method("window.float", &json(r#"{"window_id":2,"on":true}"#)).unwrap();
    assert_eq!(res.get("floated").and_then(JsonValue::as_bool), Some(true));
    assert!(cp.wm.is_floated(2));

    let mcp_out = cp
        .handle_mcp_line(
            r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"bilterm_window_manage","arguments":{"action":"float","window_id":2,"on":false}}}"#,
        )
        .unwrap();
    assert!(!mcp_out.contains("\"isError\":true"), "{mcp_out}");
    assert!(!cp.wm.is_floated(2));
}

#[test]
fn surface_occlusion_table_clips_and_drops_below_50_percent() {
    let target = Rect::new(10, 10, 40, 20); // area = 800

    // No occluders -> unchanged.
    assert_eq!(largest_uncovered_rect(target, &[]), Some(target));

    // Non-overlapping occluder -> unchanged.
    assert_eq!(
        largest_uncovered_rect(target, &[Rect::new(0, 0, 10, 10)]),
        Some(target)
    );

    // Drawer covers left 10 cols (uncovered 30x20 = 600 >= 400 -> kept).
    assert_eq!(
        largest_uncovered_rect(target, &[Rect::new(0, 0, 20, 40)]),
        Some(Rect::new(20, 10, 30, 20))
    );

    // Floating panel covers bottom 8 rows (uncovered 40x12 = 480 >= 400 -> kept).
    assert_eq!(
        largest_uncovered_rect(target, &[Rect::new(10, 22, 40, 10)]),
        Some(Rect::new(10, 10, 40, 12))
    );

    // Higher window covers left 25 cols (uncovered 15x20 = 300 < 400 -> dropped).
    assert_eq!(
        largest_uncovered_rect(target, &[Rect::new(5, 5, 30, 30)]),
        None
    );

    // Crop RGBA preserves exact subrectangle pixels.
    let mut rgba = vec![0u8; 4 * 4 * 4];
    for y in 0..4usize {
        for x in 0..4usize {
            let i = (y * 4 + x) * 4;
            rgba[i] = x as u8;
            rgba[i + 1] = y as u8;
            rgba[i + 2] = 99;
            rgba[i + 3] = 255;
        }
    }
    let (cw, ch, cropped) = crop_rgba_to_subrect(
        &rgba,
        4,
        4,
        Rect::new(0, 0, 4, 4),
        Rect::new(2, 1, 2, 2),
    );
    assert_eq!((cw, ch), (2, 2));
    assert_eq!(&cropped[0..4], &[2, 1, 99, 255]);
    assert_eq!(&cropped[12..16], &[3, 2, 99, 255]);
}

#[test]
fn thin_client_surfaces_keep_floated_browser_and_clip_under_drawer() {
    let (_g, _d) = sandbox();
    let screen = Rect::new(0, 0, 120, 36);
    let mut wm = WindowManager::new_headless(36, 120);
    colon(&mut wm, ":browser window https://example.com").unwrap();
    let bw = wm.active_pane_id();
    colon(&mut wm, &format!(":window float {bw} on")).unwrap();
    wm.resize_all(screen).unwrap();

    // Floated browser over tiled terminal MUST ship its surface candidate.
    let full_body = {
        let fr = wm.float_rect_for(bw, Rect::new(0, 0, 120, 36)).unwrap();
        Rect::new(fr.x + 1, fr.y + 2, fr.width - 2, fr.height - 4)
    };
    {
        let (_frame, cands) = wm.host_view().compose_with_surfaces_for(120, 36, true, ComposeSurface::Tui);
        let bw_cand = cands.iter().find(|c| c.media).expect("floated browser candidate must be emitted");
        assert_eq!(bw_cand.cols, full_body.width);
        assert_eq!(bw_cand.rows, full_body.height);
    }

    // Even with the drawer open, floated browser surface stays present (not dropped globally).
    wm.toggle_drawer();
    {
        let (_frame2, cands2) = wm.host_view().compose_with_surfaces_for(120, 36, true, ComposeSurface::Tui);
        assert!(
            cands2.iter().any(|c| c.media),
            "drawer covering <50% must clip rather than drop all surfaces"
        );
    }

    // A tiled browser covered >=50% by a floated terminal drops its surface; the floated terminal doesn't crash GUI masking.
    wm.toggle_drawer();
    let mut wm2 = WindowManager::new_headless(36, 120);
    let b1 = wm2.active_pane_id();
    colon(&mut wm2, ":browser open https://example.com").unwrap();
    let t2 = wm2.split_focused(SplitDirection::Vertical).unwrap();
    colon(&mut wm2, &format!(":window float {t2} on")).unwrap();
    wm2.resize_all(screen).unwrap();

    // In-process GUI composites textures without panicking and masks tiled media under higher floated pane.
    let mut renderer = GuiWorkspaceRenderer::default();
    let mut surface = GuiFrameSurface::default();
    renderer.render_workspace(&wm2, screen, &mut surface);
    if let Some(tex) = surface.images.iter().find(|img| img.id == 910_000 + b1 as u32) {
        let frect = wm2.float_rect_for(t2, screen).unwrap();
        let px_x = (u32::from(frect.x + 2) * u32::from(wm2.config().cell_width_px))
            .saturating_sub(tex.x_px);
        let px_y = (u32::from(frect.y + 2) * u32::from(wm2.config().cell_height_px))
            .saturating_sub(tex.y_px);
        if px_x < tex.width_px && px_y < tex.height_px {
            let idx = ((px_y * tex.width_px + px_x) as usize) * 4;
            assert_eq!(tex.rgba_bytes[idx + 3], 0, "tiled browser texture must be masked under floated pane");
        }
    }

    // Confirm tui_media_gfx::has_blocking_overlay no longer blocks on Drawer/Stacked alone when no rectless modal is open.
    let mut wm3 = WindowManager::new_headless(36, 120);
    let _ = wm3.apply(Action::Browser(BrowserOp::Window { url: Some("https://example.com".into()) })).unwrap();
    wm3.set_layout_mode(WorkspaceLayoutMode::Stacked);
    assert!(!tui_media_gfx::has_blocking_overlay(&wm3, screen));
}
