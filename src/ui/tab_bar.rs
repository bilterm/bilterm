//! Tab bar of the tabbed workspace layout (`WorkspaceLayoutMode::Tabbed`, `wm/tabbed.rs`).
//!
//! The bar starts with where you are (`◈ session › ▣ tabs │`, see [`location_crumb`]) when wide
//! enough. Read-only view over `WindowManager`: one tab per pane in the session's order, the
//! focused one bracketed and highlighted, `!` on a tab whose window needs attention (bell, unread mail,
//! exited shell, ... - `pane_needs_attention`) and `*` on one running a foreground command. When
//! the tabs do not fit, the strip scrolls so the active tab stays visible and `<` / `>` mark the
//! hidden side (clicking them steps one tab). Layout and hit-testing share [`layout_tabs`] so
//! they cannot disagree.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::Span;

use crate::pane::PaneId;
use crate::ui::design::{ColorRole, DesignTokens};
use crate::ui::glyphs::GlyphPack;
use crate::ui::theme::ThemePalette;
use crate::wm::{WindowManager, WorkspaceLayoutMode};

/// Longest title shown on one tab before it is cut with `…`.
pub const MAX_TAB_TITLE: usize = 24;

/// One positioned tab. `x0..x1` are absolute columns (x1 exclusive).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabCell {
    pub pane: PaneId,
    pub label: String,
    pub active: bool,
    pub attention: bool,
    pub x0: u16,
    pub x1: u16,
}

/// The visible part of the strip plus the overflow markers' columns.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TabStrip {
    pub tabs: Vec<TabCell>,
    /// Column of the `<` marker when tabs are hidden on the left.
    pub prev: Option<u16>,
    /// Column of the `>` marker when tabs are hidden on the right.
    pub next: Option<u16>,
}

/// What a click on the bar lands on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabHit {
    Tab(PaneId),
    Prev,
    Next,
}

/// Where you are, by level: `◈ session › ▣ tabs`, plus `› #id` with `with_pane`. Shared by the tab
/// bar, the pill bar and the menubar so all three read alike.
pub fn location_crumb(wm: &WindowManager, with_pane: bool) -> String {
    let g = wm.config().glyph_set();
    let session = crate::vt::sanitize_display(&wm.config().history_session, MAX_TAB_TITLE);
    let mode = match wm.layout_mode() {
        WorkspaceLayoutMode::Tiled => "tiled",
        WorkspaceLayoutMode::Stacked => "stacked",
        WorkspaceLayoutMode::Tabbed => "tabs",
    };
    let sep = g.current_mark;
    let mut s = format!("{} {session} {sep} {} {mode}", g.session_icon, g.window_icon);
    if with_pane {
        s.push_str(&format!(" {sep} #{}", wm.active_pane_id()));
    }
    s
}

/// Splits a one-row bar into the crumb in front and the room left for entries. The crumb is dropped
/// (empty) when less than `MIN_ENTRY_COLS` columns would remain.
pub fn split_crumb(wm: &WindowManager, bar: Rect) -> (String, Rect) {
    const MIN_ENTRY_COLS: u16 = 30;
    let divider = if wm.config().glyphs == GlyphPack::Ascii { "|" } else { "│" };
    let crumb = format!(" {} {divider} ", location_crumb(wm, false));
    let w = Span::raw(crumb.as_str()).width() as u16;
    if bar.width < w.saturating_add(MIN_ENTRY_COLS) {
        return (String::new(), bar);
    }
    (crumb, Rect { x: bar.x + w, width: bar.width - w, ..bar })
}

