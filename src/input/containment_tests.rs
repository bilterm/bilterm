//! Input containment (`INPUT-C1`): nothing aimed at the topmost overlay (mouse, paste, key) may
//! reach a surface drawn below it. One matrix covers every overlay.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use super::{AppAction, handle_wm_key_event, handle_wm_mouse_event, handle_wm_paste_event};
use crate::action::Action;
use crate::pane::{CompositePane, PaneId};
use crate::wm::SplitDirection;
use crate::wm::keyboard_focus::KeyboardOwner;
use crate::wm::quick_terminal::{QuickOp, QuickPreset};
use crate::wm::{Focus, WindowManager, rect_contains};

const SCREEN: Rect = Rect { x: 0, y: 0, width: 160, height: 48 };

#[derive(Clone, Copy, Debug, PartialEq)]
enum Below {
    /// A full-screen child with SGR mouse tracking: any leaked byte shows in `last_pty_write`.
    RawChild,
    /// The floating prompt: a leaked paste or key shows in its text.
    Prompt,
    /// A focused editor window: a leaked paste or key shows in its buffer.
    Editor,
}

#[derive(Clone, Copy, Debug)]
enum Overlay {
    Quick,
    QuickFull,
    Drawer,
    McpUnpinned,
    McpPinned,
    Help,
    Inspector,
    Version,
    Palette,
    Find,
    Menubar,
    ExitGuard,
    Rename,
    Window(KeyboardOwner),
}

const OVERLAYS: [Overlay; 27] = {
    use KeyboardOwner as K;
    use Overlay::{Window as W, *};
    [
        Quick, QuickFull, Drawer, McpUnpinned, McpPinned, Help, Inspector, Version, Palette, Find, Menubar,
        ExitGuard, Rename, W(K::AgentsWindow), W(K::AgentsList), W(K::SessionMap), W(K::Clipboard), W(K::Wall),
        W(K::TrafficMonitor), W(K::CommandWindow), W(K::ScriptStudio), W(K::Fonts), W(K::Daemon),
        W(K::AgentsHud), W(K::GroupView), W(K::Tray), Quick,
    ]
};

