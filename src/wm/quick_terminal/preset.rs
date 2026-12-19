//! Quick-terminal sizing presets and the one pure rectangle function (`QT1`).

use ratatui::layout::Rect;

/// Where and how large the quick terminal is drawn inside the workspace area.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum QuickPreset {
    /// Top-anchored, full width, `height_pct` tall (the classic Quake drop-down).
    #[default]
    Drop,
    /// The whole workspace area.
    Full,
    /// Top half (`half-h`).
    HalfTop,
    /// Bottom half (`half-h bottom`).
    HalfBottom,
    /// Right half (`half-v`).
    HalfRight,
    /// Left half (`half-v left`).
    HalfLeft,
    Tl,
    Tr,
    Bl,
    Br,
    /// Movable window; geometry in [`FloatRect`].
    Float,
    /// Minimized to the session tray (`min`).
    Minimize,
}

/// Float geometry in whole percent of the workspace area (`x`, `y`, `w`, `h`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FloatRect {
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
}

impl Default for FloatRect {
    fn default() -> Self {
        Self { x: 20, y: 20, w: 60, h: 60 }
    }
}

impl FloatRect {
    /// Clamps to a usable, in-bounds rectangle (min 10% size).
    pub fn clamped(self) -> Self {
        let w = self.w.clamp(10, 100);
        let h = self.h.clamp(10, 100);
        Self { x: self.x.min(100 - w), y: self.y.min(100 - h), w, h }
    }
}

impl QuickPreset {
    pub const ALL: [QuickPreset; 12] = [
        Self::Drop, Self::Full, Self::HalfTop, Self::HalfBottom, Self::HalfRight, Self::HalfLeft,
        Self::Tl, Self::Tr, Self::Bl, Self::Br, Self::Float, Self::Minimize,
    ];

    /// Colon / RPC spelling (`:quake size <label>`).
    pub fn label(self) -> &'static str {
        match self {
            Self::Drop => "drop",
            Self::Full => "full",
            Self::HalfTop => "half-h",
            Self::HalfBottom => "half-h bottom",
            Self::HalfRight => "half-v",
            Self::HalfLeft => "half-v left",
            Self::Tl => "tl",
            Self::Tr => "tr",
            Self::Bl => "bl",
            Self::Br => "br",
            Self::Float => "float",
            Self::Minimize => "min",
        }
    }

    /// Parses `drop|full|half-h [bottom]|half-v [left]|tl|tr|bl|br|float|min` (words, case-insensitive).
    pub fn parse(words: &[&str]) -> Option<Self> {
        let first = words.first()?.to_ascii_lowercase();
        let edge = words.get(1).map(|w| w.to_ascii_lowercase());
        Some(match (first.as_str(), edge.as_deref()) {
            ("drop", None) => Self::Drop,
            ("full", None) => Self::Full,
            ("half-h", None | Some("top")) => Self::HalfTop,
            ("half-h", Some("bottom")) => Self::HalfBottom,
            ("half-v", None | Some("right")) => Self::HalfRight,
            ("half-v", Some("left")) => Self::HalfLeft,
            ("tl", None) => Self::Tl,
            ("tr", None) => Self::Tr,
            ("bl", None) => Self::Bl,
            ("br", None) => Self::Br,
            ("float", None) => Self::Float,
            ("min" | "minimize", None) => Self::Minimize,
            _ => return None,
        })
    }

    /// Short title-bar chip text.
    pub fn chip(self) -> &'static str {
        match self {
            Self::Drop => "[drop]",
            Self::Full => "[full]",
            Self::HalfTop | Self::HalfBottom => "[=]",
            Self::HalfRight | Self::HalfLeft => "[|]",
            Self::Tl => "[TL]",
            Self::Tr => "[TR]",
            Self::Bl => "[BL]",
            Self::Br => "[BR]",
            Self::Float => "[flt]",
            Self::Minimize => "[_]",
        }
    }

    /// Window-mode key (uppercase) that picks this preset while the quick terminal is focused.
    pub fn window_mode_key(self) -> Option<char> {
        Some(match self {
            Self::Drop => 'D',
            Self::Full => 'F',
            Self::HalfTop => 'H',
            Self::HalfRight => 'V',
            Self::Tl => 'Y',
            Self::Tr => 'U',
            Self::Bl => 'B',
            Self::Br => 'N',
            Self::Float => 'O',
            Self::Minimize => '_',
            Self::HalfBottom | Self::HalfLeft => return None,
        })
    }

    pub fn from_window_mode_key(c: char) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.window_mode_key() == Some(c))
    }
}

