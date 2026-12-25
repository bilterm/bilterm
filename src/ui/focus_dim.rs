//! Focus dimming: inactive panes (and the drawer rows of inactive sessions) are drawn at reduced
//! brightness so the window the user is working in stands out (`[ui] dim_inactive_panes`,
//! `dim_inactive_sessions`, `:dim`).
//!
//! Render-time only: the pass rewrites cell *styles* in the frame buffer after a pane is drawn. It
//! never touches terminal state, scrollback or what is sent to a PTY. Colours that can be blended
//! (truecolor on both fg and bg) are mixed toward the cell/frame background; named, indexed and
//! reset colours (16/256-colour terminals) cannot be mixed deterministically, so they get
//! `Modifier::DIM` instead.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier};

use crate::ui::design::tokens::blend;

/// Default dim strength (percent toward the background) for inactive panes.
pub const DEFAULT_PANE_DIM: u8 = 38;
/// Default dim strength for the drawer rows of inactive sessions (subtler than panes).
pub const DEFAULT_SESSION_DIM: u8 = 20;
/// Default dim strength for floating side windows (agents, clipboard, traffic, ...) without focus.
pub const DEFAULT_SIDE_DIM: u8 = 12;
/// Upper bound: even at 100 the text stays faintly visible.
pub const MAX_DIM: u8 = 90;

/// What `:dim` addresses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DimTarget {
    Panes,
    Sessions,
    /// Floating side windows (agents, clipboard, traffic, ...).
    Windows,
}

/// `:dim` operation (carried by `Action::Dim`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DimOp {
    Toggle(DimTarget),
    Set(DimTarget, bool),
    Strength(DimTarget, u8),
}

/// Parses `:dim [panes|sessions] [on|off|toggle|<0-100>]` arguments (after `dim`).
pub fn parse_dim_args(args: &[&str]) -> Result<DimOp, String> {
    let usage = || "Usage: :dim [panes|sessions|side] [on|off|toggle|<0-100>]".to_string();
    let (target, rest) = match args.first().map(|s| s.to_ascii_lowercase()) {
        Some(t) if matches!(t.as_str(), "panes" | "pane" | "windows") => (DimTarget::Panes, &args[1..]),
        Some(t) if matches!(t.as_str(), "sessions" | "session" | "drawer") => (DimTarget::Sessions, &args[1..]),
        Some(t) if matches!(t.as_str(), "side" | "float" | "floating") => (DimTarget::Windows, &args[1..]),
        _ => (DimTarget::Panes, args),
    };
    match rest.first().map(|s| s.to_ascii_lowercase()).as_deref() {
        None | Some("toggle") => Ok(DimOp::Toggle(target)),
        Some("on" | "true" | "yes") => Ok(DimOp::Set(target, true)),
        Some("off" | "false" | "no") => Ok(DimOp::Set(target, false)),
        Some(n) => n
            .trim_end_matches('%')
            .parse::<u8>()
            .ok()
            .filter(|v| *v <= 100)
            .map(|v| DimOp::Strength(target, v))
            .ok_or_else(usage),
    }
}

/// Applies `op` to the `[ui]` config and returns the status message.
pub fn apply_dim_op(ui: &mut crate::config::ui::UiConfig, op: DimOp) -> String {
    let (target, label) = match op {
        DimOp::Toggle(t) | DimOp::Set(t, _) | DimOp::Strength(t, _) => {
            (t, match t {
                DimTarget::Panes => "Inactive-pane dimming",
                DimTarget::Sessions => "Inactive-session dimming",
                DimTarget::Windows => "Side-window dimming",
            })
        }
    };
    let mut side_on = ui.side_window_dim_strength > 0;
    let (on, pct) = match target {
        DimTarget::Windows => (&mut side_on, &mut ui.side_window_dim_strength),
        DimTarget::Panes => (&mut ui.dim_inactive_panes, &mut ui.dim_strength),
        DimTarget::Sessions => (&mut ui.dim_inactive_sessions, &mut ui.session_dim_strength),
    };
    match op {
        DimOp::Toggle(_) => *on = !*on,
        DimOp::Set(_, v) => *on = v,
        DimOp::Strength(_, v) => {
            *pct = v;
            *on = true;
        }
    }
    if target == DimTarget::Windows {
        // Side windows have no bool of their own: off means strength 0, on restores the default.
        match op {
            DimOp::Set(_, false) => *pct = 0,
            DimOp::Toggle(_) if !*on => *pct = 0,
            DimOp::Set(_, true) | DimOp::Toggle(_) if *pct == 0 => *pct = DEFAULT_SIDE_DIM,
            _ => {}
        }
        *on = *pct > 0;
    }
    format!("{label}: {} ({}%)", if *on { "on" } else { "off" }, *pct)
}