fn open(wm: &mut WindowManager, overlay: Overlay) -> Option<Rect> {
    let ws = wm.shell_layout(SCREEN).workspace;
    let rect = match overlay {
        Overlay::Quick => {
            wm.apply(Action::QuickTerminal(QuickOp::Show)).unwrap();
            Some(wm.quick_terminal().overlay_rect(ws))
        }
        Overlay::QuickFull => {
            wm.apply(Action::QuickTerminal(QuickOp::Size(QuickPreset::Full))).unwrap();
            Some(wm.quick_terminal().overlay_rect(ws))
        }
        Overlay::Drawer => {
            assert!(wm.take_keyboard(KeyboardOwner::Drawer) || { wm.toggle_drawer(); true });
            wm.take_keyboard(KeyboardOwner::Drawer);
            wm.drawer_rect(ws)
        }
        Overlay::McpUnpinned | Overlay::McpPinned => {
            run(wm, ":mcp");
            wm.mcp_console_mut().set_pinned(matches!(overlay, Overlay::McpPinned));
            wm.mcp_console_mut().focused = true;
            wm.mcp_console().panel_rect(ws)
        }
        Overlay::Help => {
            wm.toggle_help();
            wm.active_modal_rect(ws)
        }
        Overlay::Inspector => {
            wm.toggle_inspector();
            wm.active_modal_rect(ws)
        }
        Overlay::Version => {
            run(wm, ":version");
            wm.active_modal_rect(ws)
        }
        Overlay::Palette => {
            wm.toggle_palette();
            wm.active_modal_rect(ws)
        }
        Overlay::Find => {
            run(wm, ":find history");
            wm.active_modal_rect(ws)
        }
        Overlay::Menubar => {
            wm.set_menubar_open_category(Some(0));
            Some(crate::ui::modals::menubar_dropdown_rect(0, ws))
        }
        Overlay::ExitGuard => {
            wm.open_exit_guard("test");
            Some(wm.active_modal_rect(ws).unwrap_or(ws))
        }
        Overlay::Rename => {
            wm.open_window_rename_dialog(None);
            Some(ws)
        }
        Overlay::Window(owner) => {
            match owner {
                KeyboardOwner::AgentsWindow => wm.open_agents_window(None),
                KeyboardOwner::AgentsList => wm.open_agents_list(),
                KeyboardOwner::SessionMap => wm.open_session_map(),
                KeyboardOwner::Clipboard => run(wm, ":clipboard window"),
                KeyboardOwner::Wall => run(wm, ":wall open"),
                KeyboardOwner::TrafficMonitor => run(wm, ":traffic"),
                KeyboardOwner::CommandWindow => wm.open_command_window(),
                KeyboardOwner::ScriptStudio => wm.open_script_studio(),
                KeyboardOwner::Fonts => wm.open_fonts_window(),
                KeyboardOwner::Daemon => wm.open_daemon_window(),
                KeyboardOwner::AgentsHud => run(wm, ":agents hud"),
                KeyboardOwner::GroupView => run(wm, ":groupview"),
                KeyboardOwner::Tray => {
                    let target = Some(crate::wm::tray::TrayTarget::Window(1));
                    wm.apply(Action::Tray(crate::wm::tray::TrayOp::Minimize { target })).unwrap();
                }
                _ => unreachable!(),
            }
            wm.take_keyboard(owner);
            match owner {
                KeyboardOwner::AgentsWindow => wm.agents_window_rect(ws),
                KeyboardOwner::AgentsList => wm.agents_list_rect(ws),
                KeyboardOwner::SessionMap => wm.session_map_rect(ws),
                KeyboardOwner::Clipboard => wm.clipboard_window_rect(ws),
                KeyboardOwner::Wall => wm.wall_window_rect(ws),
                KeyboardOwner::TrafficMonitor => wm.traffic_monitor_rect(ws),
                KeyboardOwner::CommandWindow => wm.command_window_rect(ws),
                KeyboardOwner::ScriptStudio => wm.script_studio_rect(ws),
                KeyboardOwner::Fonts => wm.fonts_window_rect(ws),
                KeyboardOwner::Daemon => wm.daemon_window_rect(ws),
                KeyboardOwner::AgentsHud => wm.agents_hud_rect(ws),
                KeyboardOwner::GroupView => wm.group_view_rect(ws),
                KeyboardOwner::Tray => wm.tray_strip_rect(ws),
                _ => unreachable!(),
            }
        }
    };
    wm.settle_keyboard_owner();
    rect
}

fn run(wm: &mut WindowManager, command: &str) {
    let action = crate::colon_command::parse_colon_command(command).expect(command).unwrap();
    wm.apply(action).unwrap();
}

/// Two side-by-side windows; returns the manager ready for an overlay to be opened on top.
fn workspace(below: Below) -> WindowManager {
    let mut wm = WindowManager::new_headless(SCREEN.width, SCREEN.height);
    wm.config_mut().tray.enabled = Some(true);
    wm.split_focused(crate::wm::split_tree::SplitDirection::Vertical).unwrap();
    wm.resize_all(SCREEN).unwrap();
    for id in pane_ids(&wm) {
        if below == Below::Editor {
            wm.focus_and_raise(id);
            run(&mut wm, ":edit");
        }
        let pane = wm.pane_mut(id).unwrap();
        for i in 0..200 {
            pane.process_pty_output(format!("line {i}\r\n").as_bytes());
        }
        if below == Below::RawChild {
            pane.process_pty_output(b"\x1b[?1049h\x1b[?1000h\x1b[?1002h\x1b[?1006h");
            pane.refresh_line_discipline();
        }
    }
    wm
}

fn pane_ids(wm: &WindowManager) -> Vec<PaneId> {
    wm.compute_workspace_rects(wm.shell_layout(SCREEN).workspace).iter().map(|(id, _)| *id).collect()
}

