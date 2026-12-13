//! Workspace pane frame top bar: an id chip on every pane, a status chip on the focused pane, then
//! the title, all fitted between the drag grip and the `[_][□][X]` controls.
//!
//! The id chip carries what `:` commands, RPC and MCP address a pane by: `#N` (pane id, which is
//! also the window id / `window_id` and the `yN` coordinate), the tmux `%M` pane when the window is
//! bridged, and the pane's agent-mail name when it has one. On a narrow pane the pieces drop in
//! reverse priority: title first, then the agent / process badge, then the `ACTIVE` word, then the
//! mail name, then the id, and the focus marker last. Layout is a pure function ([`plan`]) so tests can pin it without a buffer.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Span;

use crate::pane::PaneId;
use crate::ui::chrome::{OutlineStyle, traffic_light_colors};
use crate::ui::design::DesignTokens;
use crate::ui::glyphs::GlyphSet;
use crate::ui::theme::ThemePalette;

/// Word shown after the focus marker on the focused pane.
pub const ACTIVE_WORD: &str = "ACTIVE";
const LIGHTS: &str = "● ● ●";

/// What one pane's top bar wants to show.
#[derive(Clone, Debug, Default)]
pub struct TopBar<'a> {
    pub id: PaneId,
    /// tmux `%M` pane bound to this window, if any.
    pub tmux: Option<&'a str>,
    /// Agent-mail name (`AgentMailRegistry::name_for_pane`), if any.
    pub name: Option<&'a str>,
    /// Title text (may be empty when the title policy hides it).
    pub title: &'a str,
    pub active: bool,
    /// Modern looks: lead with the `● ● ●` lights.
    pub lights: bool,
    /// `false` hides the id and status chips (`:chrome title none`, `--minimal`).
    pub chips: bool,
    /// `<glyph> <label>` of the agent or foreground program, with its accent colour.
    pub badge: Option<(&'a str, Color)>,
    /// Restore state chip (`⏸ parked`, `⏳ #3 queued`, ...), drawn right-aligned on the top border.
    /// Clicking it launches the pane (`restore_chip_span` is shared with the hit test).
    pub restore: Option<&'a str>,
}

/// How the status chip is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    None,
    /// Marker only (`●`).
    Marker,
    /// Marker and word (`● ACTIVE`).
    Full,
}

/// Fitted top bar: which pieces are drawn, and the (possibly cut) title.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub lights: bool,
    pub id: bool,
    pub name: bool,
    pub badge: bool,
    pub status: Status,
    pub title: Option<String>,
}

fn w(s: &str) -> u16 {
    Span::raw(s).width() as u16
}

/// Id chip text: `#N`, `#N %M`, plus ` name` when `name` is set.
pub fn id_text(bar: &TopBar, with_name: bool) -> String {
    let mut s = format!("#{}", bar.id);
    if let Some(t) = bar.tmux {
        s.push(' ');
        s.push_str(t);
    }
    if with_name && let Some(n) = bar.name {
        s.push(' ');
        s.push_str(n);
    }
    s
}

fn status_text(status: Status, marker: &str) -> String {
    match status {
        Status::None => String::new(),
        Status::Marker => marker.to_string(),
        Status::Full => format!("{marker} {ACTIVE_WORD}"),
    }
}

/// Cuts `s` to at most `max` columns, ending in `…` when cut.
pub fn cut_to_width(s: &str, max: u16) -> String {
    if w(s) <= max {
        return s.to_string();
    }
    let mut out = String::new();
    let mut used = 0u16;
    for ch in s.chars() {
        let cw = Span::raw(ch.to_string()).width() as u16;
        if used + cw + 1 > max {
            break;
        }
        out.push(ch);
        used += cw;
    }
    out.push('…');
    out
}

impl Plan {
    fn segments(&self, bar: &TopBar, marker: &str) -> Vec<String> {
        let mut v = Vec::new();
        if self.lights {
            v.push(LIGHTS.to_string());
        }
        if self.id {
            v.push(id_text(bar, self.name));
        }
        if self.status != Status::None {
            v.push(status_text(self.status, marker));
        }
        if let (true, Some((t, _))) = (self.badge, bar.badge) {
            v.push(t.to_string());
        }
        if let Some(t) = &self.title {
            v.push(t.clone());
        }
        v
    }

    /// Columns used: each segment padded by one space each side, one border cell between segments.
    fn width(&self, bar: &TopBar, marker: &str) -> u16 {
        let segs = self.segments(bar, marker);
        let n = segs.len() as u16;
        segs.iter().map(|s| w(s) + 2).sum::<u16>() + n.saturating_sub(1)
    }
}

