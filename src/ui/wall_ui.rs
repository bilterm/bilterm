//! The Wall window and its pop-up notice (`docs/plans/wall.md`).

use std::time::{SystemTime, UNIX_EPOCH};

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use unicode_width::UnicodeWidthChar;

use crate::config::BiltermConfig;
use crate::ui::chrome::{render_borland_frame_styled, render_drop_shadow_styled};
use crate::ui::design::DesignTokens;
use crate::ui::glyphs::GlyphSet;
use crate::ui::occlusion::occlude_rect;
use crate::ui::theme::ThemePalette;
use crate::ui::visual_style::{apply_frosted_glass_surface, render_liquid_ambient_halo};
use crate::wm::WindowManager;
use crate::wm::wall::layout::{WallChip, WallLayout, notice_buttons};
use crate::wm::wall::{WallFocus, WallMessage, preview};

fn put(buf: &mut Buffer, clip: Rect, x: u16, y: u16, text: &str, style: Style) {
    let clip = clip.intersection(buf.area);
    if y < clip.y || y >= clip.bottom() {
        return;
    }
    let mut at = x;
    for ch in text.chars() {
        let w = ch.width().unwrap_or(0) as u16;
        // Control characters have no width and never reach the screen.
        if w == 0 {
            continue;
        }
        if at < clip.x || at.saturating_add(w) > clip.right() {
            break;
        }
        if let Some(cell) = buf.cell_mut((at, y)) {
            cell.set_symbol(ch.encode_utf8(&mut [0; 4]));
            cell.set_style(style);
        }
        at += w;
    }
}

fn fill(buf: &mut Buffer, r: Rect, style: Style) {
    let r = r.intersection(buf.area);
    for y in r.y..r.bottom() {
        for x in r.x..r.right() {
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.set_symbol(" ");
                cell.set_style(style);
            }
        }
    }
}

/// `text` broken into lines of at most `width` columns.
fn wrapped(text: &str, width: u16) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let (mut cur, mut col) = (String::new(), 0);
        for c in line.chars() {
            let w = c.width().unwrap_or(0);
            if col + w > usize::from(width.max(2)) {
                out.push(std::mem::take(&mut cur));
                col = 0;
            }
            cur.push(c);
            col += w;
        }
        out.push(cur);
    }
    out
}

fn age(ts_ms: u64) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    let s = now.saturating_sub(ts_ms) / 1000;
    match s {
        0..60 => "now".to_string(),
        60..3600 => format!("{}m", s / 60),
        3600..86400 => format!("{}h", s / 3600),
        _ => format!("{}d", s / 86400),
    }
}

struct Look {
    bg: Style,
    muted: Style,
    accent: Style,
    selected: Style,
    raised: Style,
}

fn look(palette: &ThemePalette) -> Look {
    let t = DesignTokens::from_palette(palette);
    let bg = Style::default().fg(t.text_primary).bg(palette.window_frame_bg);
    Look {
        bg,
        muted: bg.fg(t.text_muted),
        accent: bg.fg(t.accent).add_modifier(Modifier::BOLD),
        selected: Style::default().fg(Color::Black).bg(t.accent).add_modifier(Modifier::BOLD),
        raised: Style::default().fg(t.text_primary).bg(t.surface_raised),
    }
}

fn surface(cfg: &BiltermConfig, palette: &ThemePalette, ws: Rect, rect: Rect, buf: &mut Buffer) {
    if cfg.liquid_glass {
        render_liquid_ambient_halo(buf, rect, ws, palette);
    } else if cfg.drop_shadows {
        render_drop_shadow_styled(buf, rect, ws, cfg.shadow_style, palette);
    }
    occlude_rect(buf, rect);
    fill(buf, rect, look(palette).bg);
    if cfg.is_glass() {
        apply_frosted_glass_surface(buf, rect, palette.window_frame_bg, palette);
    }
}

fn row_text(m: &WallMessage) -> String {
    format!("#{:<3} {:>3} {:<10} [{}] {}", m.id, age(m.ts_ms), preview(&m.sender, 10), m.summary(), preview(&m.text, 200))
}