/// Everything an event could change in a window below the overlay.
fn fingerprint(pane: &CompositePane) -> String {
    format!(
        "pty={:?} prompt={:?} copy=({},{:?},{},{}) scroll={} editor={:?} paste={:?}",
        pane.last_pty_write(),
        pane.prompt().text(),
        pane.copy_mode().active,
        pane.copy_mode().anchor,
        pane.copy_mode().cursor_row,
        pane.copy_mode().cursor_col,
        pane.vt().scrollback_offset(),
        pane.editor().map(|e| e.buf.text()),
        pane.pending_unsafe_paste(),
    )
}

fn below_state(wm: &WindowManager, ids: &[PaneId]) -> Vec<String> {
    ids.iter().filter_map(|id| wm.pane(*id).map(fingerprint)).collect()
}

fn mouse(wm: &mut WindowManager, kind: MouseEventKind, (column, row): (u16, u16)) {
    let ev = MouseEvent { kind, column, row, modifiers: KeyModifiers::NONE };
    handle_wm_mouse_event(wm, ev, SCREEN).unwrap();
}

/// Points well inside the overlay, away from its title row and borders (their chips act on the
/// overlay itself and may legitimately close it).
fn inner_points(rect: Rect) -> Vec<(u16, u16)> {
    // A one-row strip (the tray) has no row below its first.
    let at = |fx: u16, fy: u16| {
        (rect.x + rect.width * fx / 10, rect.y + (rect.height * fy / 10).max(1).min(rect.height.saturating_sub(1)))
    };
    vec![at(3, 5), at(7, 5), at(5, 7)]
}

fn check(below: Below, overlay: Overlay, what: &str, send: impl Fn(&mut WindowManager, Rect)) -> Option<String> {
    let mut wm = workspace(below);
    let ids = pane_ids(&wm);
    let rect = open(&mut wm, overlay)?;
    // The tray overlay minimizes window 1 by design; watch what is left.
    let (before, top) = (below_state(&wm, &ids), wm.active_pane_id());
    send(&mut wm, rect);
    // A click on a palette row runs that entry, which may legitimately type into the active pane.
    // Enter in the palette or the command window likewise runs the selected entry.
    let runs_entry = matches!(overlay, Overlay::Palette | Overlay::Window(KeyboardOwner::CommandWindow));
    if runs_entry && (what.contains("click") || what.contains("Enter")) {
        return None;
    }
    let after = below_state(&wm, &ids);
    if before != after {
        let diff = before.iter().zip(&after).find(|(a, b)| a != b);
        return Some(format!("{below:?}/{overlay:?}/{what}: pane below changed {diff:?}"));
    }
    // By design these overlays act on a pane they list: an AGENTS / MCP row click jumps to it and the
    // HUD's `z` zooms it. Only the focus may move; nothing is typed into it.
    let jumps = matches!(
        overlay,
        Overlay::Window(KeyboardOwner::AgentsList | KeyboardOwner::AgentsHud | KeyboardOwner::Tray)
            | Overlay::McpUnpinned
            | Overlay::McpPinned
    );
    (!jumps && wm.active_pane_id() != top).then(|| format!("{below:?}/{overlay:?}/{what}: focus moved below"))
}

fn matrix(what: &str, send: impl Fn(&mut WindowManager, Rect)) {
    let leaks: Vec<String> = [Below::RawChild, Below::Prompt, Below::Editor]
        .into_iter()
        .flat_map(|b| OVERLAYS.into_iter().map(move |o| (b, o)))
        .filter_map(|(b, o)| check(b, o, what, &send))
        .collect();
    assert!(leaks.is_empty(), "{} leaks:\n{}", leaks.len(), leaks.join("\n"));
}

#[test]
fn every_overlay_opens_with_a_rect() {
    for overlay in OVERLAYS {
        let mut wm = workspace(Below::Prompt);
        assert!(open(&mut wm, overlay).is_some(), "{overlay:?} did not open");
    }
}

#[test]
fn mouse_clicks_stay_in_the_overlay() {
    // One press per fresh overlay: Help, Palette and friends dismiss on the first click, so a second
    // click on the same spot legitimately lands on the pane that is then exposed.
    for button in [MouseButton::Left, MouseButton::Right, MouseButton::Middle] {
        for n in 0..3 {
            matrix(&format!("{button:?} click #{n}"), |wm, rect| {
                let p = inner_points(rect)[n];
                mouse(wm, MouseEventKind::Down(button), p);
                mouse(wm, MouseEventKind::Up(button), p);
            });
        }
    }
}

