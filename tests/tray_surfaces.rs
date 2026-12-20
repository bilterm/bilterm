//! `TR1`: the minimize tray. Surface parity (keys, mouse, colon, RPC, MCP), layout restore,
//! the empty-session rule, rendering (TUI strip and GUI chips), persistence and parking, and the
//! Legacy guarantee (tray off: the `[_]` badge keeps its collapse).

use std::sync::Mutex;

use bilterm::action::Action;
use bilterm::api::{AutomationControlPlane, JsonValue};
use bilterm::colon_command::parse_colon_command;
use bilterm::input::{handle_wm_key_event, handle_wm_mouse_event};
use bilterm::ui::WorkspaceWidget;
use bilterm::ui::shell::ShellLayout;
use bilterm::wm::keyboard_focus::KeyboardOwner;
use bilterm::wm::tray::{TrayOp, TrayTarget};
use bilterm::wm::{SplitDirection, WindowManager, WorkspaceLayoutMode};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::widgets::Widget;

static ENV_LOCK: Mutex<()> = Mutex::new(());
const NONE: KeyModifiers = KeyModifiers::NONE;
const AREA: Rect = Rect { x: 0, y: 0, width: 120, height: 36 };

fn isolated<T>(f: impl FnOnce() -> T) -> T {
    let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("bilterm-tray-{}-{:?}", std::process::id(), std::thread::current().id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // Serialized by ENV_LOCK.
    unsafe {
        std::env::set_var("XDG_CONFIG_HOME", &dir);
        std::env::set_var("XDG_STATE_HOME", &dir);
        std::env::set_var("XDG_DATA_HOME", &dir);
        std::env::set_var("XDG_RUNTIME_DIR", &dir);
    }
    let out = f();
    let _ = std::fs::remove_dir_all(&dir);
    out
}

fn fixture(panes: usize, tray: bool) -> WindowManager {
    let mut wm = WindowManager::new_headless(AREA.height, AREA.width);
    wm.config_mut().tray.enabled = Some(tray);
    wm.config_mut().layout_autosave = false;
    for _ in 1..panes {
        wm.split_focused(SplitDirection::Vertical).unwrap();
    }
    wm.resize_all(AREA).unwrap();
    wm
}

fn colon(wm: &mut WindowManager, line: &str) {
    let action = parse_colon_command(line).unwrap_or_else(|| panic!("{line} parses")).unwrap_or_else(|e| panic!("{line}: {e}"));
    wm.apply(action).unwrap();
}

fn press(wm: &mut WindowManager, code: KeyCode) {
    handle_wm_key_event(wm, KeyEvent::new(code, NONE)).unwrap();
}

fn click(wm: &mut WindowManager, col: u16, row: u16) {
    let down = MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column: col, row, modifiers: NONE };
    handle_wm_mouse_event(wm, down, AREA).unwrap();
    let up = MouseEvent { kind: MouseEventKind::Up(MouseButton::Left), column: col, row, modifiers: NONE };
    handle_wm_mouse_event(wm, up, AREA).unwrap();
}

fn ws_of(wm: &WindowManager) -> Rect {
    ShellLayout::compute(AREA, wm.config(), wm.pane_count()).workspace
}

fn screen(wm: &WindowManager) -> Vec<String> {
    let mut buf = Buffer::empty(AREA);
    WorkspaceWidget::new(wm).render(AREA, &mut buf);
    (0..AREA.height).map(|y| (0..AREA.width).map(|x| buf[(x, y)].symbol().to_string()).collect()).collect()
}

fn visible_ids(wm: &WindowManager) -> Vec<usize> {
    let mut ids: Vec<usize> = wm.compute_workspace_rects(ws_of(wm)).into_iter().map(|(id, _)| id).collect();
    ids.sort_unstable();
    ids
}

fn minimized_ids(wm: &WindowManager) -> Vec<usize> {
    let mut ids: Vec<usize> = (1..=wm.pane_count()).filter(|id| wm.is_minimized(*id)).collect();
    ids.sort_unstable();
    ids
}

