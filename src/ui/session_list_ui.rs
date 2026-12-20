//! Session List popup renderer and shared layout geometry (`Modal::SessionList`).

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::config::BiltermConfig;
use crate::ui::find_ui::{FindStyles, chips_in_row, clean, is_empty, put, rect_end, render_frame, truncate};
use crate::ui::glyphs::GlyphSet;
use crate::ui::theme::ThemePalette;
use crate::wm::session_list::SessionListEntry;
use crate::wm::{WindowManager, inset_window_frame, rect_contains};

/// Window title drawn on the top border.
pub const SESSION_LIST_TITLE: &str = " SESSIONS ";
/// Minimum workspace size needed to draw the popup.
pub const MIN_AREA: (u16, u16) = (32, 6);
/// Right-aligned filter clear chip.
pub const CLEAR_LABEL: &str = "[clear]";
/// Footer chips, left to right.
pub const FOOTER_LABELS: [&str; 2] = ["[Enter switch]", "[Esc close]"];

/// Shared inner-area geometry used by both rendering and mouse hit-testing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionListLayout {
    pub query: Rect,
    pub clear_chip: Rect,
    pub list: Rect,
    pub footer: Rect,
    pub footer_chips: [Rect; 2],
}

/// Result of hit-testing a coordinate inside the Session List inner area.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionListHit {
    Clear,
    Switch,
    Close,
    Row(usize),
    EmptyList,
    Query,
    Footer,
}

/// Computes the first visible list row for `selected` within a viewport of `rows` rows.
pub fn viewport_start(selected: usize, rows: usize, total: usize) -> usize {
    selected
        .min(total.saturating_sub(1))
        .saturating_sub(rows.saturating_sub(1))
}

/// Pure geometry of the Session List modal's inner (frame-less) area.
pub fn session_list_layout(inner: Rect, _cfg: &BiltermConfig) -> SessionListLayout {
    let bottom = inner.y.saturating_add(inner.height);
    let mut top_y = inner.y;
    let mut bottom_y = bottom;

    let query_h = u16::from(top_y < bottom_y);
    let query_row = Rect::new(inner.x, top_y, inner.width, query_h);
    top_y += query_h;

    let footer_h = u16::from(bottom_y > top_y);
    bottom_y -= footer_h;
    let footer = Rect::new(inner.x, bottom_y, inner.width, footer_h);

    let list = Rect::new(inner.x, top_y, inner.width, bottom_y - top_y);

    let clear_w = CLEAR_LABEL.chars().count() as u16;
    let (query, clear_chip) = if query_row.height == 1 && query_row.width > clear_w + 1 {
        let q_w = query_row.width - clear_w - 1;
        (
            Rect::new(query_row.x, query_row.y, q_w, 1),
            Rect::new(query_row.x + query_row.width - clear_w, query_row.y, clear_w, 1),
        )
    } else {
        (query_row, Rect::new(query_row.x + query_row.width, query_row.y, 0, 0))
    };

    SessionListLayout {
        query,
        clear_chip,
        list,
        footer,
        footer_chips: chips_in_row(footer, FOOTER_LABELS),
    }
}

/// Hit-tests `(col, row)` against `layout`, mapping visible list rows to filtered indices.
pub fn hit_test_session_list(
    layout: &SessionListLayout,
    col: u16,
    row: u16,
    row_count: usize,
    selected: usize,
) -> Option<SessionListHit> {
    if rect_contains(layout.clear_chip, col, row) {
        return Some(SessionListHit::Clear);
    }
    if rect_contains(layout.footer_chips[0], col, row) {
        return Some(SessionListHit::Switch);
    }
    if rect_contains(layout.footer_chips[1], col, row) {
        return Some(SessionListHit::Close);
    }
    if rect_contains(layout.list, col, row) {
        let start = viewport_start(selected, usize::from(layout.list.height), row_count);
        let idx = start + usize::from(row - layout.list.y);
        return Some(if idx < row_count {
            SessionListHit::Row(idx)
        } else {
            SessionListHit::EmptyList
        });
    }
    if rect_contains(layout.query, col, row) {
        return Some(SessionListHit::Query);
    }
    if rect_contains(layout.footer, col, row) {
        return Some(SessionListHit::Footer);
    }
    None
}

/// Draws the Session List modal when `Modal::SessionList` is open.
pub(super) fn render_session_list_modal(
    wm: &WindowManager,
    workspace_area: Rect,
    cfg: &BiltermConfig,
    palette: &ThemePalette,
    glyphs: &GlyphSet,
    buf: &mut Buffer,
) {
    let Some((query, selected)) = wm.session_list_state() else {
        return;
    };
    let Some(outer) = wm.active_modal_rect(workspace_area) else {
        return;
    };
    render_frame(SESSION_LIST_TITLE, outer, workspace_area, cfg, palette, glyphs, buf);
    let inner = inset_window_frame(outer);
    if is_empty(inner) {
        return;
    }
    let st = FindStyles::new(cfg, palette, glyphs);
    let ascii = glyphs.oia_separator.is_ascii();
    let layout = session_list_layout(inner, cfg);
    let entries = wm.filtered_session_list(query);
    buf.set_style(inner, st.base);

    render_query(buf, &layout, query, ascii, &st);
    render_rows(buf, layout.list, &entries, selected, ascii, &st);
    render_footer(buf, &layout, entries.len(), selected, &st);
}

