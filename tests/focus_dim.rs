//! Focus dimming (`[ui] dim_inactive_panes`, `dim_inactive_sessions`, `:dim`): headless render
//! checks of the focused vs inactive pane styling, single pane, floating windows, the drawer and
//! the 16-colour fallback.

use bilterm::action::Action;
use bilterm::ui::WorkspaceWidget;
use bilterm::ui::focus_dim::{DimOp, DimTarget};
use bilterm::wm::{SplitDirection, WindowManager, WorkspaceLayoutMode};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier};
use ratatui::widgets::Widget;

const W: u16 = 100;
const H: u16 = 30;

fn two_panes() -> WindowManager {
    let mut wm = WindowManager::new_headless(H, W);
    wm.split_focused(SplitDirection::Vertical).unwrap();
    wm.resize_all(Rect::new(0, 0, W, H)).unwrap();
    wm
}

fn render(wm: &WindowManager) -> Buffer {
    let area = Rect::new(0, 0, W, H);
    let mut buf = Buffer::empty(area);
    WorkspaceWidget::new(wm).render(area, &mut buf);
    buf
}

/// Rect of the workspace pane `id`.
fn rect_of(wm: &WindowManager, id: usize) -> Rect {
    let ws = wm.shell_layout(Rect::new(0, 0, W, H)).workspace;
    wm.compute_workspace_rects(ws).into_iter().find(|(p, _)| *p == id).unwrap().1
}

/// Border cell fg of pane `id` (its left edge, mid height).
fn border_fg(wm: &WindowManager, buf: &Buffer, id: usize) -> (Color, bool) {
    let r = rect_of(wm, id);
    let c = &buf[(r.x, r.y + r.height / 2)];
    (c.fg, c.modifier.contains(Modifier::DIM))
}

fn lum(c: Color) -> u32 {
    match c {
        Color::Rgb(r, g, b) => u32::from(r) + u32::from(g) + u32::from(b),
        _ => 0,
    }
}

/// `true` when `dimmed` reads darker than `plain`: lower luminance (truecolor) or `DIM` (named colours).
fn darker(dimmed: (Color, bool), plain: (Color, bool)) -> bool {
    (dimmed.1 && !plain.1) || lum(dimmed.0) < lum(plain.0)
}

fn ids(wm: &WindowManager) -> Vec<usize> {
    let mut v: Vec<usize> = wm.panes().keys().copied().collect();
    v.sort();
    v
}

#[test]
fn focused_pane_full_brightness_and_other_dimmed() {
    let mut wm = two_panes();
    wm.config_mut().ui.dim_inactive_panes = false;
    let off = render(&wm);
    wm.config_mut().ui.dim_inactive_panes = true;
    let on = render(&wm);
    let v = ids(&wm);
    let focused = wm.z_stack().top().unwrap() as usize;
    let other = *v.iter().find(|i| **i != focused).unwrap();
    assert_eq!(border_fg(&wm, &on, focused), border_fg(&wm, &off, focused), "focused pane untouched");
    let (dimmed, plain) = (border_fg(&wm, &on, other), border_fg(&wm, &off, other));
    assert!(darker(dimmed, plain), "inactive border darker: {dimmed:?} vs {plain:?}");
}

#[test]
fn focus_follows_keyboard_focus_changes() {
    let mut wm = two_panes();
    let v = ids(&wm);
    for target in [v[0], v[1], v[0]] {
        wm.apply(Action::FocusPane(target)).unwrap();
        let buf = render(&wm);
        wm.config_mut().ui.dim_inactive_panes = false;
        let plain = render(&wm);
        wm.config_mut().ui.dim_inactive_panes = true;
        assert_eq!(border_fg(&wm, &buf, target), border_fg(&wm, &plain, target));
        let other = *v.iter().find(|i| **i != target).unwrap();
        assert!(darker(border_fg(&wm, &buf, other), border_fg(&wm, &plain, other)));
    }
}

#[test]
fn single_pane_is_never_dimmed() {
    let mut wm = WindowManager::new_headless(H, W);
    wm.resize_all(Rect::new(0, 0, W, H)).unwrap();
    let on = render(&wm);
    wm.config_mut().ui.dim_inactive_panes = false;
    assert_eq!(on, render(&wm));
}

