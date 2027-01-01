//! `OSC 8` hyperlink cell-span tracking (`LINK-04`, Phase 72.1).
//!
//! Tracks open and closed `OSC 8` spans separately on primary and alternate screens using
//! monotonic absolute row coordinates (`scroll_base + viewport_row - scrollback_offset`) so spans
//! survive scrolling without rewriting stored entries. All caps are strictly bounded against
//! hostile output: count (`MAX_OSC8_LINKS`), URI bytes (`MAX_OSC8_URI_BYTES`), `id=` bytes
//! (`MAX_OSC8_ID_BYTES`), captured text bytes (`MAX_OSC8_SPAN_TEXT_BYTES`), and span height
//! (`MAX_OSC8_SPAN_ROWS`). Lookup verifies that live cells still hold the recorded text so
//! overwrites, erases, and reflows never leave stale click targets behind.

use crate::links::{LinkSpan, LinkTarget};
use super::MAX_OSC8_LINKS;

/// Longest `OSC 8` URI retained; longer links are ignored rather than truncated to a different target.
pub(super) const MAX_OSC8_URI_BYTES: usize = 2048;
/// Longest `OSC 8` `id=` parameter retained.
pub(super) const MAX_OSC8_ID_BYTES: usize = 256;
/// Longest visible text captured for one `OSC 8` span.
pub(super) const MAX_OSC8_SPAN_TEXT_BYTES: usize = 2048;
/// Tallest single `OSC 8` span retained (in terminal rows).
pub(super) const MAX_OSC8_SPAN_ROWS: usize = 64;

/// A finalized `OSC 8` hyperlink spanning inclusive absolute `(row, col)` cells.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Osc8Span {
    pub id: Option<String>,
    pub uri: String,
    /// Inclusive start `(abs_row, col)`.
    pub start: (usize, u16),
    /// Inclusive end `(abs_row, col)`.
    pub end: (usize, u16),
    /// Visible cell text captured when the span closed.
    pub text: String,
}

#[derive(Clone, Debug)]
struct OpenOsc8 {
    id: Option<String>,
    uri: String,
    start: (usize, u16),
}

#[derive(Clone, Debug, Default)]
struct Osc8ScreenState {
    active: Option<OpenOsc8>,
    spans: Vec<Osc8Span>,
    /// Monotonic count of rows scrolled off the top of this screen.
    scroll_base: usize,
}

/// Primary and alternate screen `OSC 8` span state owned by [`super::VtParser`].
#[derive(Clone, Debug, Default)]
pub(super) struct Osc8Tracker {
    primary: Osc8ScreenState,
    alt: Osc8ScreenState,
}

impl Osc8Tracker {
    fn screen(&self, is_alt: bool) -> &Osc8ScreenState {
        if is_alt { &self.alt } else { &self.primary }
    }

    fn screen_mut(&mut self, is_alt: bool) -> &mut Osc8ScreenState {
        if is_alt { &mut self.alt } else { &mut self.primary }
    }

    pub(super) fn has_any(&self, is_alt: bool) -> bool {
        let s = self.screen(is_alt);
        s.active.is_some() || !s.spans.is_empty()
    }

    pub(super) fn spans(&self, is_alt: bool) -> &[Osc8Span] {
        &self.screen(is_alt).spans
    }

    pub(super) fn sync_scroll_base(&mut self, is_alt: bool, used: usize) {
        let s = self.screen_mut(is_alt);
        if used > s.scroll_base {
            s.scroll_base = used;
        }
    }

    pub(super) fn add_scroll(&mut self, is_alt: bool, delta: usize) {
        let s = self.screen_mut(is_alt);
        s.scroll_base = s.scroll_base.saturating_add(delta);
    }

    /// Opens a new `OSC 8` span at `(cur_row, cur_col)`, closing any currently open span first.
    pub(super) fn open(
        &mut self,
        is_alt: bool,
        screen: &vt100_ctt::Screen,
        id: Option<String>,
        uri: String,
        cur_row: u16,
        cur_col: u16,
    ) {
        self.close(is_alt, screen, cur_row, cur_col);
        let s = self.screen_mut(is_alt);
        let start_abs = s.scroll_base.saturating_add(usize::from(cur_row));
        s.active = Some(OpenOsc8 { id, uri, start: (start_abs, cur_col) });
    }

