//! Drag-hover feedback in the drawer: the row under a dragged window is marked, labelled with what a
//! release does (or why it does nothing), and the marks disappear on cancel/release.

use super::*;
use crate::input::drawer_hover::drawer_row_at;
use crate::ui::glyphs::GlyphSet;
use crate::ui::render_workspace_drawer;
use crate::ui::visual_style::modern_obsidian_palette;
use crate::wm::WindowManager;
use crate::wm::drawer::{DrawerRowKind, DrawerStyle};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

const AREA: Rect = Rect {
    x: 0,
    y: 0,
    width: 100,
    height: 30,
};

fn fixture() -> WindowManager {
    let mut wm = WindowManager::new_headless(30, 100);
    wm.config_mut().drawer.style = DrawerStyle::Navigator;
    let _ = wm.split_focused(crate::wm::SplitDirection::Horizontal);
    // `two` stays in the background: the dragged window is one of the active session, and its id
    // also exists in `two`.
    let home = wm.config().history_session.clone();
    let _ = wm.create_new_session(Some("two"), false);
    wm.switch_to_session_preserving_panes(&home).unwrap();
    wm.toggle_drawer();
    wm
}

fn render(wm: &WindowManager) -> Buffer {
    let mut buf = Buffer::empty(AREA);
    render_workspace_drawer(
        wm,
        AREA,
        wm.config(),
        &modern_obsidian_palette(false),
        &GlyphSet::default(),
        &mut buf,
    );
    buf
}

fn text(buf: &Buffer) -> String {
    (0..buf.area.height)
        .map(|y| {
            (0..buf.area.width)
                .map(|x| buf[(x, y)].symbol().to_string())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn screen_cell(wm: &WindowManager, row: usize) -> (u16, u16) {
    let dr = wm.drawer_rect(AREA).unwrap();
    let x = dr.x + 2;
    let y = (dr.y..dr.y + dr.height)
        .find(|&y| drawer_row_at(wm, AREA, x, y) == Some(row))
        .expect("row visible");
    (x, y)
}

fn row_of(wm: &WindowManager, kind: DrawerRowKind) -> usize {
    wm.drawer_rows()
        .iter()
        .position(|r| r.kind == kind)
        .expect("row exists")
}

#[test]
fn hovering_another_session_highlights_the_row_and_names_the_target() {
    let mut wm = fixture();
    let src = wm.active_pane_id();
    let two = row_of(&wm, DrawerRowKind::SessionHeader("two".into()));
    assert!(
        !text(&render(&wm)).contains("Drop to move into"),
        "nothing before the drag"
    );

    wm.window_drag_update(src, 0, 0, AREA, Some(two));
    let buf = render(&wm);
    assert!(
        text(&buf).contains("Drop to move into two"),
        "chip names the target session"
    );
    let st = buf[screen_cell(&wm, two)].style();
    assert!(
        st.add_modifier.contains(Modifier::REVERSED),
        "drop row is inverse"
    );
    assert_eq!(wm.drawer_drop_marks(), (Some(two), None));

    // Live update: pointer moves off the drawer -> hint and highlight vanish.
    wm.window_drag_update(src, 0, 0, AREA, None);
    let buf = render(&wm);
    assert!(!text(&buf).contains("Drop to move into"));
    assert_eq!(wm.drawer_drop_marks(), (None, None));
}

#[test]
fn own_session_is_an_invalid_target_and_cancel_clears_everything() {
    let mut wm = fixture();
    let src = wm.active_pane_id();
    let own = row_of(&wm, DrawerRowKind::Pane(src));
    wm.window_drag_update(src, 0, 0, AREA, Some(own));
    let buf = render(&wm);
    assert!(
        text(&buf).contains("Already in"),
        "invalid state is spelled out"
    );
    let st = buf[screen_cell(&wm, own)].style();
    assert!(
        st.add_modifier.contains(Modifier::CROSSED_OUT),
        "invalid target is struck through"
    );
    assert_eq!(wm.drawer_drop_marks(), (None, Some(own)));
    let view = wm.window_drag_view(AREA).unwrap();
    assert!(view.hover.is_none() && view.drawer_hint.is_some_and(|h| !h.ok));

    assert!(wm.drawer_drag_cancel(), "Esc cancels the window drag");
    assert_eq!(wm.drawer_drop_marks(), (None, None));
    assert!(!text(&render(&wm)).contains("Already in"));
}

#[test]
fn release_clears_the_hover() {
    let mut wm = fixture();
    let src = wm.active_pane_id();
    let two = row_of(&wm, DrawerRowKind::SessionHeader("two".into()));
    wm.window_drag_update(src, 0, 0, AREA, Some(two));
    assert!(wm.window_drag_drop().is_some());
    assert_eq!(wm.drawer_drop_marks(), (None, None));
    assert!(wm.window_drag_view(AREA).is_none());
}