/// Fits the top bar into `avail` columns by priority: focus marker, id, mail name, `ACTIVE` word,
/// then as much of the title as fits (at least two columns, else none), then the modern lights.
pub fn plan(avail: u16, bar: &TopBar, marker: &str) -> Plan {
    let mut p = Plan { lights: false, id: false, name: false, badge: false, status: Status::None, title: None };
    let fits = |p: &Plan| p.width(bar, marker) <= avail;
    let try_step = |p: &mut Plan, f: &dyn Fn(&mut Plan)| {
        let mut next = p.clone();
        f(&mut next);
        if fits(&next) {
            *p = next;
        }
    };
    if bar.chips {
        if bar.active {
            try_step(&mut p, &|p| p.status = Status::Marker);
        }
        try_step(&mut p, &|p| p.id = true);
        if bar.name.is_some() && p.id {
            try_step(&mut p, &|p| p.name = true);
        }
        if p.status == Status::Marker {
            try_step(&mut p, &|p| p.status = Status::Full);
        }
    }
    if bar.badge.is_some() {
        try_step(&mut p, &|p| p.badge = true);
    }
    if !bar.title.is_empty() {
        let used = p.width(bar, marker);
        let sep = u16::from(used > 0);
        let room = avail.saturating_sub(used + sep + 2);
        if room >= 2 || w(bar.title) <= room {
            let t = cut_to_width(bar.title, room);
            if !t.is_empty() {
                p.title = Some(t);
            }
        }
    }
    // The lights are decoration: drawn only when nothing else had to give way for them.
    let uncut = p.title.as_deref().is_none_or(|t| t == bar.title);
    if bar.lights && uncut {
        try_step(&mut p, &|p| p.lights = true);
    }
    p
}

/// Outline for a workspace pane frame. The focused pane (`emphasize`) gets a heavy line where the
/// configured outline is a light one: the default `Double` stays double on Legacy (inactive panes
/// fall back to single in `chrome`) and becomes `Thick` on modern looks (inactive: rounded);
/// `Solid` and `Rounded` become `Thick`. Other explicit outlines are kept.
pub fn focus_outline(outline: OutlineStyle, emphasize: bool, modern: bool) -> OutlineStyle {
    if !emphasize {
        return outline;
    }
    match outline {
        OutlineStyle::Double if modern => OutlineStyle::Thick,
        OutlineStyle::Solid | OutlineStyle::Rounded => OutlineStyle::Thick,
        other => other,
    }
}

/// Exclusive right column the top bar content may reach: one border cell before the controls
/// (drawn when the frame is at least 24 wide, see `chrome`) or before the top-right corner.
pub fn content_limit(outer: Rect, glyphs: &GlyphSet) -> u16 {
    let right_edge = outer.x + outer.width;
    if outer.width >= 24 {
        let ctrl_w = w(glyphs.minimize_badge) + w(glyphs.zoom_badge) + w(glyphs.close_badge);
        right_edge.saturating_sub(ctrl_w + 2).saturating_sub(1)
    } else {
        right_edge.saturating_sub(2)
    }
}

/// Columns `[start, end)` of the restore chip on the top border of `outer`: right-aligned, ending at
/// the content limit. `None` when the frame is too narrow to keep the id chip beside it.
pub fn restore_chip_span(outer: Rect, label: &str, glyphs: &GlyphSet) -> Option<(u16, u16)> {
    const KEEP_LEFT: u16 = 12;
    let end = content_limit(outer, glyphs);
    let width = w(label) + 2;
    let start = end.checked_sub(width)?;
    (start >= outer.x + 2 + KEEP_LEFT).then_some((start, end))
}