#[test]
fn mouse_drag_and_wheel_stay_in_the_overlay() {
    matrix("drag", |wm, rect| {
        let p = inner_points(rect);
        mouse(wm, MouseEventKind::Down(MouseButton::Left), p[0]);
        mouse(wm, MouseEventKind::Drag(MouseButton::Left), p[1]);
        mouse(wm, MouseEventKind::Up(MouseButton::Left), p[1]);
    });
    matrix("wheel", |wm, rect| {
        for p in inner_points(rect) {
            mouse(wm, MouseEventKind::ScrollUp, p);
            mouse(wm, MouseEventKind::ScrollDown, p);
            mouse(wm, MouseEventKind::ScrollUp, p);
        }
    });
}

#[test]
fn a_frame_badge_below_the_quick_terminal_cannot_be_clicked_through_it() {
    let mut wm = workspace(Below::Prompt);
    let rect = open(&mut wm, Overlay::QuickFull).unwrap();
    let panes = wm.pane_count();
    for row in rect.y + 1..rect.y + rect.height - 1 {
        for column in rect.x + 1..rect.x + rect.width - 1 {
            assert!(rect_contains(rect, column, row));
            mouse(&mut wm, MouseEventKind::Down(MouseButton::Left), (column, row));
            mouse(&mut wm, MouseEventKind::Up(MouseButton::Left), (column, row));
        }
    }
    assert_eq!(wm.pane_count(), panes);
    assert!(wm.is_quick_terminal_visible(), "a click inside never dismisses the quick terminal");
}

#[test]
fn paste_stays_in_the_overlay() {
    matrix("paste", |wm, _| {
        handle_wm_paste_event(wm, "PASTED\nrm -rf /\n").unwrap();
    });
}

#[test]
fn keys_stay_in_the_overlay() {
    for code in [KeyCode::Char('z'), KeyCode::Char('d'), KeyCode::Enter, KeyCode::Backspace, KeyCode::Tab] {
        matrix(&format!("{code:?}"), |wm, _| {
            handle_wm_key_event(wm, KeyEvent::new(code, KeyModifiers::NONE)).unwrap();
        });
    }
    matrix("Ctrl+C", |wm, _| {
        handle_wm_key_event(wm, KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)).unwrap();
    });
}

#[test]
fn broadcast_enter_in_the_quick_terminal_stays_in_it() {
    let mut wm = workspace(Below::Prompt);
    let ids = pane_ids(&wm);
    open(&mut wm, Overlay::Quick);
    wm.set_broadcast_input(true);
    for c in "echo hi".chars() {
        handle_wm_key_event(&mut wm, KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)).unwrap();
    }
    let before = below_state(&wm, &ids);
    handle_wm_key_event(&mut wm, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)).unwrap();
    assert_eq!(below_state(&wm, &ids), before);
}

#[test]
fn a_click_outside_the_quick_terminal_dismisses_it_and_is_consumed() {
    let mut wm = workspace(Below::RawChild);
    let ids = pane_ids(&wm);
    let rect = open(&mut wm, Overlay::Quick).unwrap();
    let before = below_state(&wm, &ids);
    let p = (10, rect.y + rect.height + 4);
    mouse(&mut wm, MouseEventKind::Down(MouseButton::Left), p);
    mouse(&mut wm, MouseEventKind::Up(MouseButton::Left), p);
    assert!(!wm.is_quick_terminal_visible());
    assert_eq!(below_state(&wm, &ids), before);
}

/// Like [`mouse`], reporting what the router did with the event.
fn mouse_action(wm: &mut WindowManager, kind: MouseEventKind, (column, row): (u16, u16)) -> AppAction {
    let ev = MouseEvent { kind, column, row, modifiers: KeyModifiers::NONE };
    handle_wm_mouse_event(wm, ev, SCREEN).unwrap()
}