fn obj(entries: &[(&str, JsonValue)]) -> JsonValue {
    JsonValue::obj(entries.iter().map(|(k, v)| ((*k).to_string(), v.clone())).collect::<Vec<_>>())
}

// ---------------------------------------------------------------- minimize / restore

#[test]
fn minimize_hides_the_window_but_keeps_it_alive_and_restore_returns_the_layout() {
    isolated(|| {
        let mut wm = fixture(3, true);
        let tree = wm.split_tree().clone();
        assert_eq!(visible_ids(&wm), vec![1, 2, 3]);
        colon(&mut wm, ":window minimize 2");
        assert_eq!(minimized_ids(&wm), vec![2]);
        assert_eq!(visible_ids(&wm), vec![1, 3], "the window leaves the layout");
        assert_eq!(wm.pane_count(), 3, "and keeps running (still a pane)");
        assert!(wm.tray_strip_visible());
        colon(&mut wm, ":window restore");
        assert_eq!(visible_ids(&wm), vec![1, 2, 3]);
        assert_eq!(wm.split_tree(), &tree, "the split tree is identical after restore");
        assert_eq!(wm.active_pane_id(), 2, "restore focuses and raises");
    });
}

#[test]
fn minimizing_the_focused_window_moves_focus_to_another_one() {
    isolated(|| {
        let mut wm = fixture(3, true);
        let focused = wm.active_pane_id();
        colon(&mut wm, ":window minimize");
        assert_ne!(wm.active_pane_id(), focused);
        assert!(wm.is_minimized(focused));
        assert!(!wm.is_minimized(wm.active_pane_id()));
    });
}

#[test]
fn zoom_and_float_geometry_and_tab_order_survive_a_round_trip() {
    isolated(|| {
        let mut wm = fixture(3, true);
        wm.focus_and_raise(2);
        wm.toggle_zoom();
        colon(&mut wm, ":window minimize 2");
        assert!(wm.zoomed_pane().is_none());
        colon(&mut wm, ":window restore 2");
        assert_eq!(wm.zoomed_pane(), Some(2), "zoom comes back");
        wm.toggle_zoom();

        colon(&mut wm, ":layout stacked");
        let area = wm.effective_workspace_area(ws_of(&wm));
        wm.z_stack_mut().set_window_rect(1, Rect::new(area.x + 3, area.y + 2, 40, 12), area);
        let before: Vec<_> = wm.compute_workspace_rects(ws_of(&wm)).into_iter().filter(|(id, _)| *id == 1).collect();
        colon(&mut wm, ":window minimize 1");
        assert!(wm.compute_workspace_rects(ws_of(&wm)).iter().all(|(id, _)| *id != 1));
        colon(&mut wm, ":window restore 1");
        let after: Vec<_> = wm.compute_workspace_rects(ws_of(&wm)).into_iter().filter(|(id, _)| *id == 1).collect();
        assert_eq!(after, before, "the custom float rect is unchanged");

        colon(&mut wm, ":layout tabbed");
        let tabs = wm.tab_order();
        colon(&mut wm, ":window minimize 2");
        assert_eq!(wm.tab_order(), tabs.iter().copied().filter(|i| *i != 2).collect::<Vec<_>>());
        colon(&mut wm, ":window restore 2");
        assert_eq!(wm.tab_order(), tabs, "tab order is identical");
    });
}

#[test]
fn minimizing_the_last_window_leaves_an_empty_workspace_and_never_ends_the_session() {
    isolated(|| {
        let mut wm = fixture(2, true);
        colon(&mut wm, ":session on-empty end");
        colon(&mut wm, ":window minimize 1");
        colon(&mut wm, ":window minimize 2");
        assert_eq!(wm.pane_count(), 2);
        assert!(!wm.is_session_empty());
        assert!(visible_ids(&wm).is_empty(), "nothing is laid out");
        assert!(!wm.should_quit());
        assert_eq!(wm.keyboard_owner(), KeyboardOwner::Tray, "the tray is the only thing to type into");
        colon(&mut wm, ":window restore last");
        assert_eq!(visible_ids(&wm), vec![2]);
        colon(&mut wm, ":window restore last");
        assert_eq!(visible_ids(&wm), vec![1, 2]);
        let t = wm.split_tree().clone();
        assert_eq!(t.leaves().len(), 2);
    });
}