fn cut(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Builds `(pane, label, active, attention)` for every tab, labels already cut to `max_w` columns.
fn tab_labels(wm: &WindowManager, max_w: usize) -> Vec<(PaneId, String, bool, bool)> {
    let active = wm.active_pane_id();
    wm.tab_order()
        .into_iter()
        .enumerate()
        .map(|(i, id)| {
            let pane = wm.pane(id);
            let title = pane.map(|p| p.title().trim().to_string()).unwrap_or_default();
            let attention = wm.pane_needs_attention(id);
            let mark = if attention {
                '!'
            } else if pane.is_some_and(|p| p.has_foreground_subcommand()) {
                '*'
            } else {
                ' '
            };
            // Brackets mark the current tab without relying on colour.
            let (open, close) = if id == active { ("[", "]") } else { (" ", " ") };
            let label = format!("{open}{mark}{}:{}{close}", i + 1, cut(&title, MAX_TAB_TITLE));
            (id, cut(&label, max_w.max(1)), id == active, attention)
        })
        .collect()
}

/// Positions the tabs inside `bar`, scrolling so the active tab is always shown.
pub fn layout_tabs(wm: &WindowManager, bar: Rect) -> TabStrip {
    let bar = split_crumb(wm, bar).1;
    let width = usize::from(bar.width);
    let all = tab_labels(wm, width);
    if width == 0 || all.is_empty() {
        return TabStrip::default();
    }
    let total: usize = all.iter().map(|t| t.1.chars().count() + 1).sum::<usize>() - 1;
    if total <= width {
        return TabStrip { tabs: positioned(bar.x, all), prev: None, next: None };
    }
    // Overflow: one column each side is kept for the `<` / `>` markers.
    let avail = width.saturating_sub(2).max(1);
    place(bar, tab_labels(wm, avail), avail)
}

fn positioned(mut x: u16, tabs: Vec<(PaneId, String, bool, bool)>) -> Vec<TabCell> {
    let mut out = Vec::with_capacity(tabs.len());
    for (pane, label, active, attention) in tabs {
        let lw = label.chars().count() as u16;
        out.push(TabCell { pane, label, active, attention, x0: x, x1: x + lw });
        x += lw + 1;
    }
    out
}

/// Overflowing strip: picks the window of tabs around the active one that fits `avail` columns.
fn place(bar: Rect, all: Vec<(PaneId, String, bool, bool)>, avail: usize) -> TabStrip {
    let n = all.len();
    let w: Vec<usize> = all.iter().map(|t| t.1.chars().count()).collect();
    let a = all.iter().position(|t| t.2).unwrap_or(0);
    let (mut start, mut end, mut used) = (a, a + 1, w[a]);
    while end < n && used + 1 + w[end] <= avail {
        used += 1 + w[end];
        end += 1;
    }
    while start > 0 && used + 1 + w[start - 1] <= avail {
        start -= 1;
        used += 1 + w[start];
    }
    TabStrip {
        tabs: positioned(bar.x + 1, all.into_iter().skip(start).take(end - start).collect()),
        prev: (start > 0).then_some(bar.x),
        next: (end < n).then_some(bar.x + bar.width - 1),
    }
}

/// What lies under absolute column `col` of the bar.
pub fn tab_at(wm: &WindowManager, bar: Rect, col: u16) -> Option<TabHit> {
    let strip = layout_tabs(wm, bar);
    if strip.prev == Some(col) {
        return Some(TabHit::Prev);
    }
    if strip.next == Some(col) {
        return Some(TabHit::Next);
    }
    strip.tabs.iter().find(|t| col >= t.x0 && col < t.x1).map(|t| TabHit::Tab(t.pane))
}

/// Draws the bar.
pub fn render_tab_bar(wm: &WindowManager, bar: Rect, palette: &ThemePalette, buf: &mut Buffer) {
    if bar.width == 0 || bar.height == 0 {
        return;
    }
    let t = DesignTokens::from_palette(palette);
    let base = Style::default().fg(t.get(ColorRole::TextMuted)).bg(t.get(ColorRole::Canvas));
    for x in bar.x..bar.x + bar.width {
        if let Some(c) = buf.cell_mut((x, bar.y)) {
            c.set_symbol(" ").set_style(base);
        }
    }
    let (crumb, _) = split_crumb(wm, bar);
    if !crumb.is_empty() {
        buf.set_stringn(bar.x, bar.y, &crumb, usize::from(bar.width), base.fg(t.get(ColorRole::TextPrimary)));
    }
    let strip = layout_tabs(wm, bar);
    for tab in &strip.tabs {
        let style = if tab.active {
            Style::default().fg(t.get(ColorRole::AccentOn)).bg(t.get(ColorRole::Accent)).add_modifier(Modifier::BOLD)
        } else if tab.attention {
            Style::default().fg(t.get(ColorRole::Warning)).bg(t.get(ColorRole::Surface)).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(t.get(ColorRole::TextMuted)).bg(t.get(ColorRole::Surface))
        };
        buf.set_stringn(tab.x0, bar.y, &tab.label, usize::from(tab.x1 - tab.x0), style);
    }
    let marker = base.add_modifier(Modifier::BOLD);
    if let Some(x) = strip.prev {
        buf.set_stringn(x, bar.y, "<", 1, marker);
    }
    if let Some(x) = strip.next {
        buf.set_stringn(x, bar.y, ">", 1, marker);
    }
}