/// A cell inside a pane and outside `rect`.
fn pane_point_outside(wm: &WindowManager, rect: Rect) -> Option<(u16, u16)> {
    let ws = wm.shell_layout(SCREEN).workspace;
    wm.compute_workspace_rects(ws).into_iter().find_map(|(_, r)| {
        (r.y + 2..r.y + r.height.saturating_sub(2))
            .step_by(3)
            .flat_map(|y| (r.x + 2..r.x + r.width.saturating_sub(2)).step_by(7).map(move |x| (x, y)))
            .find(|&(x, y)| !rect_contains(rect, x, y))
    })
}

/// A click on an overlay must leave no state behind: the next wheel or move over a pane does exactly
/// what it does without the click.
#[test]
fn wheel_and_move_after_a_click_reach_the_pane() {
    let mut leaks = Vec::new();
    for overlay in OVERLAYS {
        for kind in [MouseEventKind::ScrollUp, MouseEventKind::Moved] {
            for n in 0..3 {
                let run_one = |click: bool| {
                    let mut wm = workspace(Below::RawChild);
                    let ids = pane_ids(&wm);
                    for id in &ids {
                        wm.pane_mut(*id).unwrap().process_pty_output(b"\x1b[?1003h");
                    }
                    let rect = open(&mut wm, overlay).unwrap();
                    if click {
                        let p = inner_points(rect)[n];
                        mouse(&mut wm, MouseEventKind::Down(MouseButton::Left), p);
                        mouse(&mut wm, MouseEventKind::Up(MouseButton::Left), p);
                        // A menu entry that opens a dialog rightly keeps the pointer from the pane.
                        if matches!(overlay, Overlay::Menubar) && wm.rename_dialog().is_some() {
                            return None;
                        }
                    }
                    let at = pane_point_outside(&wm, rect)?;
                    let before = below_state(&wm, &ids);
                    let action = mouse_action(&mut wm, kind, at);
                    Some((action, below_state(&wm, &ids) != before))
                };
                let (Some(plain), Some(clicked)) = (run_one(false), run_one(true)) else { continue };
                // A click may dismiss the overlay, which only lets more through, never less.
                if (plain.0 != AppAction::Handled && clicked.0 != plain.0) || (plain.1 && !clicked.1) {
                    leaks.push(format!("{overlay:?}/{kind:?} #{n}: {plain:?} became {clicked:?}"));
                }
            }
        }
    }
    assert!(leaks.is_empty(), "{}", leaks.join("\n"));
}

#[test]
fn a_mouse_move_over_an_overlay_changes_nothing_below() {
    matrix("move", |wm, rect| {
        for p in inner_points(rect) {
            mouse(wm, MouseEventKind::Moved, p);
        }
    });
}

#[test]
fn a_drag_that_leaves_the_overlay_never_reaches_a_pane() {
    for button in [MouseButton::Left, MouseButton::Right] {
        matrix(&format!("{button:?} drag out"), |wm, rect| {
            let from = inner_points(rect)[0];
            let Some(to) = pane_point_outside(wm, rect) else { return };
            mouse(wm, MouseEventKind::Down(button), from);
            mouse(wm, MouseEventKind::Drag(button), to);
            mouse(wm, MouseEventKind::Up(button), to);
        });
    }
}

#[test]
fn a_pane_selection_released_over_an_overlay_still_ends() {
    let mut wm = workspace(Below::Prompt);
    // The daemon window claims only left presses, so the release reaches the containment gate.
    let rect = open(&mut wm, Overlay::Window(KeyboardOwner::Daemon)).unwrap();
    let from = pane_point_outside(&wm, rect).unwrap();
    mouse(&mut wm, MouseEventKind::Down(MouseButton::Left), from);
    mouse(&mut wm, MouseEventKind::Down(MouseButton::Left), from);
    assert!(wm.active_pane().mouse_drag().is_some(), "the press started a pane drag");
    let to = inner_points(rect)[0];
    mouse(&mut wm, MouseEventKind::Drag(MouseButton::Left), to);
    mouse(&mut wm, MouseEventKind::Up(MouseButton::Left), to);
    assert!(wm.active_pane().mouse_drag().is_none(), "the release was swallowed");
}

