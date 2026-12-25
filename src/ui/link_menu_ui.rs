//! The link menu shown by a right click on a URL or a path (`URL-01`): geometry, hit test and render.
//! One layout function feeds the renderer and the mouse handler so they never disagree.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use unicode_width::UnicodeWidthChar;

use crate::wm::link_menu::LinkMenuState;
use crate::wm::WindowManager;

/// Widest the menu grows (the header is truncated to fit).
const MAX_MENU_WIDTH: u16 = 60;

/// Placement of the open menu: its rect and the screen row of each item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkMenuLayout {
    pub rect: Rect,
    pub item_rows: Vec<u16>,
}

/// Where `menu` is drawn inside `area` (`None` when it cannot fit).
pub fn link_menu_layout(menu: &LinkMenuState, area: Rect) -> Option<LinkMenuLayout> {
    let longest_item = menu.items.iter().map(|i| menu.label(i).chars().count()).max().unwrap_or(0) as u16;
    let header_w = menu.header.chars().count() as u16;
    let note_w = menu.note.as_ref().map_or(0, |n| n.chars().count()) as u16;
    let notes = u16::from(menu.note.is_some());
    let w = (longest_item.max(header_w).max(note_w).saturating_add(2)).clamp(12, MAX_MENU_WIDTH).min(area.width);
    let h = (menu.items.len() as u16).saturating_add(1 + notes).min(area.height);
    if w < 8 || h < 2 + notes {
        return None;
    }
    let (ax, ay) = menu.anchor.unwrap_or((area.x + area.width.saturating_sub(w) / 2, area.y + area.height.saturating_sub(h) / 2));
    let x = ax.clamp(area.x, area.x + area.width - w);
    let bottom = area.y + area.height;
    let y = if ay.saturating_add(1) + h <= bottom { ay.saturating_add(1).max(area.y) } else { bottom.saturating_sub(h).max(area.y) };
    let item_rows = (0..h - 1 - notes).map(|i| y + 1 + notes + i).collect();
    Some(LinkMenuLayout { rect: Rect::new(x, y, w, h), item_rows })
}

/// Index of the item under screen cell `(col, row)`.
pub fn link_menu_item_at(menu: &LinkMenuState, area: Rect, col: u16, row: u16) -> Option<usize> {
    let lay = link_menu_layout(menu, area)?;
    if col < lay.rect.x || col >= lay.rect.x + lay.rect.width {
        return None;
    }
    lay.item_rows.iter().position(|&y| y == row)
}

/// `true` when `(col, row)` is inside the menu.
pub fn link_menu_contains(menu: &LinkMenuState, area: Rect, col: u16, row: u16) -> bool {
    link_menu_layout(menu, area).is_some_and(|l| crate::wm::rect_contains(l.rect, col, row))
}

/// Writes `text` from `(x, y)`, clipped to `width` columns, with control characters dropped.
fn put_line(buf: &mut Buffer, x: u16, y: u16, width: u16, text: &str, style: Style) {
    let mut col = 0u16;
    for ch in text.chars().filter(|c| !c.is_control()) {
        let w = ch.width().unwrap_or(0) as u16;
        if w == 0 || col + w > width {
            if col + w > width {
                break;
            }
            continue;
        }
        if let Some(cell) = buf.cell_mut((x + col, y)) {
            cell.set_symbol(ch.encode_utf8(&mut [0; 4])).set_style(style);
        }
        col += w;
    }
}

/// Renders the open link menu over everything else.
pub fn render_link_menu(wm: &WindowManager, area: Rect, buf: &mut Buffer) {
    let Some(menu) = wm.link_menu() else { return };
    let Some(lay) = link_menu_layout(menu, area) else { return };
    let palette = wm.config().palette();
    let body = Style::default().fg(palette.window_frame_bg).bg(palette.title_fg);
    for y in lay.rect.y..lay.rect.y + lay.rect.height {
        for x in lay.rect.x..lay.rect.x + lay.rect.width {
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.set_symbol(" ").set_style(body);
            }
        }
    }
    let inner_w = lay.rect.width.saturating_sub(1);
    let header = crate::vt::sanitize_display(&menu.header, usize::from(inner_w));
    put_line(buf, lay.rect.x + 1, lay.rect.y, inner_w, &header, body.add_modifier(Modifier::BOLD | Modifier::UNDERLINED));
    if let Some(note) = &menu.note {
        let note = crate::vt::sanitize_display(note, usize::from(inner_w));
        put_line(buf, lay.rect.x + 1, lay.rect.y + 1, inner_w, &note, body.add_modifier(Modifier::DIM));
    }
    for (i, (item, &y)) in menu.items.iter().zip(&lay.item_rows).enumerate() {
        let style = if i == menu.selected { body.add_modifier(Modifier::REVERSED) } else { body };
        for x in lay.rect.x..lay.rect.x + lay.rect.width {
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.set_style(style);
            }
        }
        put_line(buf, lay.rect.x + 1, y, inner_w, &menu.label(item), style);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wm::link_menu::LinkMenuItem;

    fn menu(anchor: Option<(u16, u16)>) -> LinkMenuState {
        LinkMenuState {
            target: crate::links::LinkTarget::Url("https://example.com/x".into()),
            header: "https://example.com/x".into(),
            note: None,
            pane: 1,
            anchor,
            items: vec![LinkMenuItem::OpenUrl(None), LinkMenuItem::OpenUrl(Some("firefox".into())), LinkMenuItem::Copy],
            selected: 0,
        }
    }

    #[test]
    fn layout_hangs_below_anchor_and_clamps_to_area() {
        let area = Rect::new(0, 0, 80, 24);
        let lay = link_menu_layout(&menu(Some((10, 5))), area).unwrap();
        assert_eq!((lay.rect.x, lay.rect.y, lay.rect.height), (10, 6, 4));
        assert_eq!(lay.item_rows, vec![7, 8, 9]);
        let lay = link_menu_layout(&menu(Some((79, 23))), area).unwrap();
        assert!(lay.rect.x + lay.rect.width <= 80 && lay.rect.y + lay.rect.height <= 24);
    }

    #[test]
    fn note_row_is_not_an_item() {
        let area = Rect::new(0, 0, 80, 24);
        let mut m = menu(Some((10, 5)));
        m.note = Some("why".into());
        assert_eq!(link_menu_item_at(&m, area, 12, 7), None);
        assert_eq!(link_menu_item_at(&m, area, 12, 8), Some(0));
        assert_eq!(link_menu_layout(&m, area).unwrap().rect.height, 5);
    }

    #[test]
    fn hit_test_maps_rows_to_items() {
        let area = Rect::new(0, 0, 80, 24);
        let m = menu(Some((10, 5)));
        assert_eq!(link_menu_item_at(&m, area, 12, 7), Some(0));
        assert_eq!(link_menu_item_at(&m, area, 12, 9), Some(2));
        assert_eq!(link_menu_item_at(&m, area, 12, 6), None, "the header row is not an item");
        assert_eq!(link_menu_item_at(&m, area, 2, 7), None);
        assert!(link_menu_contains(&m, area, 12, 6));
    }
}
