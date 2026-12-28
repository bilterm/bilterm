//! Hints mode badges (`ECO-01`, `LINK-03`). A hint with a link is underlined past its badge and has
//! a yellow badge; one without is not underlined and has a grey badge. Where neither shows (a text
//! console), the status line names what is selected.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};

use crate::pane::CompositePane;

/// Draws the `[a]`, `[b]`, ... badges over the pane's canvas while hints mode is active.
pub(super) fn render_hint_badges(pane: &CompositePane, canvas: Rect, rows: u16, cols: u16, buf: &mut Buffer) {
    let state = pane.hints_mode();
    if !state.active {
        return;
    }
    for (idx, hint) in state.hints.iter().enumerate() {
        if hint.row >= rows {
            continue;
        }
        let is_sel = idx == state.selected;
        let is_link = hint.link.is_some();
        let span_fg = if is_sel { Color::Rgb(255, 255, 85) } else { Color::Rgb(85, 255, 255) };
        let underline = if is_link { Modifier::UNDERLINED } else { Modifier::empty() };
        for c in hint.start_col..=hint.end_col.min(cols.saturating_sub(1)) {
            if let Some(cell) = buf.cell_mut((canvas.x + c, canvas.y + hint.row)) {
                let mut style = cell.style().fg(span_fg).add_modifier(Modifier::BOLD | underline);
                if !is_link {
                    style = style.remove_modifier(Modifier::UNDERLINED);
                }
                cell.set_style(style);
            }
        }
        let badge_bg = match (is_link, is_sel) {
            (true, false) => Color::Rgb(255, 255, 85),
            (true, true) => Color::Rgb(255, 176, 0),
            (false, false) => Color::Rgb(170, 170, 170),
            (false, true) => Color::Rgb(255, 255, 255),
        };
        let badge = format!("[{}]", hint.label);
        for (ch_idx, ch) in badge.chars().enumerate() {
            let col = hint.start_col.saturating_add(ch_idx as u16);
            if col < cols
                && let Some(cell) = buf.cell_mut((canvas.x + col, canvas.y + hint.row))
            {
                let mut sym = [0u8; 4];
                cell.set_symbol(ch.encode_utf8(&mut sym));
                cell.set_style(Style::default().fg(Color::Black).bg(badge_bg).add_modifier(Modifier::BOLD));
            }
        }
    }
}