#[test]
fn a_closed_window_leaves_the_tray_and_ids_stay_consistent() {
    isolated(|| {
        let mut wm = fixture(3, true);
        colon(&mut wm, ":window minimize 2");
        colon(&mut wm, ":tray close 1");
        assert_eq!(wm.pane_count(), 2);
        assert!(wm.tray().items.is_empty());
        assert!(!wm.tray_strip_visible());
    });
}

// ---------------------------------------------------------------- Legacy guarantee

#[test]
fn with_the_tray_disabled_minimize_is_the_old_collapse() {
    isolated(|| {
        let mut wm = fixture(2, false);
        assert!(!wm.tray_enabled());
        colon(&mut wm, ":window minimize 2");
        assert!(wm.tray().items.is_empty(), "no tray item");
        assert!(wm.z_stack().is_minimized(2), "collapsed to a title bar");
        assert!(!wm.is_minimized(2));
        assert_eq!(wm.tray_strip_rect(ws_of(&wm)), None);
        colon(&mut wm, ":window shade 2");
        assert!(!wm.z_stack().is_minimized(2));
    });
}

#[test]
fn an_empty_tray_carves_nothing() {
    isolated(|| {
        let on = fixture(2, true);
        let off = fixture(2, false);
        assert_eq!(on.compute_workspace_rects(ws_of(&on)), off.compute_workspace_rects(ws_of(&off)));
        assert_eq!(screen(&on), screen(&off), "byte-identical frame while nothing is minimized");
    });
}

// ---------------------------------------------------------------- rendering

#[test]
fn the_strip_is_drawn_at_the_bottom_of_the_workspace_and_hit_testable() {
    isolated(|| {
        let mut wm = fixture(3, true);
        colon(&mut wm, ":window minimize 2");
        colon(&mut wm, ":window minimize 3");
        let ws = ws_of(&wm);
        let strip = wm.tray_strip_rect(ws).expect("strip");
        assert_eq!(strip.y, ws.y + ws.height - 1);
        let rows = screen(&wm);
        let line = &rows[strip.y as usize];
        assert!(line.starts_with("TRAY"), "{line}");
        assert!(line.contains("[1 ") && line.contains("[2 "), "{line}");
        assert!(line.is_ascii(), "ASCII only: {line}");
        let layout = wm.tray_layout(ws).unwrap();
        assert_eq!(layout.chips.len(), 2);
        assert!(layout.chips.iter().all(|c| c.rect.y == strip.y));
        // Panes never overlap the strip.
        assert!(wm.compute_workspace_rects(ws).iter().all(|(_, r)| r.y + r.height <= strip.y));
    });
}

#[test]
fn the_gui_draws_one_vector_chip_per_item_from_the_same_layout() {
    isolated(|| {
        let mut wm = fixture(3, true);
        colon(&mut wm, ":window minimize 2");
        colon(&mut wm, ":window minimize 3");
        let ws = ws_of(&wm);
        let layout = wm.tray_layout(ws).unwrap();
        let chips = bilterm::ui::tray_gui::chip_rects_px(&wm, ws, 9, 18);
        assert_eq!(chips.len(), layout.chips.len());
        for ((_, [x, _, w, h]), c) in chips.iter().zip(&layout.chips) {
            assert_eq!(*x, u32::from(c.rect.x - layout.strip.x) * 9);
            assert_eq!(*w, u32::from(c.rect.width) * 9);
            assert_eq!(*h, 14);
        }
        let tex = bilterm::ui::tray_gui::draw_tray_vector(&wm, ws, AREA, 9, 18).expect("texture");
        assert_eq!((tex.width_px, tex.height_px), (u32::from(layout.strip.width) * 9, 18));
        assert_eq!(tex.rgba_bytes.len(), (tex.width_px * tex.height_px * 4) as usize);
        assert_eq!((tex.x_px, tex.y_px), (u32::from(layout.strip.x) * 9, u32::from(layout.strip.y) * 18), "at the strip's pixels");
    });
}