fn render_input(wm: &WindowManager, l: &WallLayout, look: &Look, buf: &mut Buffer) {
    let state = wm.wall_window();
    let typing = state.focused && state.focus == WallFocus::Input;
    let style = if typing { look.raised } else { look.bg };
    fill(buf, l.input, style);
    if state.input.is_empty() {
        let hint = " Message to send (Enter sends, Alt+Enter new line)";
        put(buf, l.input, l.input.x, l.input.y, hint, style.fg(look.muted.fg.unwrap_or(Color::Gray)));
    }
    let (lines, (line, col)) = wm.wall_input_wrap(l.input.width.saturating_sub(1));
    let rows = usize::from(l.input.height.max(1));
    let first = line.saturating_sub(rows - 1);
    for (dy, (a, b)) in lines.iter().skip(first).take(rows).enumerate() {
        if !state.input.is_empty() {
            put(buf, l.input, l.input.x + 1, l.input.y + dy as u16, &state.input[*a..*b], style);
        }
    }
    if typing {
        let at = (l.input.x + 1 + col as u16, l.input.y + (line - first) as u16);
        if l.input.contains(at.into())
            && let Some(cell) = buf.cell_mut(at)
        {
            cell.set_style(style.add_modifier(Modifier::REVERSED));
        }
    }
}

fn render_details(wm: &WindowManager, area: Rect, look: &Look, buf: &mut Buffer) {
    let Some(m) = wm.wall_selected() else { return };
    let rule = format!("─ #{} from {} to {} ", m.id, m.sender, m.scope.label());
    let dashes = usize::from(area.width).saturating_sub(rule.chars().count());
    put(buf, area, area.x, area.y, &format!("{rule}{}", "─".repeat(dashes)), look.muted);
    let mut lines: Vec<(String, Style)> =
        wrapped(&m.text, area.width.saturating_sub(2)).into_iter().map(|t| (t, look.bg)).collect();
    for d in &m.deliveries {
        let agent = d.agent.as_deref().map(|a| format!(" ({a})")).unwrap_or_default();
        lines.push((format!("{}/#{} {}{agent}: {}", d.session, d.pane, d.name, d.state.text()), look.muted));
    }
    let rows = usize::from(area.height.saturating_sub(1));
    let first = wm.wall_window().detail_scroll.min(lines.len().saturating_sub(rows));
    for (dy, (text, style)) in lines.iter().skip(first).take(rows).enumerate() {
        put(buf, area, area.x + 1, area.y + 1 + dy as u16, text, *style);
    }
}