/// Lightly dims a floating side window's `rect` when it exists and does not hold the keyboard.
/// Follows `dim_inactive_panes`; strength is `[ui] side_window_dim_strength`.
pub fn dim_side_window(
    wm: &crate::wm::WindowManager,
    rect: Option<Rect>,
    owner: crate::wm::keyboard_focus::KeyboardOwner,
    buf: &mut Buffer,
) {
    let ui = &wm.config().ui;
    if let Some(r) = rect
        && ui.dim_inactive_panes
        && wm.keyboard_owner_shown() != owner
    {
        dim_rect(buf, r, ui.side_window_dim_strength, wm.config().palette().window_frame_bg);
    }
}

/// Strength (percent toward the cell background) a pixel renderer gives `Modifier::DIM` text.
/// A terminal draws SGR 2 faint itself; the GUI has no such attribute, so without this the
/// dimming of named/indexed colours (see [`dim_rect`]) would not show in the GUI.
pub const GUI_DIM_MODIFIER_PCT: u8 = 40;

/// `fg` for a `Modifier::DIM` cell in a pixel renderer: blended toward `bg` (RGBA, after any
/// reverse-video swap).
pub fn dim_fg_rgba(fg: [u8; 4], bg: [u8; 4]) -> [u8; 4] {
    let p = u32::from(GUI_DIM_MODIFIER_PCT);
    let mix = |f: u8, b: u8| ((u32::from(f) * (100 - p) + u32::from(b) * p + 50) / 100) as u8;
    [mix(fg[0], bg[0]), mix(fg[1], bg[1]), mix(fg[2], bg[2]), fg[3]]
}

/// Effective strength (percent) for a configured value.
pub fn effective_strength(configured: u8) -> u8 {
    configured.min(MAX_DIM)
}

/// Dims `area` in `buf`: blendable foregrounds move `pct`% toward the cell background (or
/// `fallback_bg` when the cell background is not truecolor); everything else gets `Modifier::DIM`.
/// A `pct` of 0 is a no-op.
pub fn dim_rect(buf: &mut Buffer, area: Rect, pct: u8, fallback_bg: Color) {
    let pct = effective_strength(pct);
    if pct == 0 {
        return;
    }
    let area = area.intersection(buf.area);
    for y in area.y..area.y + area.height {
        for x in area.x..area.x + area.width {
            let Some(cell) = buf.cell_mut((x, y)) else { continue };
            if cell.modifier.contains(Modifier::REVERSED) {
                // fg/bg are swapped on screen; blending either would invert the intent.
                cell.modifier.insert(Modifier::DIM);
                continue;
            }
            let target = if matches!(cell.bg, Color::Rgb(..)) { cell.bg } else { fallback_bg };
            match (cell.fg, target) {
                (Color::Rgb(..), Color::Rgb(..)) => cell.fg = blend(cell.fg, target, pct),
                _ => cell.modifier.insert(Modifier::DIM),
            }
        }
    }
}

