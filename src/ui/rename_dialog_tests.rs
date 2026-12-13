//! Render and geometry tests for the Rename / Move dialog: never clipped, never outside the buffer,
//! always shadowed, session list scrolls instead of the frame growing.

use super::*;
use crate::wm::WindowManager;

fn sessions(n: usize) -> Vec<String> {
    (0..n).map(|i| format!("session-{i}")).collect()
}

fn wm_with_move_dialog(rows: u16, cols: u16, choices: Vec<String>) -> WindowManager {
    let mut wm = WindowManager::new_headless(rows, cols);
    let dir = std::env::temp_dir().join(format!("bilterm_movedlg_{}", std::process::id()));
    wm.config_mut().session_dir = Some(dir.to_string_lossy().into_owned());
    wm.open_window_move_dialog(None, false);
    let d = wm.rename_dialog_mut().expect("dialog open");
    d.choices = choices;
    d.current_input.clear();
    d.cursor = 0;
    d.selected = 1;
    wm
}

fn render(wm: &WindowManager, w: u16, h: u16) -> (Buffer, Rect) {
    let area = Rect::new(0, 0, w, h);
    let mut buf = Buffer::empty(area);
    for c in buf.content.iter_mut() {
        c.set_symbol(".");
    }
    render_rename_dialog(wm, area, &mut buf);
    let rect = rename_dialog_rect(area, wm.rename_dialog().unwrap());
    (buf, rect)
}

fn line(buf: &Buffer, y: u16) -> String {
    (0..buf.area.width)
        .map(|x| buf[(x, y)].symbol().to_string())
        .collect()
}

