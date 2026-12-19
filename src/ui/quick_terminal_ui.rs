//! Quick-terminal overlay rendering and title-bar size chips (`QT1`).

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::widgets::Widget;

use super::chrome::{render_borland_frame_styled, render_drop_shadow_styled};
use super::occlusion::occlude_rect;
use super::theme::ThemePalette;
use super::{CompositePaneWidget, visual_style};
use crate::config::BiltermConfig;
use crate::ui::glyphs::GlyphSet;
use crate::wm::quick_terminal::{QuickOp, QuickPreset};
use crate::wm::{WindowManager, inset_window_frame};

/// Narrowest quick terminal (outer width) that shows the chips next to the title and badges.
const CHIPS_MIN_WIDTH: u16 = 96;

/// Total width of the minimize/zoom/close badges the frame draws on the title row.
pub fn badge_cols(glyphs: &GlyphSet) -> u16 {
    [glyphs.minimize_badge, glyphs.zoom_badge, glyphs.close_badge]
        .iter()
        .map(|b| b.chars().count() as u16)
        .sum()
}

/// Chip cells on the title row: `(x, label, op)`, left to right, ending left of the frame badges.
/// Empty when the frame is too narrow. Shared by the renderer and the mouse hit test.
pub fn chip_layout(outer: Rect, badges: u16) -> Vec<(u16, &'static str, QuickOp)> {
    if outer.width < CHIPS_MIN_WIDTH {
        return Vec::new();
    }
    let mut chips: Vec<(&'static str, QuickOp)> = [
        QuickPreset::Drop, QuickPreset::Full, QuickPreset::HalfTop, QuickPreset::HalfRight,
        QuickPreset::Tl, QuickPreset::Tr, QuickPreset::Bl, QuickPreset::Br, QuickPreset::Float,
    ]
    .into_iter()
    .map(|p| (p.chip(), QuickOp::Size(p)))
    .collect();
    chips.push(("[cd]", QuickOp::Picker));
    chips.push(("[_]", QuickOp::Minimize));
    chips.push(("[x]", QuickOp::Hide));
    let total: u16 = chips.iter().map(|(l, _)| l.chars().count() as u16).sum();
    let end = (outer.x + outer.width).saturating_sub(badges + 3);
    let mut x = end.saturating_sub(total);
    chips
        .into_iter()
        .map(|(label, op)| {
            let at = x;
            x += label.chars().count() as u16;
            (at, label, op)
        })
        .collect()
}

/// Op for a click at `(col, row)` on the quick terminal's title row, if it lands on a chip.
pub fn chip_hit(outer: Rect, badges: u16, col: u16, row: u16) -> Option<QuickOp> {
    if row != outer.y {
        return None;
    }
    chip_layout(outer, badges)
        .into_iter()
        .find(|(x, label, _)| col >= *x && col < *x + label.chars().count() as u16)
        .map(|(_, _, op)| op)
}

/// Draws the quick terminal overlay (shadow, frame, chips, shell) above the workspace.
pub(super) fn render_quick_terminal(
    wm: &WindowManager,
    workspace_area: Rect,
    cfg: &BiltermConfig,
    palette: &ThemePalette,
    glyphs: &GlyphSet,
    gui_badge: bool,
    buf: &mut Buffer,
) {
    let qt = wm.quick_terminal();
    let qt_outer = qt.overlay_rect(workspace_area);
    if cfg.liquid_glass {
        visual_style::render_liquid_ambient_halo(buf, qt_outer, workspace_area, palette);
    } else if cfg.drop_shadows && !cfg.is_modern() {
        render_drop_shadow_styled(buf, qt_outer, workspace_area, cfg.shadow_style, palette);
    }
    occlude_rect(buf, qt_outer);
    if cfg.is_glass() {
        visual_style::apply_frosted_glass_surface(buf, qt_outer, palette.window_frame_bg, palette);
    }
    let qt_title = if cfg.is_modern() {
        "● ● ●  Quick Terminal · ~ · Alt+`"
    } else {
        "[Q] QUAKE QUICK TERM [~] (Alt+` to hide)"
    };
    render_borland_frame_styled(qt_outer, qt_title, true, cfg.window_outline, palette, glyphs, buf);
    for (x, label, op) in chip_layout(qt_outer, badge_cols(glyphs)) {
        let active = matches!(&op, QuickOp::Size(p) if *p == qt.preset)
            || (qt.preset == QuickPreset::HalfBottom && label == "[=]")
            || (qt.preset == QuickPreset::HalfLeft && label == "[|]");
        let style = if active {
            Style::default().fg(palette.title_fg).add_modifier(Modifier::REVERSED)
        } else {
            Style::default().fg(palette.title_fg)
        };
        buf.set_string(x, qt_outer.y, label, style);
    }
    if cfg.liquid_glass {
        visual_style::polish_glass_panel_rect(buf, qt_outer, palette.window_frame_bg, palette, true);
    }
    CompositePaneWidget::with_config(&qt.pane, true, cfg)
        .with_surface_badge(gui_badge)
        .render(inset_window_frame(qt_outer), buf);
}
