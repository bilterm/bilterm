//! `Rules` and `History` tabs, the tab strip and the `Auto:` badge of the Director console (Spec 4).
//!
//! Rendering and hit-testing share [`tab_cells`], so a click lands on exactly what is drawn.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};

use crate::config::director_auto::AutoApproveMode;
use crate::ui::theme::ThemePalette;
use crate::wm::WindowManager;
use crate::wm::director::DirectorTab;

/// `(tab, label)` in display order; the strip sits right-aligned in the console title row.
const TABS: [(DirectorTab, &str); 3] = [
    (DirectorTab::Queue, " Queue "),
    (DirectorTab::Rules, " Rules "),
    (DirectorTab::History, " History "),
];

/// Header counter badge for the console title (`Auto: N [mode]`, `AUTO:PAUSED (N)`, `Auto: OFF`).
pub fn auto_status_badge(mode: AutoApproveMode, paused: bool, auto_count: u64) -> String {
    if paused {
        return format!("AUTO:PAUSED ({auto_count})");
    }
    match mode {
        AutoApproveMode::Off => "Auto: OFF".to_string(),
        m => format!("Auto: {auto_count} [{}]", m.as_str()),
    }
}

fn put(buf: &mut Buffer, x: u16, y: u16, max_w: u16, text: &str, style: Style) {
    if max_w > 0 {
        buf.set_stringn(x, y, text, usize::from(max_w), style);
    }
}

/// Screen cells `(tab, x, width)` of the tab strip for a console whose outer frame is `outer`.
pub fn tab_cells(outer: Rect) -> Vec<(DirectorTab, u16, u16)> {
    let total: u16 = TABS.iter().map(|(_, l)| l.chars().count() as u16).sum::<u16>() + TABS.len() as u16 - 1;
    let mut x = outer.right().saturating_sub(total + 2).max(outer.x + 1);
    let mut cells = Vec::with_capacity(TABS.len());
    for (tab, label) in TABS {
        let w = label.chars().count() as u16;
        cells.push((tab, x, w));
        x += w + 1;
    }
    cells
}

/// Body rect of the Rules/History tabs: the console's inner area minus the footer row.
pub fn tab_body_rect(outer: Rect) -> Rect {
    let inner = Rect::new(outer.x + 1, outer.y + 1, outer.width.saturating_sub(2), outer.height.saturating_sub(2));
    Rect::new(inner.x, inner.y, inner.width, inner.height.saturating_sub(1))
}

/// The tab under a mouse position on the console title row, if any.
pub fn tab_at(outer: Rect, column: u16, row: u16) -> Option<DirectorTab> {
    if row != outer.y {
        return None;
    }
    tab_cells(outer)
        .into_iter()
        .find(|(_, x, w)| column >= *x && column < x + w)
        .map(|(t, _, _)| t)
}

/// Draws the tab strip over the title row (active tab highlighted).
pub fn render_tab_strip(buf: &mut Buffer, outer: Rect, active: DirectorTab, base: Style, hi: Style) {
    for (tab, x, w) in tab_cells(outer) {
        let label = TABS.iter().find(|(t, _)| *t == tab).map_or("", |(_, l)| *l);
        put(buf, x, outer.y, w, label, if tab == active { hi } else { base });
    }
}

fn head_style(palette: &ThemePalette) -> Style {
    Style::default().fg(palette.active_border_fg).add_modifier(Modifier::BOLD)
}

/// Rows of the Rules tab (candidate + approved rules) with the selection highlighted.
pub fn render_rules_tab(wm: &WindowManager, area: Rect, palette: &ThemePalette, buf: &mut Buffer) {
    if area.height == 0 {
        return;
    }
    put(buf, area.x, area.y, area.width, " RULES  p approve(allow)  x reject  j/k select  Q queue  H history", head_style(palette));
    let rules = wm.director().all_rules();
    if rules.is_empty() {
        put(buf, area.x, area.y + 1, area.width, "  No candidate or approved rules yet.", Style::default());
        return;
    }
    let rows = usize::from(area.height.saturating_sub(1));
    let selected = wm.director().learning().rules_selected.min(rules.len() - 1);
    let offset = (selected + 1).saturating_sub(rows);
    for (i, r) in rules.iter().enumerate().skip(offset).take(rows) {
        let tag = if r.approved { "[PIN] " } else { "[CAND]" };
        let line = format!(
            "{tag} {} {} {} ({} hits, {} deny) -> {}",
            r.id,
            r.tool_id,
            r.blocker_kind,
            r.hits,
            r.denials,
            r.action
        );
        let style = if i == selected {
            Style::default().fg(Color::Black).bg(palette.active_border_fg).add_modifier(Modifier::BOLD)
        } else {
            Style::default()
        };
        put(buf, area.x, area.y + 1 + (i - offset) as u16, area.width, &line, style);
    }
}