#[test]
fn config_off_renders_identically_to_no_dimming() {
    let mut wm = two_panes();
    wm.config_mut().ui.dim_inactive_panes = false;
    wm.config_mut().ui.dim_inactive_sessions = false;
    wm.config_mut().ui.dim_strength = 80;
    let a = render(&wm);
    wm.config_mut().ui.dim_strength = 0;
    wm.config_mut().ui.dim_inactive_panes = true;
    assert_eq!(a, render(&wm), "strength 0 is a no-op");
}

#[test]
fn floating_windows_only_the_top_one_is_bright() {
    let mut wm = two_panes();
    wm.apply(Action::LayoutMode(WorkspaceLayoutMode::Stacked)).unwrap();
    wm.resize_all(Rect::new(0, 0, W, H)).unwrap();
    let top = wm.z_stack().top().unwrap() as usize;
    let on = render(&wm);
    wm.config_mut().ui.dim_inactive_panes = false;
    let off = render(&wm);
    wm.config_mut().ui.dim_inactive_panes = true;
    assert_eq!(border_fg(&wm, &on, top), border_fg(&wm, &off, top));
    let other = *ids(&wm).iter().find(|i| **i != top).unwrap();
    // Only compare where the dimmed window is not covered: its own title-bar row start.
    let r = rect_of(&wm, other);
    let covered = rect_of(&wm, top).intersection(r) == r;
    if !covered {
        assert_ne!(on, off, "stacked inactive window changed");
    }
}

#[test]
fn sixteen_colour_cells_fall_back_to_dim_modifier() {
    use bilterm::ui::focus_dim::dim_rect;
    let area = Rect::new(0, 0, 4, 1);
    let mut buf = Buffer::empty(area);
    buf.set_string(0, 0, "abcd", ratatui::style::Style::default().fg(Color::Cyan).bg(Color::Blue));
    dim_rect(&mut buf, area, 38, Color::Blue);
    assert!(buf[(0, 0)].modifier.contains(Modifier::DIM));
    assert_eq!(buf[(0, 0)].fg, Color::Cyan, "colour index is preserved");
}

#[test]
fn dim_command_toggles_and_sets_strength() {
    let mut wm = two_panes();
    wm.apply(Action::Dim(DimOp::Set(DimTarget::Panes, false))).unwrap();
    assert!(!wm.config().ui.dim_inactive_panes);
    wm.apply(Action::Dim(DimOp::Toggle(DimTarget::Panes))).unwrap();
    assert!(wm.config().ui.dim_inactive_panes);
    wm.apply(Action::Dim(DimOp::Strength(DimTarget::Sessions, 15))).unwrap();
    assert_eq!(wm.config().ui.session_dim_strength, 15);
    let parsed = bilterm::colon_command::parse_colon_command(":dim sessions off").unwrap().unwrap();
    assert_eq!(parsed, Action::Dim(DimOp::Set(DimTarget::Sessions, false)));
}

fn row_with(buf: &Buffer, needle: &str) -> Option<(u16, u16)> {
    for y in 0..H {
        let line: String = (0..W).map(|x| buf[(x, y)].symbol().to_string()).collect();
        if let Some(i) = line.find(needle) {
            let col = line[..i].chars().count() as u16;
            return Some((col, y));
        }
    }
    None
}

#[test]
fn drawer_dims_inactive_sessions_but_not_the_active_one() {
    use bilterm::wm::session_tree::SessionNodeKind;
    let mut wm = two_panes();
    wm.session_tree_mut().upsert_session("zzother", SessionNodeKind::Rooted, None);
    wm.apply(Action::DrawerToggle).unwrap();
    wm.config_mut().ui.dim_inactive_sessions = false;
    let off = render(&wm);
    wm.config_mut().ui.dim_inactive_sessions = true;
    let on = render(&wm);
    let active = wm.config().history_session.clone();
    let (ox, oy) = row_with(&on, "zzother").expect("inactive session row visible");
    let (ax, ay) = row_with(&on, &active).expect("active session row visible");
    let style = |b: &Buffer, x, y| (b[(x, y)].fg, b[(x, y)].modifier.contains(Modifier::DIM));
    assert!(darker(style(&on, ox, oy), style(&off, ox, oy)), "inactive session row dimmed");
    assert_eq!(style(&on, ax, ay), style(&off, ax, ay), "active session row untouched");
}