/// Paints the top bar of a pane frame already drawn by `chrome::render_pane_frame_base`.
/// Returns the first column after the painted content (for the coordinate badge).
pub fn render_top_bar(outer: Rect, bar: &TopBar, palette: &ThemePalette, glyphs: &GlyphSet, buf: &mut Buffer) -> u16 {
    let start = outer.x + 2;
    if outer.width < 4 || outer.height < 3 {
        return start;
    }
    let mut limit = content_limit(outer, glyphs);
    let chip = bar.restore.and_then(|l| restore_chip_span(outer, l, glyphs).map(|span| (l, span)));
    if let Some((_, (cs, _))) = chip {
        limit = cs.saturating_sub(1);
    }
    let avail = limit.saturating_sub(start);
    let marker = glyphs.status_ready_icon;
    let p = plan(avail, bar, marker);
    let bg = palette.window_frame_bg;
    let accent = DesignTokens::from_palette(palette).accent;
    let title_style = {
        let s = Style::default().fg(palette.title_fg).bg(bg);
        if bar.active { s.add_modifier(Modifier::BOLD) } else { s }
    };
    let id_style = if bar.active {
        Style::default().fg(palette.active_border_fg).bg(bg).add_modifier(Modifier::BOLD | Modifier::REVERSED)
    } else {
        Style::default().fg(palette.title_fg).bg(bg).add_modifier(Modifier::BOLD)
    };
    let status_style = Style::default().fg(accent).bg(bg).add_modifier(Modifier::BOLD);

    fn put(buf: &mut Buffer, x: &mut u16, y: u16, limit: u16, text: &str, style: Style) {
        let padded = format!(" {text} ");
        buf.set_stringn(*x, y, &padded, usize::from(limit.saturating_sub(*x)), style);
        *x += w(&padded) + 1;
    }
    let (y, mut x) = (outer.y, start);
    if p.lights {
        let x0 = x;
        put(buf, &mut x, y, limit, LIGHTS, title_style);
        for (i, c) in traffic_light_colors(bar.active, palette).into_iter().enumerate() {
            if let Some(cell) = buf.cell_mut((x0 + 1 + 2 * i as u16, y)) {
                cell.set_fg(c);
            }
        }
    }
    if p.id {
        put(buf, &mut x, y, limit, &id_text(bar, p.name), id_style);
    }
    if p.status != Status::None {
        put(buf, &mut x, y, limit, &status_text(p.status, marker), status_style);
    }
    if let (true, Some((t, color))) = (p.badge, bar.badge) {
        put(buf, &mut x, y, limit, t, Style::default().fg(color).bg(bg).add_modifier(Modifier::BOLD));
    }
    if let Some(t) = &p.title {
        put(buf, &mut x, y, limit, t, title_style);
    }
    if let Some((label, (cs, ce))) = chip {
        let style = Style::default().fg(accent).bg(bg).add_modifier(Modifier::BOLD | Modifier::REVERSED);
        buf.set_stringn(cs, y, format!(" {label} "), usize::from(ce - cs), style);
    }
    x.saturating_sub(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar<'a>(active: bool, name: Option<&'a str>, title: &'a str) -> TopBar<'a> {
        TopBar { id: 2, tmux: None, name, title, active, lights: false, chips: true, badge: None, restore: None }
    }

    #[test]
    fn wide_bar_shows_everything() {
        let b = bar(true, Some("claude-2"), "zsh (Z:2/2)");
        let p = plan(80, &b, "●");
        assert!(p.id && p.name);
        assert_eq!(p.status, Status::Full);
        assert_eq!(p.title.as_deref(), Some("zsh (Z:2/2)"));
    }

    #[test]
    fn narrow_bar_drops_title_then_word_then_name_keeping_marker_and_id() {
        let b = bar(true, Some("claude-2"), "a very long title that will not fit");
        // " #2 claude-2 " (13) + 1 + " ● ACTIVE " (10) = 24, no room for a title.
        let p = plan(24, &b, "●");
        assert!(p.id && p.name);
        assert_eq!(p.status, Status::Full);
        assert_eq!(p.title, None);
        let p = plan(20, &b, "●");
        assert!(p.id && p.name);
        assert_eq!(p.status, Status::Marker);
        let p = plan(10, &b, "●");
        assert!(p.id && !p.name);
        assert_eq!(p.status, Status::Marker);
        let p = plan(3, &b, "●");
        assert!(!p.id);
        assert_eq!(p.status, Status::Marker);
    }

    #[test]
    fn badge_sits_between_status_and_title_and_yields_before_the_id() {
        let mut b = bar(true, Some("claude-2"), "title");
        b.badge = Some(("✺ claude", Color::Red));
        let p = plan(60, &b, "●");
        assert!(p.badge && p.id && p.name);
        assert_eq!(p.segments(&b, "●"), vec!["#2 claude-2", "● ACTIVE", "✺ claude", "title"]);
        // Narrow: the title goes first, the id stays; the badge only appears when it fits.
        assert!(!plan(30, &b, "●").badge && plan(38, &b, "●").badge);
        assert!(plan(30, &b, "●").id);
        let p = plan(8, &b, "●");
        assert!(!p.badge && p.id);
    }

    #[test]
    fn title_is_cut_with_ellipsis_after_ids() {
        let b = bar(false, None, "abcdefghijklmnop");
        // " #2 " (4) + 1 + " " + title + " " => title room 10.
        let p = plan(17, &b, "●");
        assert!(p.id);
        assert_eq!(p.title.as_deref(), Some("abcdefghi…"));
    }

    #[test]
    fn chips_off_shows_only_title() {
        let mut b = bar(true, Some("x"), "t");
        b.chips = false;
        let p = plan(40, &b, "●");
        assert!(!p.id && p.status == Status::None);
        assert_eq!(p.title.as_deref(), Some("t"));
    }

    #[test]
    fn focus_outline_is_heavy_on_the_focused_pane_only() {
        assert_eq!(focus_outline(OutlineStyle::Double, true, true), OutlineStyle::Thick);
        assert_eq!(focus_outline(OutlineStyle::Double, true, false), OutlineStyle::Double);
        assert_eq!(focus_outline(OutlineStyle::Rounded, true, true), OutlineStyle::Thick);
        assert_eq!(focus_outline(OutlineStyle::Double, false, true), OutlineStyle::Double);
        assert_eq!(focus_outline(OutlineStyle::Dashed, true, true), OutlineStyle::Dashed);
    }

    #[test]
    fn id_text_includes_tmux_and_name() {
        let b = TopBar { id: 3, tmux: Some("%7"), name: Some("shell-3"), ..Default::default() };
        assert_eq!(id_text(&b, true), "#3 %7 shell-3");
        assert_eq!(id_text(&b, false), "#3 %7");
    }
}