/// Index of the rule under a click at `row` (area-relative to the Rules tab body), if any.
pub fn rule_index_at(wm: &WindowManager, area: Rect, row: u16) -> Option<usize> {
    let rows = usize::from(area.height.saturating_sub(1));
    let count = wm.director().all_rules().len();
    if count == 0 || row <= area.y || row >= area.y + area.height {
        return None;
    }
    let selected = wm.director().learning().rules_selected.min(count - 1);
    let offset = (selected + 1).saturating_sub(rows);
    let idx = offset + usize::from(row - area.y - 1);
    (idx < count).then_some(idx)
}

/// Recent `decisions.jsonl` entries (newest first); `f` toggles the auto-only filter.
pub fn render_history_tab(wm: &WindowManager, area: Rect, palette: &ThemePalette, buf: &mut Buffer) {
    if area.height == 0 {
        return;
    }
    let auto_only = wm.director().learning().history_auto_only;
    let label = if auto_only { "AUTO ONLY" } else { "ALL" };
    put(
        buf,
        area.x,
        area.y,
        area.width,
        &format!(" HISTORY [{label}]  f toggle auto filter  Q queue  R rules"),
        head_style(palette),
    );
    let rows = usize::from(area.height.saturating_sub(1)).max(1);
    let events = wm.director().recent_history(auto_only, rows);
    if events.is_empty() {
        put(buf, area.x, area.y + 1, area.width, "  No recorded decisions.", Style::default());
        return;
    }
    for (i, ev) in events.iter().rev().take(rows).enumerate() {
        let line = format!(
            "  [{}] {} {} {} -> {}",
            ev.source,
            ev.tool_id.as_deref().unwrap_or("unknown"),
            ev.session,
            ev.blocker_kind,
            ev.final_action
        );
        put(buf, area.x, area.y + 1 + i as u16, area.width, &line, Style::default());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(buf: &Buffer, area: Rect) -> String {
        (0..area.height)
            .map(|y| (0..area.width).map(|x| buf[(x, y)].symbol()).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn auto_badge_reflects_mode_pause_and_count() {
        assert_eq!(auto_status_badge(AutoApproveMode::Off, false, 0), "Auto: OFF");
        assert_eq!(auto_status_badge(AutoApproveMode::Allowlist, false, 3), "Auto: 3 [allowlist]");
        assert_eq!(auto_status_badge(AutoApproveMode::RuleMatch, true, 7), "AUTO:PAUSED (7)");
    }

    #[test]
    fn rules_and_history_views_render_empty_states_cleanly() {
        let mut wm = WindowManager::new_headless(24, 80);
        let area = Rect::new(0, 0, 76, 14);
        let mut buf = Buffer::empty(area);
        render_rules_tab(&wm, area, &ThemePalette::default(), &mut buf);
        assert!(text(&buf, area).contains("RULES"));
        assert!(text(&buf, area).contains("No candidate"));

        wm.director_mut().learning_mut().history_auto_only = true;
        let mut buf2 = Buffer::empty(area);
        render_history_tab(&wm, area, &ThemePalette::default(), &mut buf2);
        assert!(text(&buf2, area).contains("AUTO ONLY"));
    }

    #[test]
    fn tab_strip_hit_test_matches_drawn_cells() {
        let outer = Rect::new(2, 1, 100, 20);
        for (tab, x, w) in tab_cells(outer) {
            assert_eq!(tab_at(outer, x, outer.y), Some(tab));
            assert_eq!(tab_at(outer, x + w - 1, outer.y), Some(tab));
            assert_eq!(tab_at(outer, x, outer.y + 1), None);
        }
        assert_eq!(tab_at(outer, outer.x, outer.y), None);
    }
}
