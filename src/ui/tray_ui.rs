//! TUI renderer of the minimize tray strip (`TR1`). Draws only from [`TrayLayout`]; never
//! computes its own rect. Titles are sanitised by the layout; the leading agent / program badge
//! glyph is one cell wide (ASCII under the ASCII and CP437 glyph packs).

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

use crate::config::BiltermConfig;
use crate::ui::drawer::highlight::{RowMark, mark_style};
use crate::ui::glyphs::GlyphSet;
use crate::ui::theme::ThemePalette;
use crate::wm::WindowManager;
use crate::wm::tray::TrayMenuEntry;

/// Layout of the open tray right-click menu: outer rect and clickable entry rows.
pub type TrayMenuLayout = (Rect, Vec<(usize, TrayMenuEntry, Rect)>);

/// Placed right above the tray chip/anchor when [`TrayState::menu`] is open (`TR2`).
pub fn tray_menu_layout(wm: &WindowManager, area: Rect) -> Option<TrayMenuLayout> {
    let menu = wm.tray().menu?;
    let ws = wm.shell_layout(area).workspace;
    let strip = wm.tray_strip_rect(ws)?;
    let longest = TrayMenuEntry::ALL.iter().map(|e| e.label().len()).max().unwrap_or(0) as u16;
    let w = (longest + 3).min(area.width);
    let h = (TrayMenuEntry::ALL.len() as u16 + 1).min(area.height);
    if w < 6 || h < 2 {
        return None;
    }
    let ax = menu.anchor.map(|(x, _)| x).unwrap_or(strip.x);
    let x = ax.clamp(area.x, area.x + area.width - w);
    let y = if strip.y >= area.y + h {
        strip.y - h
    } else {
        (strip.y + 1).min(area.y + area.height - h)
    };
    let rect = Rect::new(x, y, w, h);
    let rows = TrayMenuEntry::ALL
        .iter()
        .take(usize::from(h - 1))
        .enumerate()
        .map(|(i, &e)| (i, e, Rect::new(x, y + 1 + i as u16, w, 1)))
        .collect();
    Some((rect, rows))
}

fn put(buf: &mut Buffer, bounds: Rect, x: u16, text: &str, style: Style) {
    for (cx, ch) in (x..).zip(text.chars()) {
        if cx >= bounds.x + bounds.width {
            break;
        }
        if let Some(cell) = buf.cell_mut((cx, bounds.y)) {
            cell.set_symbol(ch.encode_utf8(&mut [0; 4]));
            cell.set_style(style);
        }
    }
}

/// Draws the strip for the real workspace area `ws` (nothing when no strip is shown).
pub fn render_tray(wm: &WindowManager, ws: Rect, cfg: &BiltermConfig, palette: &ThemePalette, _glyphs: &GlyphSet, buf: &mut Buffer) {
    let Some(layout) = wm.tray_layout(ws) else { return };
    let base = Style::default().fg(palette.title_fg).bg(palette.window_frame_bg);
    for x in layout.strip.x..layout.strip.x + layout.strip.width {
        if let Some(cell) = buf.cell_mut((x, layout.strip.y)) {
            cell.set_symbol(" ");
            cell.set_style(base);
        }
    }
    let focused = wm.tray().focused;
    let label_style = if focused {
        base.fg(palette.active_border_fg).add_modifier(Modifier::BOLD | Modifier::REVERSED)
    } else {
        base.fg(palette.active_border_fg).add_modifier(Modifier::BOLD)
    };
    put(buf, layout.strip, layout.label.x, "TRAY", label_style);
    let modern = cfg.is_modern() || palette.is_modern_look();
    let cursor = wm.tray().cursor;
    for chip in &layout.chips {
        let mark = if focused && chip.item == cursor { RowMark::Selected } else { RowMark::Plain };
        let style = mark_style(base, palette, modern, mark);
        let bounds = Rect::new(chip.rect.x, chip.rect.y, chip.rect.width, 1);
        put(buf, bounds, chip.rect.x, &chip.text, style);
    }
    let marker = base.fg(palette.active_border_fg).add_modifier(Modifier::BOLD);
    if let Some(l) = layout.left {
        put(buf, layout.strip, l.x, "<", marker);
    }
    if let Some(r) = layout.right {
        put(buf, layout.strip, r.x, ">", marker);
    }
    if let Some((mrect, rows)) = tray_menu_layout(wm, ws) {
        let menu_style = Style::default().fg(palette.window_frame_bg).bg(palette.title_fg);
        crate::ui::occlusion::occlude_rect(buf, mrect);
        for ry in mrect.y..mrect.y + mrect.height {
            for rx in mrect.x..mrect.x + mrect.width {
                if let Some(c) = buf.cell_mut((rx, ry)) {
                    c.set_symbol(" ");
                    c.set_style(menu_style);
                }
            }
        }
        let item_n = wm.tray().menu.map(|m| m.item + 1).unwrap_or(1);
        put(buf, mrect, mrect.x, &format!(" TRAY #{item_n}"), menu_style.add_modifier(Modifier::BOLD));
        for (_, entry, er) in rows {
            put(buf, er, er.x, &format!(" {}", entry.label()), menu_style);
        }
    }
}
