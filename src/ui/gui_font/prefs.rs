//! Font settings the native GUI canvases (X11/Xft, Win32/GDI, macOS/CoreText) need, decoupled from
//! the `WindowManager` (thin-client plan PR 11a). The in-process GUI builds them from its live
//! workspace ([`GuiFontPrefs::from_wm`]); a GUI thin client builds them from its own config
//! ([`GuiFontPrefs::from_config`]), because fonts are client-owned in thin mode.

use crate::config::BiltermConfig;
use crate::pane::typography::FontFamilyPreset;
use crate::wm::WindowManager;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuiFontPrefs {
    /// `font_family` from the config, trimmed (empty: use the default family).
    pub family: String,
    /// Active pane's family override; [`FontFamilyPreset::Ibm3270`] means none.
    pub pane_family: FontFamilyPreset,
    /// Configured base size (`font_size_pt`), what the X11 and GDI canvases rasterize at.
    pub size_pt: u16,
    /// Active pane's effective size (pane size and scale over the config defaults), what the
    /// CoreText canvas rasterizes at. Equals the scaled config size when there is no pane override.
    pub pane_size_pt: u16,
    /// Initial cell size before a font is measured.
    pub cell_width_px: u16,
    pub cell_height_px: u16,
    /// Extra `.ttf`/`.otf` files to register.
    pub font_files: Vec<String>,
    /// Non-Legacy appearance profiles default to (and install) the bundled font.
    pub bundled: bool,
}

impl GuiFontPrefs {
    /// Client-side prefs: the config only (no pane overrides; one font per window).
    pub fn from_config(cfg: &BiltermConfig) -> Self {
        let none = crate::pane::typography::PaneFontOptions::default();
        Self {
            family: cfg.font_family.trim().to_string(),
            pane_family: FontFamilyPreset::Ibm3270,
            size_pt: cfg.font_size_pt,
            pane_size_pt: none.effective_size_pt(cfg),
            cell_width_px: cfg.cell_width_px,
            cell_height_px: cfg.cell_height_px,
            font_files: cfg.font_files.clone(),
            bundled: super::bundled::wants_bundled_font(cfg),
        }
    }

    /// In-process prefs: the config plus the active pane's font overrides.
    pub fn from_wm(wm: &WindowManager) -> Self {
        let cfg = wm.config();
        let pane = wm.active_pane().font_options();
        Self { pane_family: pane.family.clone(), pane_size_pt: pane.effective_size_pt(cfg), ..Self::from_config(cfg) }
    }

    /// The family to ask the font system for: pane override, then config, then the default
    /// (bundled font, or `platform_default` under the Legacy profile).
    pub fn desired_family(&self, platform_default: &str) -> String {
        if self.pane_family != FontFamilyPreset::Ibm3270 {
            self.pane_family.display_name().to_string()
        } else if !self.family.is_empty() {
            self.family.clone()
        } else if self.bundled {
            super::bundled::BUNDLED_FAMILY.to_string()
        } else {
            platform_default.to_string()
        }
    }

    /// The "font not installed, using X" notice for the face the canvas `resolved`, or `None`
    /// when the request was honoured ([`super::notice::fallback_notice`]).
    pub fn fallback_notice(&self, platform_default: &str, resolved: &str) -> Option<String> {
        super::notice::fallback_notice(&self.desired_family(platform_default), resolved)
    }

    /// [`Self::fallback_notice`] for startup: silent when the family is just the untouched config
    /// default (nobody asked for it, so a fallback is not news).
    pub fn startup_fallback_notice(&self, platform_default: &str, resolved: &str) -> Option<String> {
        let wanted = self.desired_family(platform_default);
        if wanted.eq_ignore_ascii_case(&BiltermConfig::default().font_family) {
            return None;
        }
        super::notice::fallback_notice(&wanted, resolved)
    }

    /// Writes and registers the bundled faces when this profile uses them.
    pub fn install_bundled_if_wanted(&self) {
        if self.bundled {
            super::bundled::install_into_runtime_dir();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_prefs_follow_the_config_and_have_no_pane_override() {
        let mut cfg = BiltermConfig { font_family: "  Fira Code ".into(), font_size_pt: 15, font_files: vec!["/x/a.ttf".into()], ..BiltermConfig::default() };
        let p = GuiFontPrefs::from_config(&cfg);
        assert_eq!((p.family.as_str(), p.size_pt, p.font_files.len()), ("Fira Code", 15, 1));
        assert_eq!(p.pane_family, FontFamilyPreset::Ibm3270);
        assert_eq!(p.desired_family("Menlo"), "Fira Code");
        cfg.font_family.clear();
        let p = GuiFontPrefs::from_config(&cfg);
        let want = if p.bundled { super::super::bundled::BUNDLED_FAMILY } else { "Menlo" };
        assert_eq!(p.desired_family("Menlo"), want);
        assert_eq!(p.desired_family("Menlo"), super::super::bundled::default_family(&cfg, "Menlo"), "same rule as before 11a");
    }

    #[test]
    fn wm_prefs_match_the_config_prefs_without_pane_overrides() {
        let wm = WindowManager::new_headless(24, 80);
        assert_eq!(GuiFontPrefs::from_wm(&wm), GuiFontPrefs::from_config(wm.config()));
    }

    #[test]
    fn a_pane_family_override_wins() {
        let p = GuiFontPrefs { pane_family: FontFamilyPreset::FiraCode, family: "Hack".into(), ..GuiFontPrefs::from_config(&BiltermConfig::default()) };
        assert_eq!(p.desired_family("Menlo"), FontFamilyPreset::FiraCode.display_name());
    }
}