#[test]
fn a_press_where_two_windows_overlap_goes_to_the_top_one() {
    let mut wm = workspace(Below::Prompt);
    let lower = open(&mut wm, Overlay::Window(KeyboardOwner::Clipboard)).unwrap();
    let upper = open(&mut wm, Overlay::Window(KeyboardOwner::TrafficMonitor)).unwrap();
    let both = lower.intersection(upper);
    assert!(both.width > 2 && both.height > 2, "the windows overlap: {lower:?} {upper:?}");
    wm.take_keyboard(KeyboardOwner::Clipboard);
    let p = (both.x + both.width / 2, both.y + both.height / 2);
    mouse(&mut wm, MouseEventKind::Down(MouseButton::Left), p);
    mouse(&mut wm, MouseEventKind::Up(MouseButton::Left), p);
    assert_eq!(wm.keyboard_owner(), KeyboardOwner::TrafficMonitor);
}

/// The quick terminal is itself below the higher overlays.
#[test]
fn nothing_aimed_at_an_overlay_reaches_the_quick_terminal_under_it() {
    for overlay in [Overlay::Help, Overlay::Palette, Overlay::Window(KeyboardOwner::Daemon)] {
        let mut wm = workspace(Below::Prompt);
        open(&mut wm, Overlay::QuickFull).unwrap();
        let rect = open(&mut wm, overlay).unwrap();
        let before = fingerprint(wm.active_pane());
        handle_wm_paste_event(&mut wm, "PASTED").unwrap();
        for p in inner_points(rect) {
            mouse(&mut wm, MouseEventKind::ScrollUp, p);
        }
        assert_eq!(fingerprint(wm.active_pane()), before, "{overlay:?}");
    }
}

#[test]
fn pane_chords_are_refused_and_alt_and_f_keys_pass_while_a_window_holds_the_keyboard() {
    use crate::input::overlay_capture::window_keeps_key;
    let mut wm = workspace(Below::Prompt);
    open(&mut wm, Overlay::Window(KeyboardOwner::Clipboard)).unwrap();
    let ctrl_shift = KeyModifiers::CONTROL | KeyModifiers::SHIFT;
    for (code, mods, kept) in [
        (KeyCode::Char('V'), ctrl_shift, true),
        (KeyCode::Char('C'), ctrl_shift, true),
        (KeyCode::Insert, KeyModifiers::SHIFT, true),
        (KeyCode::F(4), KeyModifiers::NONE, false),
        (KeyCode::Char('x'), KeyModifiers::ALT, false),
    ] {
        assert_eq!(window_keeps_key(&wm, KeyEvent::new(code, mods)), kept, "{code:?} {mods:?}");
    }
    let ids = pane_ids(&wm);
    // Something to paste even where no system clipboard exists.
    for id in &ids {
        wm.pane_mut(*id).unwrap().prompt_mut().yank_buffer = "SEEDED".to_string();
    }
    let before = below_state(&wm, &ids);
    for c in ['V', 'C'] {
        handle_wm_key_event(&mut wm, KeyEvent::new(KeyCode::Char(c), ctrl_shift)).unwrap();
    }
    assert_eq!(below_state(&wm, &ids), before);
}