/// The Wall window, when open.
pub fn render_wall_window(
    wm: &WindowManager,
    workspace_area: Rect,
    cfg: &BiltermConfig,
    palette: &ThemePalette,
    glyphs: &GlyphSet,
    buf: &mut Buffer,
) {
    let (Some(outer), Some(l)) = (wm.wall_window_rect(workspace_area), wm.wall_layout(workspace_area)) else {
        return;
    };
    let rect = outer.intersection(buf.area);
    if rect.width < 20 || rect.height < 8 {
        return;
    }
    let look = look(palette);
    surface(cfg, palette, workspace_area, rect, buf);
    let state = wm.wall_window();
    let title = if state.docked { " WALL [docked] " } else { " WALL " };
    render_borland_frame_styled(rect, title, state.focused, cfg.window_outline, palette, glyphs, buf);
    if rect.width >= 32 {
        let badge = look.bg.fg(palette.controls_fg.unwrap_or(palette.title_fg)).add_modifier(Modifier::BOLD);
        let pin = if state.pinned { "[•]" } else { "[o]" };
        for (from_right, glyph) in [(12, pin), (8, "[□]"), (4, "[×]")] {
            put(buf, rect, rect.right() - from_right, rect.y, glyph, badge);
        }
    }

    for (scope, r) in &l.scopes {
        let style = if *scope == state.scope { look.selected } else { look.muted };
        put(buf, *r, r.x, r.y, &format!("[{}]", scope.label()), style);
    }
    let (agents, terminals) = state.recipients;
    let count = format!("-> {agents} agent(s), {terminals} other(s)");
    let after = l.scopes.last().map_or(l.inner.x, |(_, r)| r.right() + 2);
    let at = after.max(l.inner.right().saturating_sub(count.len() as u16));
    put(buf, l.inner, at, l.inner.y, &count, look.accent);

    render_input(wm, &l, &look, buf);

    let shown = wm.wall_shown();
    let searching = state.focused && state.focus == WallFocus::Search;
    let cursor = if searching { "█" } else { "" };
    let header = format!("─ History ({}) / {}{cursor} ", shown.len(), state.search);
    let dashes = usize::from(l.search.width).saturating_sub(header.chars().count());
    let style = if searching { look.accent } else { look.muted };
    put(buf, l.search, l.search.x, l.search.y, &format!("{header}{}", "─".repeat(dashes)), style);

    if shown.is_empty() {
        let empty = if state.search.is_empty() { " (nothing sent yet)" } else { " (no match)" };
        put(buf, l.list, l.list.x, l.list.y, empty, look.muted);
    }
    for (dy, (i, m)) in shown.iter().enumerate().skip(state.scroll).take(usize::from(l.list.height)).enumerate() {
        let y = l.list.y + dy as u16;
        let selected = i == state.selected;
        let style = match (selected, state.focused && state.focus == WallFocus::List) {
            (true, true) => look.selected,
            (true, false) => look.raised,
            _ => look.bg,
        };
        fill(buf, Rect::new(l.list.x, y, l.list.width, 1).intersection(l.list), style);
        let mark = if selected { "▶" } else { " " };
        put(buf, l.list, l.list.x, y, &format!("{mark}{}", row_text(m)), style);
    }
    if let Some(area) = l.details {
        render_details(wm, area, &look, buf);
    }

    if let Some(id) = state.confirm {
        let scope = shown.iter().find(|m| m.id == id).map_or("", |m| m.scope.label());
        let max_w = l.chips.first().map_or(l.footer.width, |(_, r)| r.x.saturating_sub(l.footer.x + 1));
        let clip = Rect::new(l.footer.x, l.footer.y, max_w, 1).intersection(l.inner);
        put(buf, clip, l.footer.x, l.footer.y, &format!("Send #{id} again to {scope}?"), look.accent);
    }
    for (chip, r) in &l.chips {
        let style = if matches!(chip, WallChip::Yes | WallChip::No) { look.selected } else { look.accent };
        put(buf, *r, r.x, r.y, chip.label(), style);
    }
    let problem = state.error.as_deref().or(wm.wall_warning());
    if let Some(problem) = problem {
        put(buf, rect, rect.x + 2, rect.bottom() - 1, &format!(" {problem} "), look.accent);
    }
}

/// The pop-up announcing a message that arrived; it never takes the keyboard.
pub fn render_wall_notice(
    wm: &WindowManager,
    workspace_area: Rect,
    cfg: &BiltermConfig,
    palette: &ThemePalette,
    glyphs: &GlyphSet,
    buf: &mut Buffer,
) {
    let (Some(area), Some(m)) = (wm.wall_notice_rect(workspace_area), wm.wall_notice()) else { return };
    let rect = area.intersection(buf.area);
    if rect.width < 24 || rect.height < 4 {
        return;
    }
    let look = look(palette);
    surface(cfg, palette, workspace_area, rect, buf);
    let title = format!(" WALL from {} ", preview(&m.sender, 24));
    render_borland_frame_styled(rect, &title, false, cfg.window_outline, palette, glyphs, buf);
    let inner = Rect::new(rect.x + 1, rect.y + 1, rect.width - 2, rect.height - 2);
    put(buf, inner, inner.x + 1, inner.y, &preview(&m.text, 200), look.bg);
    if inner.height >= 3 {
        put(buf, inner, inner.x + 1, inner.y + 1, &m.summary(), look.muted);
    }
    let (dismiss, open) = notice_buttons(area);
    put(buf, dismiss, dismiss.x, dismiss.y, "[Dismiss]", look.selected);
    put(buf, open, open.x, open.y, "[Open wall]", look.accent);
}