fn gui_images(wm: &mut WindowManager) -> Vec<bilterm::ui::renderer::GuiImageTexture> {
    use bilterm::ui::renderer::{GuiFrameSurface, GuiWorkspaceRenderer};
    wm.set_gui_surface(true);
    let mut surface = GuiFrameSurface::default();
    GuiWorkspaceRenderer::new(9, 18).render_workspace_with_cell_size(wm, AREA, 9, 18, &mut surface);
    surface.images
}

fn alpha_at(t: &bilterm::ui::renderer::GuiImageTexture, x: u32, y: u32) -> u8 {
    t.rgba_bytes[((y * t.width_px + x) * 4 + 3) as usize]
}

#[test]
fn the_gui_surface_carries_the_tray_texture_only_while_the_tray_has_items() {
    use bilterm::ui::tray_gui::TRAY_TEXTURE_ID;
    isolated(|| {
        let mut wm = fixture(3, true);
        assert!(gui_images(&mut wm).iter().all(|t| t.id != TRAY_TEXTURE_ID), "empty tray: no strip, no texture");
        colon(&mut wm, ":window minimize 3");
        let ws = ws_of(&wm);
        let strip = wm.tray_strip_rect(ws).unwrap();
        let imgs = gui_images(&mut wm);
        let t = imgs.iter().find(|t| t.id == TRAY_TEXTURE_ID).expect("tray texture");
        assert_eq!((t.x_px, t.y_px), (u32::from(strip.x) * 9, u32::from(strip.y) * 18));
        assert_eq!((t.width_px, t.height_px), (u32::from(strip.width) * 9, 18));
        assert_eq!(alpha_at(t, 0, 0), 255);
        assert_eq!(imgs.last().map(|t| t.id), Some(TRAY_TEXTURE_ID), "kept above the pane canvases");
        colon(&mut wm, ":tray restore 1");
        assert!(gui_images(&mut wm).iter().all(|t| t.id != TRAY_TEXTURE_ID), "restored: texture gone");
    });
}

#[test]
fn a_window_over_the_strip_clips_the_tray_texture() {
    use bilterm::ui::tray_gui::TRAY_TEXTURE_ID;
    isolated(|| {
        let mut wm = fixture(3, true);
        colon(&mut wm, ":window minimize 3");
        let ws = ws_of(&wm);
        let strip = wm.tray_strip_rect(ws).unwrap();
        // A floating window is drawn after the strip, so it hides the strip pixels under it.
        wm.apply(Action::GroupView(bilterm::wm::group_view::op::GroupViewOp::Open)).unwrap();
        wm.apply(Action::GroupView(bilterm::wm::group_view::op::GroupViewOp::SetRect { x: 10, y: 20, w: 60, h: 40 })).unwrap();
        let modal = wm.group_view_rect(ws).expect("window is open");
        assert!(modal.y <= strip.y && strip.y < modal.y + modal.height, "the window covers the strip row: {modal:?} {strip:?}");
        let imgs = gui_images(&mut wm);
        let t = imgs.iter().find(|t| t.id == TRAY_TEXTURE_ID).expect("strip part outside the modal stays");
        let inside = u32::from(modal.x.max(strip.x) - strip.x) * 9 + 1;
        assert_eq!(alpha_at(t, inside, 0), 0, "pixels under the window are transparent");
        assert_eq!(alpha_at(t, 0, 0), 255, "label pixels outside it stay");
    });
}

// ---------------------------------------------------------------- surface parity

fn state(wm: &WindowManager) -> (Vec<usize>, Vec<usize>) {
    (minimized_ids(wm), visible_ids(wm))
}