/// `true` when `fg` of `area`'s first cell was dimmed; test helper for snapshot descriptions.
pub fn describe(buf: &Buffer, area: Rect) -> String {
    let mut out = String::new();
    for y in area.y..area.y + area.height {
        for x in area.x..area.x + area.width {
            let Some(c) = buf.cell((x, y)) else { continue };
            let tag = match (c.fg, c.modifier.contains(Modifier::DIM)) {
                (Color::Rgb(r, g, b), d) => format!("{r:02x}{g:02x}{b:02x}{}", if d { "d" } else { "" }),
                (other, d) => format!("{other:?}{}", if d { "d" } else { "" }),
            };
            out.push_str(&format!("{}[{tag}] ", c.symbol()));
        }
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::style::Style;

    fn row(fg: Color, bg: Color) -> Buffer {
        let area = Rect::new(0, 0, 3, 1);
        let mut buf = Buffer::empty(area);
        buf.set_string(0, 0, "abc", Style::default().fg(fg).bg(bg));
        buf
    }

    #[test]
    fn gui_dim_modifier_blends_fg_toward_bg() {
        assert_eq!(dim_fg_rgba([200, 100, 0, 255], [0, 0, 0, 255]), [120, 60, 0, 255]);
        assert_eq!(dim_fg_rgba([10, 10, 10, 255], [10, 10, 10, 255]), [10, 10, 10, 255]);
    }

    #[test]
    fn truecolor_blends_toward_background() {
        let mut buf = row(Color::Rgb(200, 200, 200), Color::Rgb(0, 0, 0));
        dim_rect(&mut buf, Rect::new(0, 0, 3, 1), 50, Color::Rgb(0, 0, 0));
        assert_eq!(buf[(0, 0)].fg, Color::Rgb(100, 100, 100));
        assert!(!buf[(0, 0)].modifier.contains(Modifier::DIM));
        assert_eq!(buf[(0, 0)].bg, Color::Rgb(0, 0, 0));
    }

    #[test]
    fn named_and_indexed_colours_fall_back_to_dim_modifier() {
        for fg in [Color::Green, Color::Indexed(33), Color::Reset] {
            let mut buf = row(fg, Color::Blue);
            dim_rect(&mut buf, Rect::new(0, 0, 3, 1), 40, Color::Blue);
            assert_eq!(buf[(1, 0)].fg, fg);
            assert!(buf[(1, 0)].modifier.contains(Modifier::DIM));
        }
    }

    #[test]
    fn truecolor_fg_on_indexed_bg_uses_frame_background() {
        let mut buf = row(Color::Rgb(200, 100, 0), Color::Indexed(4));
        dim_rect(&mut buf, Rect::new(0, 0, 3, 1), 50, Color::Rgb(0, 0, 0));
        assert_eq!(buf[(0, 0)].fg, Color::Rgb(100, 50, 0));
    }

    #[test]
    fn zero_is_noop_and_strength_is_capped() {
        let mut buf = row(Color::Rgb(200, 200, 200), Color::Rgb(0, 0, 0));
        dim_rect(&mut buf, Rect::new(0, 0, 3, 1), 0, Color::Rgb(0, 0, 0));
        assert_eq!(buf[(0, 0)].fg, Color::Rgb(200, 200, 200));
        dim_rect(&mut buf, Rect::new(0, 0, 3, 1), 100, Color::Rgb(0, 0, 0));
        assert_eq!(buf[(0, 0)].fg, Color::Rgb(20, 20, 20), "capped at 90%, text stays readable");
    }

    #[test]
    fn reversed_cells_get_dim_modifier_only() {
        let mut buf = row(Color::Rgb(200, 200, 200), Color::Rgb(0, 0, 0));
        buf[(0, 0)].modifier.insert(Modifier::REVERSED);
        dim_rect(&mut buf, Rect::new(0, 0, 3, 1), 50, Color::Rgb(0, 0, 0));
        assert_eq!(buf[(0, 0)].fg, Color::Rgb(200, 200, 200));
        assert!(buf[(0, 0)].modifier.contains(Modifier::DIM));
    }

    #[test]
    fn out_of_bounds_rect_is_clipped() {
        let mut buf = row(Color::Rgb(200, 200, 200), Color::Rgb(0, 0, 0));
        dim_rect(&mut buf, Rect::new(0, 0, 50, 50), 50, Color::Rgb(0, 0, 0));
        assert_eq!(buf[(2, 0)].fg, Color::Rgb(100, 100, 100));
    }

    #[test]
    fn parses_dim_arguments() {
        use DimTarget::*;
        assert_eq!(parse_dim_args(&[]), Ok(DimOp::Toggle(Panes)));
        assert_eq!(parse_dim_args(&["off"]), Ok(DimOp::Set(Panes, false)));
        assert_eq!(parse_dim_args(&["panes", "45%"]), Ok(DimOp::Strength(Panes, 45)));
        assert_eq!(parse_dim_args(&["sessions", "on"]), Ok(DimOp::Set(Sessions, true)));
        assert_eq!(parse_dim_args(&["sessions"]), Ok(DimOp::Toggle(Sessions)));
        assert!(parse_dim_args(&["panes", "101"]).is_err());
        assert!(parse_dim_args(&["bogus"]).is_err());
    }
}