fn render_query(
    buf: &mut Buffer,
    layout: &SessionListLayout,
    query: &str,
    ascii: bool,
    st: &FindStyles,
) {
    if is_empty(layout.query) {
        return;
    }
    let shown = clean(query);
    let text = if ascii {
        format!("Filter > {shown}_")
    } else {
        format!("Filter ❯ {shown}▍")
    };
    let room = usize::from(layout.query.width);
    let mut tail: Vec<char> = Vec::new();
    let mut used = 0;
    for c in text.chars().rev() {
        let w = UnicodeWidthChar::width(c).unwrap_or(0);
        if used + w > room {
            break;
        }
        used += w;
        tail.push(c);
    }
    let clipped: String = tail.into_iter().rev().collect();
    put(buf, layout.query.x, layout.query.y, rect_end(layout.query), &clipped, st.accent);
    if !is_empty(layout.clear_chip) {
        let c = layout.clear_chip;
        put(buf, c.x, c.y, rect_end(c), CLEAR_LABEL, st.chip);
    }
}

fn status_symbol(entry: &SessionListEntry, ascii: bool) -> &'static str {
    if entry.active {
        if ascii { "*" } else { "●" }
    } else if entry.live {
        if ascii { "+" } else { "◉" }
    } else if entry.pending_restore {
        if ascii { "~" } else { "◌" }
    } else if ascii {
        "-"
    } else {
        "○"
    }
}

fn render_rows(
    buf: &mut Buffer,
    list: Rect,
    entries: &[SessionListEntry],
    selected: usize,
    ascii: bool,
    st: &FindStyles,
) {
    if is_empty(list) {
        return;
    }
    if entries.is_empty() {
        put(buf, list.x, list.y, rect_end(list), "No matching sessions", st.dim);
        return;
    }
    let rows = usize::from(list.height);
    let sel = selected.min(entries.len() - 1);
    let start = viewport_start(sel, rows, entries.len());
    for (i, entry) in entries.iter().enumerate().skip(start).take(rows) {
        let rect = Rect::new(list.x, list.y + (i - start) as u16, list.width, 1);
        draw_row(buf, rect, entry, i == sel, ascii, st);
    }
}

fn draw_row(
    buf: &mut Buffer,
    rect: Rect,
    entry: &SessionListEntry,
    selected: bool,
    ascii: bool,
    st: &FindStyles,
) {
    let base = if selected { st.selected } else { st.base };
    buf.set_style(rect, base);
    let end = rect_end(rect);
    let cursor = match (selected, ascii) {
        (false, _) => " ",
        (true, true) => ">",
        (true, false) => "▎",
    };
    let mut x = put(buf, rect.x, rect.y, end, cursor, if selected { st.selected } else { st.accent });
    let sym = status_symbol(entry, ascii);
    let sym_style = if selected {
        base
    } else if entry.active || entry.live {
        st.accent
    } else {
        st.dim
    };
    x = put(buf, x.saturating_add(1), rect.y, end, sym, sym_style);
    x = x.saturating_add(1);

    let badges = entry.status_badges();
    let tag = if badges.is_empty() {
        String::new()
    } else {
        format!("[{}]", badges.join(","))
    };
    let count_str = entry
        .pane_count
        .map(|n| if n == 1 { "1 pane".to_string() } else { format!("{n} panes") })
        .unwrap_or_default();
    let right_text = match (count_str.is_empty(), tag.is_empty()) {
        (true, true) => String::new(),
        (false, true) => count_str,
        (true, false) => tag,
        (false, false) => format!("{count_str} {tag}"),
    };
    let width = usize::from(end.saturating_sub(x));
    let right_t = truncate(&right_text, width.saturating_sub(4).min(width), st.ellipsis());
    let right_w = UnicodeWidthStr::width(right_t.as_str());
    let name_room = width.saturating_sub(if right_w > 0 { right_w + 1 } else { 0 });
    let name_t = truncate(&clean(&entry.name), name_room, st.ellipsis());
    put(buf, x, rect.y, end, &name_t, base);

    if right_w > 0 {
        let rx = end.saturating_sub(right_w as u16);
        if rx >= x {
            let rstyle = if selected { base } else if entry.active { st.accent } else { st.dim };
            put(buf, rx, rect.y, end, &right_t, rstyle);
        }
    }
}

fn render_footer(
    buf: &mut Buffer,
    layout: &SessionListLayout,
    total: usize,
    selected: usize,
    st: &FindStyles,
) {
    if is_empty(layout.footer) {
        return;
    }
    for (i, chip) in layout.footer_chips.iter().enumerate() {
        if !is_empty(*chip) {
            put(buf, chip.x, chip.y, rect_end(*chip), FOOTER_LABELS[i], st.chip);
        }
    }
    if total > 0 {
        let left_end = layout
            .footer_chips
            .iter()
            .filter(|c| !is_empty(**c))
            .map(|c| rect_end(*c))
            .max()
            .unwrap_or(layout.footer.x);
        let pos = format!("{}/{}", selected.min(total - 1) + 1, total);
        let w = UnicodeWidthStr::width(pos.as_str()) as u16;
        let x = rect_end(layout.footer).saturating_sub(w);
        if x > left_end {
            put(buf, x, layout.footer.y, rect_end(layout.footer), &pos, st.dim);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_has_no_overlap_and_places_chips() {
        let inner = Rect::new(1, 1, 70, 12);
        let l = session_list_layout(inner, &BiltermConfig::default());
        assert_eq!(l.query.y, 1);
        assert_eq!(l.clear_chip.x + l.clear_chip.width, inner.x + inner.width);
        assert_eq!(l.list, Rect::new(1, 2, 70, 10));
        assert_eq!(l.footer, Rect::new(1, 12, 70, 1));
        assert!(!l.query.intersects(l.clear_chip));
        assert!(!l.footer_chips[0].intersects(l.footer_chips[1]));
    }
}