#[test]
fn every_surface_minimizes_and_restores_the_same_way() {
    isolated(|| {
        let reference = {
            let mut wm = fixture(3, true);
            wm.apply(Action::Tray(TrayOp::Minimize { target: Some(TrayTarget::Window(3)) })).unwrap();
            state(&wm)
        };
        assert_eq!(reference.0, vec![3]);

        // Colon.
        let mut wm = fixture(3, true);
        colon(&mut wm, ":window minimize 3");
        assert_eq!(state(&wm), reference);
        colon(&mut wm, ":tray restore 1");
        assert!(minimized_ids(&wm).is_empty());

        // Keys: Window mode `_` minimizes the focused window (pane 3), `+` restores it.
        let mut wm = fixture(3, true);
        colon(&mut wm, ":wmode on");
        press(&mut wm, KeyCode::Char('_'));
        assert_eq!(state(&wm), reference);
        press(&mut wm, KeyCode::Char('+'));
        assert!(minimized_ids(&wm).is_empty());

        // RPC.
        let mut cp = AutomationControlPlane::new_headless(AREA.height, AREA.width);
        cp.wm.config_mut().tray.enabled = Some(true);
        cp.wm.split_focused(SplitDirection::Vertical).unwrap();
        cp.wm.split_focused(SplitDirection::Vertical).unwrap();
        cp.wm.resize_all(AREA).unwrap();
        let r = cp.dispatch_method("tray.minimize", &obj(&[("window_id", JsonValue::Number(3))])).unwrap();
        assert_eq!(r.get("items").and_then(JsonValue::as_array).map(<[JsonValue]>::len), Some(1));
        assert_eq!(minimized_ids(&cp.wm), vec![3]);
        let list = cp.dispatch_method("tray.list", &obj(&[])).unwrap();
        assert_eq!(list.get("items").and_then(JsonValue::as_array).map(<[JsonValue]>::len), Some(1));
        let wl = cp.dispatch_method("window.list", &obj(&[])).unwrap();
        let w3 = wl.get("windows").and_then(JsonValue::as_array).unwrap().iter().find(|w| w.get("id").and_then(JsonValue::as_usize) == Some(3)).unwrap().clone();
        assert_eq!(w3.get("minimized").and_then(JsonValue::as_bool), Some(true));
        let pl = cp.dispatch_method("pane.list", &obj(&[])).unwrap();
        assert!(pl.get("panes").and_then(JsonValue::as_array).is_some_and(|a| a.iter().any(|p| p.get("minimized").and_then(JsonValue::as_bool) == Some(true))) || pl.to_json_string().contains("\"minimized\":true"));
        cp.dispatch_method("tray.restore", &obj(&[("item", JsonValue::Number(1))])).unwrap();
        assert!(minimized_ids(&cp.wm).is_empty());
        assert!(cp.dispatch_method("tray.close", &obj(&[])).is_err(), "missing item is refused");

        // MCP.
        let mut cp = AutomationControlPlane::new_headless(AREA.height, AREA.width);
        cp.wm.config_mut().tray.enabled = Some(true);
        cp.wm.split_focused(SplitDirection::Vertical).unwrap();
        cp.wm.split_focused(SplitDirection::Vertical).unwrap();
        cp.wm.resize_all(AREA).unwrap();
        let out = cp.handle_mcp_line(r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"bilterm_window_manage","arguments":{"action":"minimize","window_id":3}}}"#);
        assert!(out.is_some());
        assert_eq!(minimized_ids(&cp.wm), vec![3]);
        let _ = cp.handle_mcp_line(r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"bilterm_window_manage","arguments":{"action":"restore"}}}"#);
        assert!(minimized_ids(&cp.wm).is_empty());

        // Mouse: the `[_]` title badge minimizes; a click on the chip restores.
        let mut wm = fixture(2, true);
        let ws = ws_of(&wm);
        let (_, outer) = wm
            .compute_workspace_rects(ws)
            .into_iter()
            .find(|(id, _)| *id == 2)
            .unwrap();
        wm.focus_and_raise(2);
        let mut hit = None;
        for col in outer.x..outer.x + outer.width {
            let mut probe = fixture(2, true);
            probe.focus_and_raise(2);
            click(&mut probe, col, outer.y);
            if probe.is_minimized(2) {
                hit = Some(col);
                break;
            }
        }
        let col = hit.expect("the [_] badge minimizes");
        click(&mut wm, col, outer.y);
        assert!(wm.is_minimized(2));
        let layout = wm.tray_layout(ws_of(&wm)).unwrap();
        let chip = &layout.chips[0];
        click(&mut wm, chip.rect.x + 1, chip.rect.y);
        assert!(minimized_ids(&wm).is_empty(), "chip click restores");
    });
}

