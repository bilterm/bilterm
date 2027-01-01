//! R3 gestures: banner click, key chord, drawer and AGENTS list Enter each launch a parked pane
//! exactly once; tile labels; wave toasts; renderer snapshot.

use super::tests::{open_gates, restored_wm, run};
use super::*;
use crate::action::Action;
use crate::input::{handle_wm_key_event, restore_mouse};
use crate::wm::agents_list_cmd::AgentsListOp;
use crate::wm::drawer::{DrawerNavOp, DrawerRowKind};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

const AREA: Rect = Rect { x: 0, y: 0, width: 200, height: 40 };

/// Two parked panes (`make t0`, `make t1`) in a workspace laid out for hit tests.
fn parked_pair() -> (WindowManager, PaneId, PaneId) {
    let mut wm = restored_wm(2, |i| format!("make t{i}"), open_gates);
    wm.resize_all(AREA).unwrap();
    let ids: Vec<PaneId> = wm.panes().keys().copied().collect();
    (wm, ids[0], ids[1])
}

fn writes(wm: &WindowManager, id: PaneId) -> Vec<u8> {
    wm.panes()[&id].last_pty_write().to_vec()
}

fn click(wm: &mut WindowManager, col: u16, row: u16) -> bool {
    let ev = MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column: col, row, modifiers: KeyModifiers::NONE };
    restore_mouse::handle_restore_chip_click(wm, ev, AREA)
}

/// A column on the restore chip of `id`'s frame.
fn chip_col(wm: &WindowManager, id: PaneId) -> (u16, u16) {
    let outer = wm.compute_workspace_rects(AREA).into_iter().find(|(p, _)| *p == id).unwrap().1;
    let label = wm.restore_tile_label(id).expect("pane has a restore label");
    let (s, e) = crate::ui::pane_frame::restore_chip_span(outer, &label, &wm.config().glyph_set()).expect("chip fits");
    assert!(e > s);
    ((s + e) / 2, outer.y)
}

#[test]
fn clicking_the_banner_chip_launches_the_parked_pane_exactly_once() {
    let (mut wm, a, b) = parked_pair();
    assert_eq!(wm.restore_tile_label(a).as_deref(), Some("⏸ parked"));
    let (col, row) = chip_col(&wm, a);
    // A click beside the chip does nothing.
    assert!(!click(&mut wm, col, row + 1));
    assert!(writes(&wm, a).is_empty());
    assert!(click(&mut wm, col, row));
    assert_eq!(writes(&wm, a), b"make t0\n");
    assert_eq!(wm.restore_tile_label(a).as_deref(), Some("▶ starting"));
    assert!(wm.panes()[&a].prompt().text().is_empty(), "the pre-typed command is cleared");
    // The chip is gone from the launched pane, so a second click is not consumed and nothing re-runs.
    assert!(restore_mouse::chip_pane_at(&wm, AREA, col, row).is_none());
    assert!(!click(&mut wm, col, row));
    assert_eq!(writes(&wm, a), b"make t0\n");
    assert!(writes(&wm, b).is_empty(), "the other parked pane is untouched");
}

#[test]
fn leader_insert_queues_every_parked_pane_and_each_runs_once() {
    {
        let key = KeyCode::Insert;
        let (mut wm, a, b) = parked_pair();
        assert_eq!(wm.restore_parked_count(), 2);
        handle_wm_key_event(&mut wm, KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL)).unwrap();
        handle_wm_key_event(&mut wm, KeyEvent::new(key, KeyModifiers::NONE)).unwrap();
        assert_eq!(wm.restore_parked_count(), 0);
        assert_eq!(wm.restore_run.sched.summary().queued, 2);
        let (launched, _, _) = run(&mut wm, 30_000, 200);
        assert_eq!(launched.len(), 2, "each pane launches once");
        assert_eq!(writes(&wm, a), b"make t0\n");
        assert_eq!(writes(&wm, b), b"make t1\n");
        // Pressing it again with nothing parked says so and launches nothing.
        wm.apply(Action::RestoreAll).unwrap();
        assert_eq!(wm.active_pane().status_message(), Some("restore: nothing is parked"));
    }
}

#[test]
fn bare_ctrl_r_is_not_taken_from_the_prompt_history_search() {
    let (mut wm, a, _) = parked_pair();
    handle_wm_key_event(&mut wm, KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL)).unwrap();
    assert_eq!(wm.restore_run.sched.state_of(a), Some(JobState::Parked));
}