/// Frame buttons and the link banner belong to the pane: an overlay covering them keeps the press.
#[test]
fn frame_buttons_and_the_link_banner_do_not_act_under_an_overlay() {
    use crate::wm::split_tree::SplitDirection;
    let (mut buttons, mut banners) = (0, 0);
    // `None` is the which-key popup: it claims no press of its own.
    let overlays = [Some(Overlay::Help), Some(Overlay::Palette), Some(Overlay::McpPinned), None];
    for (banner, overlay) in [false, true].into_iter().flat_map(|b| overlays.map(|o| (b, o))) {
        for target in 0..4 {
            let mut wm = WindowManager::new_headless(SCREEN.width, SCREEN.height);
            wm.config_mut().appearance.profile = Some(crate::ui::design::AppearanceProfile::Obsidian);
            let first = wm.active_pane_id();
            let second = wm.split_focused(SplitDirection::Vertical).unwrap();
            wm.split_focused(SplitDirection::Horizontal).unwrap();
            wm.focus_and_raise(first);
            wm.split_focused(SplitDirection::Horizontal).unwrap();
            wm.resize_all(SCREEN).unwrap();
            wm.focus_and_raise(second);
            let ws = wm.shell_layout(SCREEN).workspace;
            let (id, outer) = wm.compute_workspace_rects(ws)[target];
            let point = if banner {
                // The banner sits on a pane that is not focused, so acting on it moves the focus.
                if id == wm.active_pane_id() {
                    continue;
                }
                let pane = wm.pane_mut(id).unwrap();
                pane.set_link_banner(Some(crate::pane::LinkBanner { text: "lost".into(), interactive: true }));
                let canvas = wm.pane(id).unwrap().canvas_rect(crate::wm::inset_window_frame(outer));
                (canvas.x + canvas.width / 2, canvas.y + canvas.height - 1)
            } else {
                wm.focus_and_raise(id);
                let close = crate::ui::pane_actions::buttons(outer).pop().unwrap();
                assert_eq!(close.2, Action::ClosePane);
                (close.0, outer.y)
            };
            let rect = match overlay {
                Some(overlay) => open(&mut wm, overlay),
                None => {
                    handle_wm_key_event(&mut wm, KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL)).unwrap();
                    wm.pin_which_key();
                    crate::ui::which_key_ui::which_key_rect(&wm, ws)
                }
            };
            if !rect_contains(rect.unwrap(), point.0, point.1) {
                continue;
            }
            if banner { banners += 1 } else { buttons += 1 }
            let before = (wm.pane_count(), wm.z_stack().top());
            mouse(&mut wm, MouseEventKind::Down(MouseButton::Left), point);
            mouse(&mut wm, MouseEventKind::Up(MouseButton::Left), point);
            assert_eq!((wm.pane_count(), wm.z_stack().top()), before, "banner={banner} under {overlay:?} pane {target}");
        }
    }
    assert!(buttons > 0 && banners > 0, "no overlay covered a button ({buttons}) or banner ({banners})");
}

/// A GUI workspace with the clipboard window drawn at `scale` percent.
fn scaled_clipboard(scale: u16) -> (WindowManager, Rect, Rect) {
    use crate::ui::typography::{PanelTarget, scaled_panel_real_rect};
    let mut wm = workspace(Below::RawChild);
    wm.set_gui_surface(true);
    wm.set_scale(PanelTarget::Clipboard, scale);
    open(&mut wm, Overlay::Window(KeyboardOwner::Clipboard)).unwrap();
    let ws = wm.shell_layout(SCREEN).workspace;
    let unscaled = wm.clipboard_window_rect(ws).unwrap();
    let virtual_rect = wm.clipboard_window_rect(wm.panel_virtual_area(ws, PanelTarget::Clipboard)).unwrap();
    (wm, unscaled, scaled_panel_real_rect(ws, virtual_rect, scale))
}

#[test]
fn a_scaled_panel_is_hit_tested_where_it_is_drawn() {
    use crate::wm::overlays::Overlay as Registered;
    for scale in [75, 150] {
        let (wm, _, drawn) = scaled_clipboard(scale);
        assert_eq!(Registered::Clipboard.rect(&wm, SCREEN), Some(drawn), "{scale}%");
    }
    // At 75 % the window shrinks: the pane cells it no longer covers take the pointer again.
    let (mut wm, unscaled, drawn) = scaled_clipboard(75);
    let ws = wm.shell_layout(SCREEN).workspace;
    // The focused pane: a first press on any other is consumed by focusing it.
    let focused = Focus::Pane(wm.active_pane_id());
    let point = (unscaled.y..unscaled.bottom())
        .flat_map(|r| (unscaled.x..unscaled.right()).map(move |c| (c, r)))
        .find(|&(c, r)| {
            !rect_contains(drawn, c, r)
                && wm.hit_test_pane(c, r, ws).is_some_and(|(hit, _, inner)| hit == focused && rect_contains(inner, c, r))
        })
        .expect("a pane cell uncovered at 75 %");
    mouse(&mut wm, MouseEventKind::Down(MouseButton::Left), point);
    assert!(!wm.press_swallowed(), "press on the visible pane at {point:?} was swallowed");
}