#[test]
fn tray_keys_navigate_restore_reorder_and_close() {
    isolated(|| {
        let mut wm = fixture(4, true);
        for id in [2, 3, 4] {
            colon(&mut wm, &format!(":window minimize {id}"));
        }
        colon(&mut wm, ":tray focus");
        assert_eq!(wm.keyboard_owner(), KeyboardOwner::Tray);
        assert_eq!(wm.tray().cursor, 0);
        press(&mut wm, KeyCode::Right);
        assert_eq!(wm.tray().cursor, 1);
        handle_wm_key_event(&mut wm, KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT)).unwrap();
        assert_eq!(wm.tray().cursor, 2, "Shift+Right moves the item");
        press(&mut wm, KeyCode::Home);
        assert_eq!(wm.tray().cursor, 0);
        press(&mut wm, KeyCode::Char('x'));
        assert_eq!(wm.pane_count(), 3, "x closes the cursor item");
        press(&mut wm, KeyCode::Char('1'));
        assert_eq!(minimized_ids(&wm).len(), 1, "digit 1 restores item 1");
        assert_eq!(wm.keyboard_owner(), KeyboardOwner::Pane, "restore hands the keyboard to the window");
        colon(&mut wm, ":tray focus");
        press(&mut wm, KeyCode::Esc);
        assert_eq!(wm.keyboard_owner(), KeyboardOwner::Pane);
    });
}

// ---------------------------------------------------------------- persistence

#[test]
fn session_file_round_trip_and_parking_keep_the_tray() {
    isolated(|| {
        let mut wm = fixture(3, true);
        let tree = wm.split_tree().clone();
        colon(&mut wm, ":window minimize 2");
        colon(&mut wm, ":window minimize 3");
        let snap = wm.snapshot_session("tray");
        assert_eq!(snap.tray.len(), 2);
        assert_eq!(snap.split_tree, tree, "the file holds the full view, so older builds show every window");
        let toml = toml::to_string_pretty(&snap).unwrap();
        let back: bilterm::wm::SavedWorkspaceSession = toml::from_str(&toml).unwrap();
        assert_eq!(back, snap);

        let mut other = fixture(1, true);
        other.apply_saved_session_snapshot(&back);
        assert_eq!(minimized_ids(&other), vec![2, 3]);
        assert_eq!(visible_ids(&other), vec![1]);
        colon(&mut other, ":window restore last");
        colon(&mut other, ":window restore last");
        assert_eq!(other.split_tree(), &tree, "the layout comes back exactly after a reload");

        // Old file (no `tray` key) and a disabled tray both show every window.
        let mut legacy = back.clone();
        legacy.tray.clear();
        let mut plain = fixture(1, true);
        plain.apply_saved_session_snapshot(&legacy);
        assert!(minimized_ids(&plain).is_empty());
        let mut off = fixture(1, false);
        off.apply_saved_session_snapshot(&back);
        assert!(minimized_ids(&off).is_empty());
        assert_eq!(visible_ids(&off), vec![1, 2, 3]);

        // Parking: the tray travels with the session.
        colon(&mut wm, ":session new other");
        assert!(wm.tray().items.is_empty(), "a new session starts with an empty tray");
        colon(&mut wm, &format!(":session switch {}", "default"));
        assert_eq!(minimized_ids(&wm), vec![2, 3], "back in the first session the windows are still minimized");
    });
}