#[test]
fn drawer_enter_on_a_parked_row_launches_it_once() {
    let (mut wm, a, b) = parked_pair();
    wm.toggle_drawer();
    let idx = wm.drawer_rows().iter().position(|r| r.kind == DrawerRowKind::Pane(b)).expect("pane row");
    assert!(wm.drawer_rows()[idx].formatted_line().contains("parked") || wm.drawer_rows()[idx].title.contains("parked"));
    wm.drawer.selected_index = idx;
    wm.apply(Action::DrawerNav(DrawerNavOp::Enter)).unwrap();
    assert_eq!(writes(&wm, b), b"make t1\n");
    assert!(writes(&wm, a).is_empty());
    // Enter again: the pane is already starting, nothing is typed twice.
    let idx = wm.drawer_rows().iter().position(|r| r.kind == DrawerRowKind::Pane(b)).unwrap();
    wm.drawer.selected_index = idx;
    wm.apply(Action::DrawerNav(DrawerNavOp::Enter)).unwrap();
    assert_eq!(writes(&wm, b), b"make t1\n");
}

#[test]
fn agents_list_lists_parked_panes_and_enter_launches_the_selected_one() {
    let (mut wm, a, b) = parked_pair();
    wm.apply(Action::AgentsList(AgentsListOp::Filter(Some(crate::wm::agents_list_cmd::ListFilter::Agents)))).unwrap();
    wm.apply(Action::AgentsList(AgentsListOp::Open)).unwrap();
    let rows = wm.agents_list_rows();
    assert!(rows.iter().any(|r| r.pane_id == a && r.restore.as_deref() == Some("⏸ parked")), "parked panes pass the agents filter");
    wm.apply(Action::AgentsList(AgentsListOp::SelectPane(b))).unwrap();
    wm.apply(Action::AgentsList(AgentsListOp::Jump(None))).unwrap();
    assert_eq!(writes(&wm, b), b"make t1\n");
    assert!(writes(&wm, a).is_empty());
    wm.apply(Action::AgentsList(AgentsListOp::Jump(Some(b)))).unwrap();
    assert_eq!(writes(&wm, b), b"make t1\n");
}

#[test]
fn labels_cover_queued_starting_parked_failed_and_resumed() {
    let mut wm = restored_wm(3, |i| ["claude", "make t", "claude"][i].to_string(), open_gates);
    let ids: Vec<PaneId> = wm.panes().keys().copied().collect();
    let (c1, mk, c2) = (ids[0], ids[1], ids[2]);
    assert_eq!(wm.restore_tile_label(mk).as_deref(), Some("⏸ parked"));
    let q1 = wm.restore_tile_label(c1).unwrap();
    let q2 = wm.restore_tile_label(c2).unwrap();
    assert!(q1.contains("queued") && q2.contains("queued") && q1 != q2, "{q1} / {q2}");
    // The focused pane starts first.
    let (c1, c2) = if wm.active_pane_id() == c2 { (c2, c1) } else { (c1, c2) };
    wm.restore_tick_ms(10);
    assert_eq!(wm.restore_tile_label(c1).as_deref(), Some("▶ starting"));
    assert!(wm.restore_tile_label(c2).unwrap().contains("#1 queued"), "the other agent moves up to #1");
    // Output settles: resumed.
    wm.panes_mut().get_mut(&c1).unwrap().process_pty_output(b"hello\r\n");
    wm.restore_tick_ms(100);
    wm.restore_tick_ms(2_000);
    assert_eq!(wm.restore_tile_label(c1).as_deref(), Some("✔ resumed"));
    wm.restore_tick_ms(60_000);
    assert_eq!(wm.restore_tile_label(c1), None, "the resumed tag fades");
    // Three failures in a row: failed (3/3).
    for _ in 0..3 {
        let ms = wm.restore_now_ms(Instant::now());
        wm.restore_now(Some(mk), Instant::now());
        wm.restore_report_exit(mk, false, ms);
    }
    assert_eq!(wm.restore_tile_label(mk).as_deref(), Some("✖ failed (3/3)"));
}

#[test]
fn wave_toasts_announce_the_start_and_summarise_the_end() {
    let mut wm = restored_wm(5, |i| if i == 4 { "make t".to_string() } else { "claude".to_string() }, open_gates);
    let msg = wm.active_pane().status_message().unwrap_or("").to_string();
    assert!(msg.starts_with("restoring 4 agents, 2 at a time"), "{msg}");
    assert!(msg.contains("1 parked"), "{msg}");
    let (launched, _, _) = run(&mut wm, 120_000, 500);
    assert_eq!(launched.len(), 4);
    assert_eq!(wm.active_pane().status_message(), Some("restore done: 4 resumed, 1 parked"));
}

