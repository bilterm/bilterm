//! Row highlight styles shared by the Classic and Navigator drawer renderers.
//!
//! Two distinct-but-consistent marks, both derived from [`ThemePalette`] roles (no literal colours):
//! * **Selected** (keyboard cursor / clicked row): the strong mark. Modern look: `title_fg` on a
//!   `window_frame_bg` -> `active_border_fg` blend, bold. Classic look (or a palette whose colours cannot
//!   be blended): reverse video.
//! * **Hover** (mouse pointer): the light mark. A faint `active_border_fg` tint plus an underline, never
//!   reverse video, so it can not be mistaken for the selection.
//!
//! Policy: last input wins. Any selection change clears the hover row (`WorkspaceDrawer::hover_row`), and a
//! pointer move sets it again. A hovered row that is also the selected row shows the selected mark.

use std::collections::BTreeMap;

use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier, Style};

use crate::ui::design::tokens::blend;
use crate::ui::theme::ThemePalette;
use crate::wm::drawer::{DrawerRow, DrawerRowKind};

/// Restrained, non-gaudy session accent palette (distinct in both hue and luminance).
pub const SESSION_PALETTE: &[Color] = &[
    Color::Rgb(110, 152, 204), // Slate Blue
    Color::Rgb(92, 168, 156),  // Sage Teal
    Color::Rgb(196, 158, 92),  // Warm Ochre
    Color::Rgb(154, 134, 196), // Soft Lavender
    Color::Rgb(194, 122, 118), // Dusty Coral
    Color::Rgb(132, 166, 184), // Cool Steel
];

/// Resolves a restrained accent color for `session_name`, honoring explicit `[drawer.session_colors]`
/// overrides before falling back to a deterministic hash into [`SESSION_PALETTE`].
pub fn session_accent_color(session_name: &str, custom: &BTreeMap<String, String>) -> Color {
    if let Some(raw) = custom.get(session_name)
        && let Some(c) = parse_session_color(raw)
    {
        return c;
    }
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in session_name.as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    SESSION_PALETTE[(hash as usize) % SESSION_PALETTE.len()]
}

fn parse_session_color(raw: &str) -> Option<Color> {
    let s = raw.trim();
    if let Some(hex) = s.strip_prefix('#')
        && hex.len() == 6
    {
        let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
        let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
        let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
        return Some(Color::Rgb(r, g, b));
    }
    match s.to_ascii_lowercase().as_str() {
        "blue" | "slate" => Some(SESSION_PALETTE[0]),
        "teal" | "sage" | "cyan" => Some(SESSION_PALETTE[1]),
        "amber" | "ochre" | "yellow" | "gold" => Some(SESSION_PALETTE[2]),
        "purple" | "lavender" | "mauve" => Some(SESSION_PALETTE[3]),
        "coral" | "red" | "rose" => Some(SESSION_PALETTE[4]),
        "steel" | "gray" | "grey" => Some(SESSION_PALETTE[5]),
        _ => None,
    }
}

/// Maps each drawer row index to its owning session name (`None` for rows before any `SessionHeader`).
pub fn row_session_names(rows: &[DrawerRow]) -> Vec<Option<&str>> {
    let mut out = Vec::with_capacity(rows.len());
    let mut cur: Option<&str> = None;
    for row in rows {
        if let DrawerRowKind::SessionHeader(name) = &row.kind {
            cur = Some(name.as_str());
        }
        out.push(cur);
    }
    out
}

/// High-contrast, colorblind-friendly style for the **active session** header row (not gaudy:
/// uses luminance lift + bold `title_fg` rather than neon colors).
pub fn active_session_style(base: Style, palette: &ThemePalette) -> Style {
    let bg = blend(palette.window_frame_bg, palette.title_fg, 16);
    let styled = base.fg(palette.title_fg).add_modifier(Modifier::BOLD);
    if bg != palette.window_frame_bg {
        styled.bg(bg)
    } else {
        styled
    }
}