#[test]
fn layout_mode_is_untouched_by_minimize() {
    isolated(|| {
        let mut wm = fixture(2, true);
        colon(&mut wm, ":window minimize 2");
        assert_eq!(wm.layout_mode(), WorkspaceLayoutMode::Tiled, "the old collapse forced Stacked; the tray does not");
    });
}

// ---- TR2: badges, drawer `_` + preview, right-click menu, strip drag reorder, MinimizeOthers/RestoreAll, migration ----

#[test]
fn tr2_badges_update_live_while_minimized() {
    isolated(|| {
        let mut wm = fixture(2, true);
        colon(&mut wm, ":window minimize 2");
        let ws = ws_of(&wm);
        // Initially no new output or bell.
        assert!(!wm.tray_layout(ws).unwrap().chips[0].text.contains('*'));

        // New output arrives while minimized -> '*' badge appears and attention when bell/agent set.
        wm.pane_mut(2).unwrap().process_pty_output(b"build complete\r\n");
        let txt = wm.tray_layout(ws).unwrap().chips[0].text.clone();
        assert!(txt.contains('*') && txt.is_ascii(), "{txt}");

        // Ring bell -> '!' badge appears; password prompt / exited shell on minimized window also needs attention.
        wm.pane_mut(2).unwrap().vt_mut().ring_bell();
        let txt_bell = wm.tray_layout(ws).unwrap().chips[0].text.clone();
        assert!(txt_bell.contains("!"), "{txt_bell}");

        // Minimizing the sole window still treats it as background for attention.
        colon(&mut wm, ":window minimize 1");
        wm.pane_mut(1).unwrap().line_discipline_mut().echo_enabled = false;
        wm.pane_mut(1).unwrap().line_discipline_mut().canonical_mode = true;
        assert!(wm.pane_needs_attention(1), "minimized active pane still counts as background");
        let txt1 = wm.tray_layout(ws).unwrap().chips[1].text.clone();
        assert!(txt1.contains('!') && txt1.is_ascii(), "{txt1}");
    });
}

#[test]
fn tr2_drawer_underscore_tag_and_preview_restore() {
    isolated(|| {
        let mut wm = fixture(2, true);
        colon(&mut wm, ":window minimize 2");
        let rows = wm.drawer_rows();
        let p2_row = rows
            .iter()
            .find(|r| r.kind == bilterm::wm::drawer::DrawerRowKind::Pane(2))
            .expect("minimized window stays in drawer");
        assert!(
            p2_row.title.starts_with("_ ") || p2_row.mode_badges.contains(&"_".to_string()),
            "{p2_row:?}"
        );

        // Preview commit restores the minimized pane.
        let p2_idx = rows
            .iter()
            .position(|r| r.kind == bilterm::wm::drawer::DrawerRowKind::Pane(2))
            .unwrap();
        wm.drawer_mut().open = true;
        wm.drawer_mut().selected_index = p2_idx;
        assert!(wm.commit_drawer_preview());
        assert!(!wm.is_minimized(2), "drawer preview commit restores tray window");
        assert_eq!(wm.active_pane_id(), 2);
    });
}