#[test]
fn restore_chip_and_labels_render_in_the_workspace() {
    let mut wm = restored_wm(2, |i| ["make deploy", "claude"][i].to_string(), open_gates);
    wm.apply(Action::RestorePause).unwrap();
    wm.resize_all(Rect::new(0, 0, 120, 10)).unwrap();
    let mut buf = ratatui::buffer::Buffer::empty(Rect::new(0, 0, 120, 10));
    ratatui::widgets::Widget::render(crate::ui::WorkspaceWidget::new(&wm), Rect::new(0, 0, 120, 10), &mut buf);
    let top: String = (0..120).map(|x| buf[(x, 0)].symbol().to_string()).collect();
    assert!(top.contains("⏸ parked"), "{top}");
    assert!(top.contains("#1 queued"), "{top}");
    insta::assert_snapshot!(top.split_whitespace().collect::<Vec<_>>().join(" "));
}

#[test]
fn a_chip_under_the_quick_terminal_does_not_launch() {
    use crate::wm::quick_terminal::{QuickOp, QuickPreset};
    let (mut wm, a, b) = parked_pair();
    let points = [(a, chip_col(&wm, a)), (b, chip_col(&wm, b))];
    wm.apply(Action::QuickTerminal(QuickOp::Size(QuickPreset::Full))).unwrap();
    let quick = wm.quick_terminal().overlay_rect(wm.shell_layout(AREA).workspace);
    let mut covered = 0;
    for (id, (col, row)) in points {
        if !crate::wm::rect_contains(quick, col, row) {
            continue;
        }
        covered += 1;
        let ev = MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column: col, row, modifiers: KeyModifiers::NONE };
        crate::input::handle_wm_mouse_event(&mut wm, ev, AREA).unwrap();
        assert!(writes(&wm, id).is_empty(), "the hidden chip of pane {id} launched it");
    }
    assert!(covered > 0, "the quick terminal covers no chip: {quick:?}");
}

/// The gestures an API caller can reach: the `:agents list jump` command, and Enter in the agents
/// list or the drawer.
type Gesture = (&'static str, fn(&mut WindowManager, PaneId));

fn api_gestures() -> Vec<Gesture> {
    fn key_enter(wm: &mut WindowManager) {
        wm.set_api_origin(true);
        let _ = handle_wm_key_event(wm, KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        wm.set_api_origin(false);
    }
    vec![
        ("agents list jump", |wm, b| {
            wm.apply(Action::AgentsList(AgentsListOp::Open)).unwrap();
            let _ = wm.apply_automation(Action::AgentsList(AgentsListOp::Jump(Some(b))), Some(std::path::Path::new("/nonexistent")));
        }),
        ("agents list Enter", |wm, b| {
            wm.apply(Action::AgentsList(AgentsListOp::Open)).unwrap();
            wm.apply(Action::AgentsList(AgentsListOp::SelectPane(b))).unwrap();
            key_enter(wm);
        }),
        ("drawer Enter", |wm, b| {
            wm.toggle_drawer();
            wm.drawer.selected_index = wm.drawer_rows().iter().position(|r| r.kind == DrawerRowKind::Pane(b)).expect("pane row");
            wm.set_api_origin(true);
            wm.drawer_jump_to_selected();
            wm.set_api_origin(false);
        }),
    ]
}

#[test]
fn api_gestures_do_not_launch_a_parked_pane_without_the_switch() {
    for (name, gesture) in api_gestures() {
        let (mut wm, _, b) = parked_pair();
        wm.config_mut().api.allow_config_write = false;
        gesture(&mut wm, b);
        assert_eq!(wm.restore_run.sched.state_of(b), Some(JobState::Parked), "{name}");
        assert!(writes(&wm, b).is_empty(), "{name}");
    }
}

#[test]
fn api_gestures_launch_a_parked_pane_with_the_switch_on() {
    for (name, gesture) in api_gestures() {
        let (mut wm, _, b) = parked_pair();
        wm.config_mut().api.allow_config_write = true;
        gesture(&mut wm, b);
        assert_eq!(writes(&wm, b), b"make t1\n", "{name}");
    }
}