#[test]
fn leader_paste_is_refused_while_a_window_holds_the_keyboard() {
    for key in ['p', 'v', ']'] {
        let mut wm = workspace(Below::Prompt);
        open(&mut wm, Overlay::Window(KeyboardOwner::CommandWindow)).unwrap();
        wm.active_pane_mut().record_yank("SEEDED");
        let ids = pane_ids(&wm);
        let before = below_state(&wm, &ids);
        handle_wm_key_event(&mut wm, KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL)).unwrap();
        assert!(wm.is_leader_pending());
        handle_wm_key_event(&mut wm, KeyEvent::new(KeyCode::Char(key), KeyModifiers::NONE)).unwrap();
        assert_eq!(below_state(&wm, &ids), before, "leader {key}");
        assert!(wm.take_key_refused(), "leader {key} is reported as refused");
    }
}

/// A tiled window dragged by its title bar onto a scaled drawer drops on the row drawn under the pointer.
#[test]
fn a_window_drag_over_a_scaled_drawer_targets_the_drawn_row() {
    use crate::ui::typography::PanelTarget;
    use crate::wm::drawer::{DrawerNavOp, DrawerRowKind, DrawerStyle};
    use crate::wm::overlays::Overlay as Registered;
    use crate::wm::window_drag::DropZoneKind;
    for scale in [75u16, 100, 150] {
        let mut wm = WindowManager::new_headless(SCREEN.width, SCREEN.height);
        let dir = std::env::temp_dir().join(format!("bilterm_sdrag_{}_{scale}", std::process::id()));
        wm.config_mut().session_dir = Some(dir.to_string_lossy().into_owned());
        let home = wm.config().history_session.clone();
        let source = wm.active_pane_id();
        wm.split_focused(SplitDirection::Vertical).unwrap();
        wm.create_new_session(Some("beta"), false).unwrap();
        wm.create_new_session(Some("gamma"), false).unwrap();
        wm.switch_to_session_preserving_panes(&home).unwrap();
        wm.set_drawer_style(Some(DrawerStyle::Navigator));
        wm.apply(Action::DrawerNav(DrawerNavOp::ExpandAll)).unwrap();
        wm.toggle_drawer();
        wm.set_gui_surface(true);
        wm.set_scale(PanelTarget::Drawer, scale);
        let ws = wm.shell_layout(SCREEN).workspace;
        wm.resize_all(ws).unwrap();
        wm.set_wm_mouse_drag(Some(crate::wm::WmMouseDrag::MoveWindow { pane_id: source, grab_dx: 1, grab_dy: 0 }));
        let drawn = Registered::Drawer.rect(&wm, SCREEN).unwrap();
        let mut targeted = std::collections::BTreeSet::new();
        for row in drawn.y..drawn.bottom() {
            let point = (drawn.x + drawn.width / 2, row);
            let ev = MouseEvent { kind: MouseEventKind::Moved, column: point.0, row, modifiers: KeyModifiers::NONE };
            let (ev, virtual_ws) = wm.panel_space(ev, ws, PanelTarget::Drawer);
            let under = super::drawer_hover::drawer_row_at(&wm, virtual_ws, ev.column, ev.row)
                .filter(|&r| wm.drawer_drop_action(&DrawerRowKind::Pane(source), r).is_some());
            mouse(&mut wm, MouseEventKind::Drag(MouseButton::Left), point);
            let view = wm.window_drag_view(ws).expect("drag in progress");
            let got = match view.hover {
                Some(DropZoneKind::Drawer(r)) => Some(r),
                _ => None,
            };
            assert_eq!(got, under, "{scale}%: pointer at {point:?}");
            assert_eq!(view.drawer_rect, Some(drawn), "{scale}%: outline");
            targeted.extend(got);
        }
        assert!(targeted.len() > 1, "{scale}%: only {targeted:?} reachable");
        let _ = std::fs::remove_dir_all(dir);
    }
}