fn all_text(buf: &Buffer) -> String {
    (0..buf.area.height)
        .map(|y| line(buf, y))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn normal_size_shows_title_list_hints_selected_row_and_shadow() {
    let wm = wm_with_move_dialog(30, 100, sessions(4));
    let (buf, rect) = render(&wm, 100, 30);
    let t = all_text(&buf);
    assert!(t.contains("MOVE WINDOW #"), "title");
    assert!(t.contains("Sessions (4):"));
    assert!(
        t.contains("> session-1"),
        "typed session is the highlighted row"
    );
    assert!(
        t.contains("[ Enter: Save ]") && t.contains("[ Esc: Cancel ]"),
        "key hints"
    );
    assert!(t.contains("Up/Down: pick session"));
    let pal = wm.config().palette();
    // Selected row inverse accent.
    let sel_y = (rect.y..rect.bottom())
        .find(|&y| line(&buf, y).contains("> session-1"))
        .unwrap();
    assert_eq!(buf[(rect.x + 3, sel_y)].bg, pal.active_border_fg);
    // Shadow: 2 columns right, 1 row below, offset by one row / two columns, shaded.
    assert_eq!(buf[(rect.right(), rect.y + 2)].bg, pal.shadow_bg);
    assert_eq!(buf[(rect.right() + 1, rect.y + 2)].bg, pal.shadow_bg);
    assert_eq!(buf[(rect.x + 4, rect.bottom())].bg, pal.shadow_bg);
    assert_ne!(
        buf[(rect.right(), rect.y)].bg,
        pal.shadow_bg,
        "shadow starts one row below the top edge"
    );
    // Backdrop untouched beyond the shadow.
    assert_eq!(buf[(rect.right() + 2, rect.y + 2)].symbol(), ".");
}

#[test]
fn shadow_is_cast_even_when_user_disabled_drop_shadows() {
    let mut wm = wm_with_move_dialog(30, 100, sessions(2));
    wm.config_mut().drop_shadows = false;
    let (buf, rect) = render(&wm, 100, 30);
    assert_eq!(
        buf[(rect.right(), rect.y + 2)].bg,
        wm.config().palette().shadow_bg
    );
}

#[test]
fn every_size_fits_the_buffer_and_touches_nothing_outside_box_and_shadow() {
    for (w, h) in [
        (20, 6),
        (22, 7),
        (30, 8),
        (40, 9),
        (56, 10),
        (60, 12),
        (80, 24),
        (200, 60),
    ] {
        let wm = wm_with_move_dialog(h, w, sessions(12));
        let (buf, rect) = render(&wm, w, h);
        let area = Rect::new(0, 0, w, h);
        assert_eq!(
            rect.intersection(area),
            rect,
            "{w}x{h}: rect {rect:?} outside buffer"
        );
        assert!(rect.height >= 5 && rect.width >= 18, "{w}x{h}: {rect:?}");
        for y in 0..h {
            for x in 0..w {
                let in_box = rect_contains(rect, x, y);
                let in_shadow = x >= rect.x + 2
                    && x < rect.right() + 2
                    && y > rect.y
                    && y <= rect.bottom();
                if !in_box && !in_shadow {
                    assert_eq!(
                        buf[(x, y)].symbol(),
                        ".",
                        "{w}x{h}: stray cell at ({x},{y})"
                    );
                }
            }
        }
        // Frame is complete: both title-row corners and bottom row are drawn inside the box.
        assert_ne!(buf[(rect.x, rect.y)].symbol(), ".");
        assert_ne!(buf[(rect.right() - 1, rect.bottom() - 1)].symbol(), ".");
        assert!(
            all_text(&buf).contains("MOVE WINDOW") || rect.width < 30,
            "{w}x{h}: title"
        );
    }
}

#[test]
fn long_list_scrolls_inside_a_fixed_frame_and_keeps_selection_visible() {
    let mut wm = wm_with_move_dialog(40, 100, sessions(20));
    let (_, r0) = render(&wm, 100, 40);
    assert_eq!(r0.height, 8 + 1 + 6, "list capped at six rows");
    let name = |wm: &WindowManager| wm.rename_dialog().unwrap().highlighted_name().unwrap().to_string();
    wm.rename_dialog_mut().unwrap().pick_choice(-1);
    assert_eq!(name(&wm), "session-0");
    for _ in 0..19 {
        wm.rename_dialog_mut().unwrap().pick_choice(1);
    }
    assert_eq!(name(&wm), "session-19");
    let (buf, r1) = render(&wm, 100, 40);
    assert_eq!(r0, r1, "frame does not change while scrolling");
    let t = all_text(&buf);
    assert!(
        t.contains("> session-19") && !t.contains("session-1 "),
        "scrolled to the end:\n{t}"
    );
    assert!(t.contains(" ^"), "scroll-up marker");
}

#[test]
fn small_terminal_drops_the_list_not_the_frame_and_long_text_is_truncated() {
    let mut wm = wm_with_move_dialog(10, 40, sessions(8));
    wm.rename_dialog_mut().unwrap().subtitle = "x".repeat(200);
    let (buf, rect) = render(&wm, 40, 10);
    assert_eq!(rect.height, 9, "frame fits (leaves a row for the shadow)");
    let t = all_text(&buf);
    assert!(t.contains('…'), "subtitle truncated with ellipsis");
    assert!(t.contains("[ Enter: Save ]"));
}

#[test]
fn hit_testing_and_up_down_pick_a_session() {
    let mut wm = wm_with_move_dialog(40, 100, sessions(4));
    let area = Rect::new(0, 0, 100, 40);
    let rect = rename_dialog_rect(area, wm.rename_dialog().unwrap());
    assert_eq!(
        hit_test_rename_dialog(rect, rect.x + 5, rect.y + 6 + 2),
        Some(RenameDialogHit::Choice(2))
    );
    let (save, ..) = rename_dialog_button_rects(rect);
    assert_eq!(
        hit_test_rename_dialog(rect, save.x + 1, save.y),
        Some(RenameDialogHit::SaveButton)
    );
    let click = crossterm::event::MouseEvent {
        kind: crossterm::event::MouseEventKind::Down(crossterm::event::MouseButton::Left),
        column: rect.x + 5,
        row: rect.y + 6 + 3,
        modifiers: crossterm::event::KeyModifiers::NONE,
    };
    assert!(wm.handle_rename_dialog_mouse(click, area));
    assert_eq!(wm.rename_dialog().unwrap().highlighted_name(), Some("session-3"));
    let key = |c| crossterm::event::KeyEvent::new(c, crossterm::event::KeyModifiers::NONE);
    wm.handle_rename_dialog_key(key(crossterm::event::KeyCode::Down));
    assert!(wm.rename_dialog().unwrap().on_new_session_row(), "the new-session row is last");
    wm.handle_rename_dialog_key(key(crossterm::event::KeyCode::Down));
    assert_eq!(
        wm.rename_dialog().unwrap().highlighted_name(),
        Some("session-0"),
        "wraps"
    );
    wm.handle_rename_dialog_key(key(crossterm::event::KeyCode::Up));
    wm.handle_rename_dialog_key(key(crossterm::event::KeyCode::Up));
    assert_eq!(wm.rename_dialog().unwrap().highlighted_name(), Some("session-3"));
}