/// Outer rectangle (frame included) of the quick terminal inside `area`. Never zero-sized for a
/// non-empty `area`; always inside `area`.
pub fn quick_rect(preset: QuickPreset, area: Rect, height_pct: u16, float: FloatRect) -> Rect {
    let (aw, ah) = (area.width.max(1), area.height.max(1));
    let half_w = (aw / 2).max(1);
    let half_h = (ah / 2).max(1);
    let at = |x: u16, y: u16, w: u16, h: u16| Rect {
        x: area.x + x.min(aw - 1),
        y: area.y + y.min(ah - 1),
        width: w.clamp(1, aw.saturating_sub(x.min(aw - 1)).max(1)),
        height: h.clamp(1, ah.saturating_sub(y.min(ah - 1)).max(1)),
    };
    match preset {
        QuickPreset::Drop | QuickPreset::Minimize => {
            let pct = height_pct.clamp(20, 80);
            let h = ((u32::from(ah) * u32::from(pct)) / 100).max(5).min(u32::from(ah)) as u16;
            at(0, 0, aw, h)
        }
        QuickPreset::Full => at(0, 0, aw, ah),
        QuickPreset::HalfTop => at(0, 0, aw, half_h),
        QuickPreset::HalfBottom => at(0, ah - half_h.min(ah), aw, half_h),
        QuickPreset::HalfLeft => at(0, 0, half_w, ah),
        QuickPreset::HalfRight => at(aw - half_w.min(aw), 0, half_w, ah),
        QuickPreset::Tl => at(0, 0, half_w, half_h),
        QuickPreset::Tr => at(aw - half_w.min(aw), 0, half_w, half_h),
        QuickPreset::Bl => at(0, ah - half_h.min(ah), half_w, half_h),
        QuickPreset::Br => at(aw - half_w.min(aw), ah - half_h.min(ah), half_w, half_h),
        QuickPreset::Float => {
            let f = float.clamped();
            let pc = |dim: u16, p: u16| ((u32::from(dim) * u32::from(p)) / 100) as u16;
            at(pc(aw, f.x), pc(ah, f.y), pc(aw, f.w).max(1), pc(ah, f.h).max(1))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_preset_gives_nonzero_in_bounds_rect_for_three_sizes() {
        for area in [Rect::new(0, 1, 120, 40), Rect::new(0, 0, 80, 24), Rect::new(2, 2, 20, 6), Rect::new(0, 0, 3, 3)] {
            for p in QuickPreset::ALL {
                let r = quick_rect(p, area, 40, FloatRect::default());
                assert!(r.width > 0 && r.height > 0, "{p:?} {area:?} -> {r:?}");
                assert!(r.x >= area.x && r.y >= area.y, "{p:?} {area:?} -> {r:?}");
                assert!(r.x + r.width <= area.x + area.width, "{p:?} {area:?} -> {r:?}");
                assert!(r.y + r.height <= area.y + area.height, "{p:?} {area:?} -> {r:?}");
            }
        }
    }

    #[test]
    fn preset_table_for_80x24() {
        let a = Rect::new(0, 0, 80, 24);
        let f = FloatRect::default();
        assert_eq!(quick_rect(QuickPreset::Drop, a, 40, f), Rect::new(0, 0, 80, 9));
        assert_eq!(quick_rect(QuickPreset::Full, a, 40, f), a);
        assert_eq!(quick_rect(QuickPreset::HalfTop, a, 40, f), Rect::new(0, 0, 80, 12));
        assert_eq!(quick_rect(QuickPreset::HalfBottom, a, 40, f), Rect::new(0, 12, 80, 12));
        assert_eq!(quick_rect(QuickPreset::HalfRight, a, 40, f), Rect::new(40, 0, 40, 24));
        assert_eq!(quick_rect(QuickPreset::HalfLeft, a, 40, f), Rect::new(0, 0, 40, 24));
        assert_eq!(quick_rect(QuickPreset::Tl, a, 40, f), Rect::new(0, 0, 40, 12));
        assert_eq!(quick_rect(QuickPreset::Br, a, 40, f), Rect::new(40, 12, 40, 12));
        assert_eq!(quick_rect(QuickPreset::Float, a, 40, f), Rect::new(16, 4, 48, 14));
        assert_eq!(quick_rect(QuickPreset::Minimize, a, 40, f), Rect::new(0, 0, 80, 9));
    }

    #[test]
    fn labels_round_trip() {
        for p in QuickPreset::ALL {
            let words: Vec<&str> = p.label().split(' ').collect();
            assert_eq!(QuickPreset::parse(&words), Some(p));
        }
        assert_eq!(QuickPreset::parse(&["minimize"]), Some(QuickPreset::Minimize));
        assert_eq!(QuickPreset::Minimize.chip(), "[_]");
        assert_eq!(QuickPreset::Minimize.window_mode_key(), Some('_'));
        assert_eq!(QuickPreset::parse(&["nope"]), None);
    }
}