fn strip(fg: Color, bg: Color) -> Buffer {
    let area = Rect::new(0, 0, 3, 1);
    let mut b = Buffer::empty(area);
    b.set_string(0, 0, "abc", ratatui::style::Style::default().fg(fg).bg(bg));
    b
}

#[test]
fn snapshot_pane_dim_truecolor() {
    let mut b = strip(Color::Rgb(200, 220, 240), Color::Rgb(10, 20, 30));
    bilterm::ui::focus_dim::dim_rect(&mut b, Rect::new(0, 0, 3, 1), 38, Color::Rgb(10, 20, 30));
    insta::assert_snapshot!(bilterm::ui::focus_dim::describe(&b, b.area));
}

#[test]
fn snapshot_session_dim_truecolor() {
    let mut b = strip(Color::Rgb(200, 220, 240), Color::Rgb(10, 20, 30));
    bilterm::ui::focus_dim::dim_rect(&mut b, Rect::new(0, 0, 3, 1), 20, Color::Rgb(10, 20, 30));
    insta::assert_snapshot!(bilterm::ui::focus_dim::describe(&b, b.area));
}

#[test]
fn snapshot_pane_dim_16_colour() {
    let mut b = strip(Color::LightCyan, Color::Blue);
    bilterm::ui::focus_dim::dim_rect(&mut b, Rect::new(0, 0, 3, 1), 38, Color::Blue);
    insta::assert_snapshot!(bilterm::ui::focus_dim::describe(&b, b.area));
}

#[test]
fn snapshot_dim_off_is_unchanged() {
    let mut b = strip(Color::Rgb(200, 220, 240), Color::Rgb(10, 20, 30));
    bilterm::ui::focus_dim::dim_rect(&mut b, Rect::new(0, 0, 3, 1), 0, Color::Rgb(10, 20, 30));
    insta::assert_snapshot!(bilterm::ui::focus_dim::describe(&b, b.area));
}

#[test]
fn side_window_is_dimmed_lightly_unless_it_holds_the_keyboard() {
    use bilterm::wm::clipboard_window::ClipboardWindowOp;
    let mut wm = two_panes();
    wm.apply(Action::ClipboardWindow(ClipboardWindowOp::Open { scope: None })).unwrap();
    let ws = wm.shell_layout(Rect::new(0, 0, W, H)).workspace;
    let r = wm.clipboard_window_rect(ws).expect("clipboard window open");
    let cell = |b: &Buffer| (b[(r.x, r.y + r.height / 2)].fg, b[(r.x, r.y + r.height / 2)].modifier.contains(Modifier::DIM));
    wm.config_mut().ui.dim_inactive_panes = false;
    let off = render(&wm);
    wm.config_mut().ui.dim_inactive_panes = true;
    let on = render(&wm);
    let owner_is_clip = wm.keyboard_owner_shown() == bilterm::wm::keyboard_focus::KeyboardOwner::Clipboard;
    if owner_is_clip {
        assert_eq!(cell(&on), cell(&off), "focused side window stays bright");
    } else {
        assert!(darker(cell(&on), cell(&off)), "unfocused side window dimmed");
    }
    // Strength 0 disables it; `:dim side` round-trips through the command.
    wm.apply(Action::Dim(DimOp::Set(DimTarget::Windows, false))).unwrap();
    assert_eq!(wm.config().ui.side_window_dim_strength, 0);
    wm.apply(Action::Dim(DimOp::Toggle(DimTarget::Windows))).unwrap();
    assert_eq!(wm.config().ui.side_window_dim_strength, 12);
    wm.apply(Action::Dim(DimOp::Strength(DimTarget::Windows, 15))).unwrap();
    assert_eq!(wm.config().ui.side_window_dim_strength, 15);
}

#[test]
fn snapshot_side_window_dim_truecolor() {
    let mut b = strip(Color::Rgb(200, 220, 240), Color::Rgb(10, 20, 30));
    bilterm::ui::focus_dim::dim_rect(&mut b, Rect::new(0, 0, 3, 1), 12, Color::Rgb(10, 20, 30));
    insta::assert_snapshot!(bilterm::ui::focus_dim::describe(&b, b.area));
}