    /// Closes the active `OSC 8` span at cursor `(cur_row, cur_col)` if one is open.
    pub(super) fn close(
        &mut self,
        is_alt: bool,
        screen: &vt100_ctt::Screen,
        cur_row: u16,
        cur_col: u16,
    ) {
        let s = self.screen_mut(is_alt);
        let Some(open) = s.active.take() else { return };
        let (rows, cols) = screen.size();
        if rows == 0 || cols == 0 {
            return;
        }
        let end_cur_abs = s.scroll_base.saturating_add(usize::from(cur_row));
        let Some(end) = end_cell_before(open.start, (end_cur_abs, cur_col), cols, screen, s.scroll_base) else {
            return;
        };
        if end < open.start {
            return;
        }
        let height = end.0.saturating_sub(open.start.0).saturating_add(1);
        if height > MAX_OSC8_SPAN_ROWS {
            return;
        }
        let Some(text) = read_abs_span_text(screen, s.scroll_base, open.start, end) else {
            return;
        };
        if text.is_empty() || text.len() > MAX_OSC8_SPAN_TEXT_BYTES {
            return;
        }
        let span = Osc8Span { id: open.id, uri: open.uri, start: open.start, end, text };
        push_or_merge_span(&mut s.spans, span, cols);
    }

    /// Clears spans overlapping the visible screen (for `CSI 2J`); scrollback spans stay.
    pub(super) fn clear_visible(&mut self, is_alt: bool) {
        let s = self.screen_mut(is_alt);
        s.active = None;
        let top = s.scroll_base;
        s.spans.retain(|sp| sp.end.0 < top);
    }

    /// Clears spans stored above the active primary screen (for `CSI 3J`).
    pub(super) fn clear_scrollback(&mut self) {
        let top = self.primary.scroll_base;
        self.primary.spans.retain(|sp| sp.end.0 >= top);
    }

    /// Clears alternate-screen spans on alt-screen enter/exit.
    pub(super) fn clear_alt(&mut self) {
        self.alt = Osc8ScreenState::default();
    }

    /// Clears spans on the affected screen after a column-changing reflow.
    pub(super) fn clear_screen_on_reflow(&mut self, is_alt: bool) {
        let s = self.screen_mut(is_alt);
        s.active = None;
        s.spans.clear();
    }

    /// Clears all spans on both screens (for `ESC c` / RIS).
    pub(super) fn clear_all(&mut self) {
        self.primary = Osc8ScreenState::default();
        self.alt = Osc8ScreenState::default();
    }

    /// Drops only scrollback history spans on the primary screen (for `clear_scrollback`).
    pub(super) fn reset_primary_history(&mut self) {
        let top = self.primary.scroll_base;
        self.primary.spans.retain(|sp| sp.end.0 >= top);
    }

    /// All visible, live-cell-verified `OSC 8` spans on the current viewport, in reading order.
    pub(super) fn visible_spans(&self, is_alt: bool, screen: &vt100_ctt::Screen) -> Vec<LinkSpan> {
        let s = self.screen(is_alt);
        if s.spans.is_empty() {
            return Vec::new();
        }
        let (rows, cols) = screen.size();
        if rows == 0 || cols == 0 {
            return Vec::new();
        }
        let top_abs = s.scroll_base.saturating_sub(if is_alt { 0 } else { screen.scrollback() });
        let bottom_abs = top_abs.saturating_add(usize::from(rows) - 1);
        let mut out = Vec::new();
        for sp in &s.spans {
            if sp.end.0 < top_abs || sp.start.0 > bottom_abs {
                continue;
            }
            if sp.start.0 < top_abs || sp.end.0 > bottom_abs {
                continue;
            }
            let Some(live) = read_abs_span_text(screen, top_abs, sp.start, sp.end) else {
                continue;
            };
            if live != sp.text {
                continue;
            }
            let start_row = (sp.start.0 - top_abs) as u16;
            let end_row = (sp.end.0 - top_abs) as u16;
            let start_col = sp.start.1.min(cols - 1);
            let end_col = sp.end.1.min(cols - 1);
            out.push(LinkSpan {
                start: (start_row, start_col),
                end: (end_row, end_col),
                target: LinkTarget::Osc8 { uri: sp.uri.clone(), text: sp.text.clone() },
            });
        }
        out.sort_by_key(|sp| sp.start);
        out
    }

    /// The live-cell-verified `OSC 8` span covering viewport cell `(row, col)`, if any.
    pub(super) fn span_at(
        &self,
        is_alt: bool,
        screen: &vt100_ctt::Screen,
        row: u16,
        col: u16,
    ) -> Option<LinkSpan> {
        // Iterate from newest to oldest so an overwriting hyperlink wins on the same cell.
        let s = self.screen(is_alt);
        if s.spans.is_empty() {
            return None;
        }
        let (rows, cols) = screen.size();
        if row >= rows || col >= cols {
            return None;
        }
        let top_abs = s.scroll_base.saturating_sub(if is_alt { 0 } else { screen.scrollback() });
        let bottom_abs = top_abs.saturating_add(usize::from(rows) - 1);
        let q_abs = top_abs.saturating_add(usize::from(row));
        for sp in s.spans.iter().rev() {
            if (q_abs, col) < sp.start || (q_abs, col) > sp.end {
                continue;
            }
            if sp.start.0 < top_abs || sp.end.0 > bottom_abs {
                continue;
            }
            let Some(live) = read_abs_span_text(screen, top_abs, sp.start, sp.end) else {
                continue;
            };
            if live != sp.text {
                continue;
            }
            return Some(LinkSpan {
                start: ((sp.start.0 - top_abs) as u16, sp.start.1.min(cols - 1)),
                end: ((sp.end.0 - top_abs) as u16, sp.end.1.min(cols - 1)),
                target: LinkTarget::Osc8 { uri: sp.uri.clone(), text: sp.text.clone() },
            });
        }
        None
    }
}

