//! `[ui]` section: pane-mail envelope and left-side attention indicator / TRON chime toggles.

use serde::{Deserialize, Serialize};

/// Where digits are drawn as seven-segment LED glyphs (`U+1FBF0..9`, one cell wide each).
/// Needs a font with the Symbols for Legacy Computing block, so it is off by default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LedDigits {
    #[default]
    Off,
    /// The bottom status bar (OIA): counters, rates, link counts.
    Status,
    /// Pane title bars: id chip, title text and coordinate badge.
    Titles,
    Both,
}

impl LedDigits {
    pub fn status_bar(self) -> bool {
        matches!(self, Self::Status | Self::Both)
    }

    pub fn title_bars(self) -> bool {
        matches!(self, Self::Titles | Self::Both)
    }
}

/// `[ui]` settings.
/// - `led_digits` (`off`, `status`, `titles`, `both`) draws digits as seven-segment LED glyphs.
/// - `pane_mail_indicator` shows the envelope on a pane's title when another session, a tool
///   (RPC/MCP/CLI) or agent mail messages it; `pane_mail_flash` blinks it while unread.
/// - `attention_indicator` shows a gentle pulsing indicator on the left of any session or window
///   row in the drawer (and a compact left-edge beacon on the workspace when the drawer is closed)
///   when a built-in session or window needs attention.
/// - `attention_flash` pulses the left-side attention indicator at a calm ~0.55 Hz cadence
///   (`900 ms` lit / `900 ms` dim); when `false`, the indicator is rendered steady.
/// - `attention_sound` plays a 1970s TRON electronic synthesizer arpeggio chime when a session or
///   window newly requires attention (or on `:find-beep`).
/// - `dim_inactive_panes` dims every pane except the focused one (tiled, stacked and floating) at
///   render time; `dim_strength` (0-100, default 38, capped at 90 when applied) is how far the
///   colours move toward the background. A lone pane is never dimmed.
/// - `side_window_dim_strength` (0-100, default 12) is the light dim of floating side windows
///   (agents, clipboard, traffic, ...) that do not hold the keyboard; it follows `dim_inactive_panes`.
/// - `dim_inactive_sessions` dims the drawer rows of sessions other than the active one;
///   `session_dim_strength` (0-100, default 20) is subtler than the pane strength.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiConfig {
    /// Seven-segment LED digits (`off` default, `status`, `titles`, `both`); see [`LedDigits`].
    pub led_digits: LedDigits,
    pub pane_mail_indicator: bool,
    pub pane_mail_flash: bool,
    pub attention_indicator: bool,
    pub attention_flash: bool,
    pub attention_sound: bool,
    pub dim_inactive_panes: bool,
    pub dim_strength: u8,
    pub dim_inactive_sessions: bool,
    pub session_dim_strength: u8,
    pub side_window_dim_strength: u8,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            led_digits: LedDigits::Off,
            pane_mail_indicator: true,
            pane_mail_flash: true,
            attention_indicator: true,
            attention_flash: true,
            attention_sound: true,
            dim_inactive_panes: true,
            dim_strength: crate::ui::focus_dim::DEFAULT_PANE_DIM,
            dim_inactive_sessions: true,
            session_dim_strength: crate::ui::focus_dim::DEFAULT_SESSION_DIM,
            side_window_dim_strength: crate::ui::focus_dim::DEFAULT_SIDE_DIM,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_on_and_parses_toml() {
        let d = UiConfig::default();
        assert!(d.pane_mail_indicator && d.pane_mail_flash);
        assert!(d.attention_indicator && d.attention_flash && d.attention_sound);
        let c: crate::config::BiltermConfig =
            toml::from_str("[ui]\npane_mail_flash = false\nattention_sound = false\n").unwrap();
        assert!(c.ui.pane_mail_indicator && !c.ui.pane_mail_flash);
        assert!(c.ui.attention_indicator && c.ui.attention_flash && !c.ui.attention_sound);
        let c: crate::config::BiltermConfig = toml::from_str("").unwrap();
        assert!(c.ui.pane_mail_indicator && c.ui.pane_mail_flash && c.ui.attention_indicator);
    }

    #[test]
    fn led_digits_parse_and_default_off() {
        assert_eq!(UiConfig::default().led_digits, LedDigits::Off);
        let c: crate::config::BiltermConfig = toml::from_str("[ui]\nled_digits = \"both\"\n").unwrap();
        assert!(c.ui.led_digits.status_bar() && c.ui.led_digits.title_bars());
        assert!(toml::from_str::<crate::config::BiltermConfig>("[ui]\nled_digits = \"neon\"\n").is_err());
    }

    #[test]
    fn dim_keys_default_and_parse() {
        let d = UiConfig::default();
        assert!(d.dim_inactive_panes && d.dim_inactive_sessions);
        assert_eq!((d.dim_strength, d.session_dim_strength, d.side_window_dim_strength), (38, 20, 12));
        let c: crate::config::BiltermConfig = toml::from_str(
            "[ui]\ndim_inactive_panes = false\ndim_strength = 50\ndim_inactive_sessions = false\nsession_dim_strength = 10\n",
        )
        .unwrap();
        assert!(!c.ui.dim_inactive_panes && !c.ui.dim_inactive_sessions);
        assert_eq!((c.ui.dim_strength, c.ui.session_dim_strength), (50, 10));
    }
}