#[test]
fn tr2_right_click_menu_and_strip_drag_reorder() {
    isolated(|| {
        let mut wm = fixture(4, true);
        colon(&mut wm, ":window minimize 2");
        colon(&mut wm, ":window minimize 3");
        colon(&mut wm, ":window minimize 4");
        let ws = ws_of(&wm);
        let chips = wm.tray_layout(ws).unwrap().chips;
        let c0 = chips[0].rect;
        let c2 = chips[2].rect;

        // Drag chip 0 onto chip 2 -> reorders 2 to the end (`[3, 4, 2]`).
        let down = MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column: c0.x + 1, row: c0.y, modifiers: NONE };
        let drag = MouseEvent { kind: MouseEventKind::Drag(MouseButton::Left), column: c2.x + 1, row: c2.y, modifiers: NONE };
        let up = MouseEvent { kind: MouseEventKind::Up(MouseButton::Left), column: c2.x + 1, row: c2.y, modifiers: NONE };
        handle_wm_mouse_event(&mut wm, down, AREA).unwrap();
        handle_wm_mouse_event(&mut wm, drag, AREA).unwrap();
        handle_wm_mouse_event(&mut wm, up, AREA).unwrap();
        let order: Vec<_> = wm.tray().items.iter().filter_map(|i| match i.target {
            TrayTarget::Window(id) => Some(id),
            TrayTarget::QuickTerminal => None,
        }).collect();
        assert_eq!(order, vec![3, 4, 2]);
        assert_eq!(minimized_ids(&wm).len(), 3, "drag did not falsely restore");

        // Right-click on chip 0 opens the tray context menu, clicking "Close" closes pane #3.
        let chips = wm.tray_layout(ws).unwrap().chips;
        let rclick = MouseEvent { kind: MouseEventKind::Down(MouseButton::Right), column: chips[0].rect.x + 1, row: chips[0].rect.y, modifiers: NONE };
        handle_wm_mouse_event(&mut wm, rclick, AREA).unwrap();
        assert!(wm.tray().menu.is_some());
        let (_mrect, entries) = bilterm::ui::tray_ui::tray_menu_layout(&wm, AREA).expect("menu layout");
        let (_, _, close_rect) = entries.into_iter().find(|(_, e, _)| *e == bilterm::wm::tray::TrayMenuEntry::Close).unwrap();
        click(&mut wm, close_rect.x + 1, close_rect.y);
        assert!(wm.tray().menu.is_none());
        assert_eq!(wm.pane_count(), 3, "menu Close closed window #3");
    });
}

#[test]
fn tr2_minimize_others_and_restore_all_surfaces() {
    isolated(|| {
        let mut cp = AutomationControlPlane::new_headless(AREA.height, AREA.width);
        cp.wm.config_mut().tray.enabled = Some(true);
        for _ in 0..3 {
            cp.wm.split_focused(SplitDirection::Vertical).unwrap();
        }
        cp.wm.focus_and_raise(2);

        // RPC minimize {others: true}
        cp.dispatch_method("tray.minimize", &obj(&[("others", JsonValue::Bool(true))])).unwrap();
        assert_eq!(minimized_ids(&cp.wm), vec![1, 3, 4]);
        assert_eq!(visible_ids(&cp.wm), vec![2]);

        // RPC restore {all: true}
        cp.dispatch_method("tray.restore", &obj(&[("all", JsonValue::Bool(true))])).unwrap();
        assert!(minimized_ids(&cp.wm).is_empty());
        assert_eq!(visible_ids(&cp.wm), vec![1, 2, 3, 4]);

        // Colon & MCP parity
        colon(&mut cp.wm, ":window minimize others");
        assert_eq!(minimized_ids(&cp.wm).len(), 3);
        let out = cp.handle_mcp_line(r#"{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"bilterm_window_manage","arguments":{"action":"restore","all":true}}}"#);
        assert!(out.is_some());
        assert!(minimized_ids(&cp.wm).is_empty());
    });
}

#[test]
fn tr2_legacy_z_geometries_minimized_migration() {
    isolated(|| {
        let wm = fixture(3, true);
        let mut snap = wm.snapshot_session("legacy");
        assert!(snap.tray.is_empty());
        snap.z_geometries.insert(
            "2".to_string(),
            bilterm::wm::FloatingWindowGeometry {
                x_offset: Some(4),
                y_offset: Some(2),
                width: Some(40),
                height: Some(12),
                minimized: true,
            },
        );

        // Tray enabled -> migrates z_geometries["2"].minimized into tray, clears g.minimized in ZStack.
        let mut on = fixture(1, true);
        on.apply_saved_session_snapshot(&snap);
        assert!(on.is_minimized(2));
        assert!(!on.z_stack().is_minimized(2));

        // Tray disabled -> keeps old collapsed title-bar geometry untouched.
        let mut off = fixture(1, false);
        off.apply_saved_session_snapshot(&snap);
        assert!(!off.is_minimized(2));
        assert!(off.z_stack().is_minimized(2));
    });
}