/// Pushes `span`, merging with the previous span when both share a non-empty `id`, identical `uri`,
/// and are immediately adjacent in reading order. Bounds total count to `MAX_OSC8_LINKS`.
fn push_or_merge_span(spans: &mut Vec<Osc8Span>, span: Osc8Span, cols: u16) {
    if let Some(prev) = spans.last_mut()
        && let (Some(pid), Some(sid)) = (prev.id.as_deref(), span.id.as_deref())
        && !pid.is_empty()
        && pid == sid
        && prev.uri == span.uri
        && are_adjacent(prev.end, span.start, cols)
    {
        let height = span.end.0.saturating_sub(prev.start.0).saturating_add(1);
        if height <= MAX_OSC8_SPAN_ROWS
            && prev.text.len().saturating_add(span.text.len()) <= MAX_OSC8_SPAN_TEXT_BYTES
        {
            prev.end = span.end;
            prev.text.push_str(&span.text);
            return;
        }
    }
    if spans.len() >= MAX_OSC8_LINKS {
        spans.drain(..=spans.len() - MAX_OSC8_LINKS);
    }
    spans.push(span);
}

fn are_adjacent(end: (usize, u16), start: (usize, u16), cols: u16) -> bool {
    (end.0 == start.0 && end.1.saturating_add(1) == start.1)
        || (end.0.saturating_add(1) == start.0 && end.1 == cols.saturating_sub(1) && start.1 == 0)
}

/// Computes the inclusive last cell before cursor `(end_row, end_col)`.
fn end_cell_before(
    start: (usize, u16),
    end_cur: (usize, u16),
    cols: u16,
    screen: &vt100_ctt::Screen,
    top_abs: usize,
) -> Option<(usize, u16)> {
    if end_cur <= start {
        return None;
    }
    if end_cur.1 > 0 {
        return Some((end_cur.0, end_cur.1.min(cols) - 1));
    }
    let prev_abs = end_cur.0.checked_sub(1)?;
    if prev_abs < start.0 {
        return None;
    }
    let vis_r = prev_abs.checked_sub(top_abs)? as u16;
    let last_col = if screen.row_wrapped(vis_r) {
        cols.saturating_sub(1)
    } else {
        let mut last = None;
        for c in (0..cols).rev() {
            if let Some(cell) = screen.cell(vis_r, c)
                && (cell.has_contents() || cell.is_wide_continuation())
            {
                last = Some(c);
                break;
            }
        }
        last.unwrap_or(0)
    };
    Some((prev_abs, last_col))
}

/// Reads the visible text between inclusive `(start, end)` relative to `top_abs`.
/// Returns `None` if either endpoint lies outside the current viewport.
fn read_abs_span_text(
    screen: &vt100_ctt::Screen,
    top_abs: usize,
    start: (usize, u16),
    end: (usize, u16),
) -> Option<String> {
    let (rows, cols) = screen.size();
    let bottom_abs = top_abs.checked_add(usize::from(rows).checked_sub(1)?)?;
    if start.0 < top_abs || end.0 > bottom_abs || start > end {
        return None;
    }
    let start_r = (start.0 - top_abs) as u16;
    let end_r = (end.0 - top_abs) as u16;
    let mut out = String::new();
    for r in start_r..=end_r {
        let c_lo = if r == start_r { start.1.min(cols.saturating_sub(1)) } else { 0 };
        let c_hi = if r == end_r { end.1.min(cols.saturating_sub(1)) } else { cols.saturating_sub(1) };
        for c in c_lo..=c_hi {
            let Some(cell) = screen.cell(r, c) else { continue };
            if cell.is_wide_continuation() {
                continue;
            }
            if cell.has_contents() {
                out.push_str(cell.contents());
            } else {
                out.push(' ');
            }
            if out.len() > MAX_OSC8_SPAN_TEXT_BYTES {
                return Some(out);
            }
        }
    }
    Some(out)
}

#[cfg(test)]
#[path = "osc8_span_tests.rs"]
mod tests;
