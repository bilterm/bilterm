//! Seven-segment "LED" digits for the status bar and title bars (`[ui] led_digits`).
//!
//! Digits are rewritten to the single-cell Unicode glyphs `U+1FBF0`..`U+1FBF9` (Symbols for Legacy
//! Computing, "segmented digit"), after the row is drawn. Every glyph is exactly one column wide,
//! so no layout, truncation or hit-test rectangle moves. Off by default: the glyphs need a font that
//! has them (many terminal fonts fall back or show a box).

use crate::config::ui::LedDigits;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

/// First of the ten segmented digits (`0`).
const BASE: u32 = 0x1FBF0;

/// The LED glyph for an ASCII digit, else `None`.
pub fn glyph(c: char) -> Option<char> {
    c.to_digit(10).filter(|_| c.is_ascii_digit()).and_then(|d| char::from_u32(BASE + d))
}

/// `s` with every ASCII digit replaced by its LED glyph.
pub fn convert(s: &str) -> String {
    s.chars().map(|c| glyph(c).unwrap_or(c)).collect()
}

/// Rewrites the digits in the cells of `row` (inside `area`'s x-range) in place; styles are kept.
fn convert_row(buf: &mut Buffer, area: Rect, y: u16) {
    let area = area.intersection(*buf.area());
    if y < area.y || y >= area.bottom() {
        return;
    }
    for x in area.x..area.right() {
        let cell = &mut buf[(x, y)];
        let mut chars = cell.symbol().chars();
        if let (Some(c), None) = (chars.next(), chars.next())
            && let Some(g) = glyph(c)
        {
            cell.set_char(g);
        }
    }
}

/// Status-bar row (`status_rect`), when `[ui] led_digits` includes the status bar.
pub fn apply_status_bar(mode: LedDigits, buf: &mut Buffer, status_rect: Rect) {
    if mode.status_bar() {
        convert_row(buf, status_rect, status_rect.y);
    }
}

/// Top border row of a pane frame (`outer`): id chip, title and coordinate badge.
pub fn apply_title_bar(mode: LedDigits, buf: &mut Buffer, outer: Rect) {
    if mode.title_bars() {
        convert_row(buf, outer, outer.y);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use unicode_width::UnicodeWidthChar;

    #[test]
    fn maps_each_digit_to_one_column_glyphs() {
        for (i, c) in "0123456789".chars().enumerate() {
            let g = glyph(c).unwrap();
            assert_eq!(g as u32, BASE + i as u32);
            assert_eq!(g.width(), Some(1), "{g:?} must stay one cell wide");
        }
        assert_eq!(glyph('a'), None);
        assert_eq!(glyph('٣'), None, "non-ASCII digits are left alone");
    }

    #[test]
    fn convert_keeps_everything_but_digits() {
        assert_eq!(convert("#2 L:10"), format!("#{} L:{}{}", glyph('2').unwrap(), glyph('1').unwrap(), glyph('0').unwrap()));
        assert_eq!(convert("zsh"), "zsh");
    }

    #[test]
    fn only_the_requested_row_changes() {
        let area = Rect::new(0, 0, 6, 2);
        let mut buf = Buffer::empty(area);
        buf.set_string(0, 0, "#12 ab", ratatui::style::Style::default());
        buf.set_string(0, 1, "#34 cd", ratatui::style::Style::default());
        apply_title_bar(LedDigits::Titles, &mut buf, area);
        assert_eq!(buf[(1, 0)].symbol(), glyph('1').unwrap().to_string());
        assert_eq!(buf[(1, 1)].symbol(), "3");
        apply_status_bar(LedDigits::Titles, &mut buf, Rect::new(0, 1, 6, 1));
        assert_eq!(buf[(1, 1)].symbol(), "3", "titles-only leaves the status bar alone");
        apply_status_bar(LedDigits::Both, &mut buf, Rect::new(0, 1, 6, 1));
        assert_eq!(buf[(1, 1)].symbol(), glyph('3').unwrap().to_string());
    }
}