/// High-contrast, colorblind-friendly style for the **active (focused) window/pane** row (uses
/// luminance lift + bold `title_fg` so it stands out clearly without relying on hue).
pub fn active_window_style(base: Style, palette: &ThemePalette) -> Style {
    let bg = blend(palette.window_frame_bg, palette.title_fg, 20);
    let styled = base.fg(palette.title_fg).add_modifier(Modifier::BOLD);
    if bg != palette.window_frame_bg {
        styled.bg(bg)
    } else {
        styled
    }
}

/// Paints a 1-cell restrained session accent on column `x` for `rows_h` rows starting at `y`,
/// preserving existing background & modifiers.
pub fn paint_session_rail(buf: &mut Buffer, x: u16, y: u16, rows_h: u16, color: Color, replace_blank: bool) {
    for dy in 0..rows_h {
        if let Some(cell) = buf.cell_mut((x, y + dy)) {
            if replace_blank && cell.symbol() == " " {
                cell.set_symbol("▎");
            }
            cell.set_fg(color);
        }
    }
}

/// How a drawer row is marked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowMark {
    Plain,
    Hover,
    Selected,
    /// Row a drag-and-drop would drop onto (the drop indicator).
    Drop,
    /// Row a drag is over that cannot take the drop (same session, quick terminal, ...).
    NoDrop,
}

impl RowMark {
    /// Selection beats hover; `None` row indices never match.
    pub fn of(row: usize, selected: usize, hover: Option<usize>) -> Self {
        if row == selected {
            Self::Selected
        } else if hover == Some(row) {
            Self::Hover
        } else {
            Self::Plain
        }
    }

    /// The same, but the drag-and-drop target row (`drop`) wins over selection and hover.
    pub fn with_drop(row: usize, selected: usize, hover: Option<usize>, drop: Option<usize>) -> Self {
        Self::with_drop_state(row, selected, hover, (drop, None))
    }

    /// As [`Self::with_drop`], also marking the row of a drag that has no valid drop (`marks.1`).
    pub fn with_drop_state(row: usize, selected: usize, hover: Option<usize>, marks: (Option<usize>, Option<usize>)) -> Self {
        if marks.0 == Some(row) {
            Self::Drop
        } else if marks.1 == Some(row) {
            Self::NoDrop
        } else {
            Self::of(row, selected, hover)
        }
    }
}

/// `true` when selection of this palette is drawn as a coloured bar rather than reverse video.
pub fn selection_is_bar(palette: &ThemePalette, is_modern: bool) -> bool {
    is_modern && selection_bg(palette) != palette.window_frame_bg
}

fn selection_bg(palette: &ThemePalette) -> ratatui::style::Color {
    blend(palette.window_frame_bg, palette.active_border_fg, 30)
}

/// The style for a row carrying `mark`, starting from the row's ordinary `style`.
pub fn mark_style(style: Style, palette: &ThemePalette, is_modern: bool, mark: RowMark) -> Style {
    match mark {
        RowMark::Plain => style,
        RowMark::Selected if selection_is_bar(palette, is_modern) => Style::default()
            .fg(palette.title_fg)
            .bg(selection_bg(palette))
            .add_modifier(Modifier::BOLD),
        RowMark::Selected => style.add_modifier(Modifier::REVERSED),
        RowMark::Drop => style.add_modifier(Modifier::REVERSED | Modifier::UNDERLINED | Modifier::BOLD),
        RowMark::NoDrop => style.fg(Color::Rgb(255, 85, 85)).add_modifier(Modifier::DIM | Modifier::CROSSED_OUT),
        RowMark::Hover => {
            let tint = blend(palette.window_frame_bg, palette.active_border_fg, 14);
            let style = if tint != palette.window_frame_bg { style.bg(tint) } else { style };
            style.add_modifier(Modifier::UNDERLINED)
        }
    }
}

#[cfg(test)]
#[path = "highlight_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "drop_hover_tests.rs"]
mod drop_hover_tests;
