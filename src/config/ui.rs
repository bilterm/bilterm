//! `[ui]` section: pane-mail envelope and left-side attention indicator / TRON chime toggles.

use serde::{Deserialize, Serialize};

/// `[ui]` settings.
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
