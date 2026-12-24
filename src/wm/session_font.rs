//! Font persistence: the font a session was saved with, and the write-back of font changes to
//! the user's config file.
//!
//! * A saved session carries its font family and size ([`SavedFont`], absent in older files) and
//!   restoring or switching to it applies them ([`WindowManager::apply_saved_font`]).
//! * `:font`, `:fontsize`, `Cmd`+`=`/`-`/`0` and the wheel zoom also write the new value to
//!   `config.toml` ([`WindowManager::persist_font_settings`]) through the `:config save` writer
//!   (comments kept, atomic private write). API/MCP callers need `[api] allow_config_write`.

use serde::{Deserialize, Serialize};

use super::WindowManager;
use crate::config::{BiltermConfig, dotted};

/// Longest accepted font family name in bytes.
const MAX_FAMILY_LEN: usize = 128;

/// Font recorded in a saved session; each part is applied only when present and valid.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedFont {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub family: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_pt: Option<u16>,
}

impl SavedFont {
    /// Family when it is a plausible font name (no control characters, bounded length).
    fn valid_family(&self) -> Option<&str> {
        let f = self.family.as_deref()?.trim();
        (!f.is_empty() && f.len() <= MAX_FAMILY_LEN && !f.chars().any(char::is_control)).then_some(f)
    }

    /// Size when inside the supported `6..=72` pt range.
    fn valid_size(&self) -> Option<u16> {
        self.size_pt.filter(|s| (6..=72).contains(s))
    }
}

impl WindowManager {
    /// The font to store in a session snapshot.
    pub(super) fn saved_font(&self) -> Option<SavedFont> {
        let family = self.config.font_family.trim();
        Some(SavedFont {
            family: (!family.is_empty()).then(|| family.to_string()),
            size_pt: Some(self.config.font_size_pt),
        })
    }

    /// Applies a saved session's font; a session saved before fonts were recorded changes nothing.
    pub(super) fn apply_saved_font(&mut self, saved: Option<&SavedFont>) {
        let Some(saved) = saved else { return };
        if let Some(family) = saved.valid_family() {
            self.config.font_family = family.to_string();
        }
        if let Some(size) = saved.valid_size() {
            self.config.font_size_pt = size;
        }
    }

    /// Writes the given font config keys (`font_family`, `font_size_pt`, `font_scale_pct`) to the
    /// user's config file. Returns a short reason when nothing was written because it is not
    /// allowed or failed; `None` on success and when there is nothing to persist.
    pub(crate) fn persist_font_settings(&mut self, keys: &[&str]) -> Option<String> {
        if self.headless_mode && !self.host_ptys {
            return None; // model-only manager (tests, scripts): there is no user config to update
        }
        if self.is_api_origin() && !self.config.api.allow_config_write {
            return Some("not saved to config: set [api] allow_config_write = true".to_string());
        }
        let path = BiltermConfig::default_path()?;
        write_font_keys(&self.config, &path, keys).err().map(|e| format!("config not saved: {e}"))
    }
}

/// Writes only `keys` of `cfg` to the config file at `path`.
fn write_font_keys(cfg: &BiltermConfig, path: &std::path::Path, keys: &[&str]) -> Result<(), String> {
    for key in keys {
        dotted::save_changes(cfg, path, Some(key))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("bilterm-sfont-{name}-{}", crate::secure_fs::unique_suffix()));
        std::fs::create_dir_all(&d).unwrap();
        d.join("config.toml")
    }

    #[test]
    fn font_keys_round_trip_through_the_config_file_keeping_comments() {
        let path = tmp("cfg");
        std::fs::write(&path, "# my config\ntheme = \"nord\"\nfont_family = \"Menlo\"\n").unwrap();
        let mut cfg = BiltermConfig::load(&path).unwrap().unwrap();
        cfg.font_family = "Iosevka".into();
        cfg.font_size_pt = 18;
        cfg.font_size_pt = 18;
        cfg.font_scale_pct = 150;
        write_font_keys(&cfg, &path, &["font_family", "font_size_pt"]).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("# my config"));
        let back = BiltermConfig::load(&path).unwrap().unwrap();
        assert_eq!((back.font_family.as_str(), back.font_size_pt), ("Iosevka", 18));
        assert_eq!(back.font_scale_pct, 100, "only the listed keys are written");
    }

    #[test]
    fn session_without_font_loads_and_changes_nothing() {
        let mut wm = WindowManager::new_headless(24, 80);
        let before = (wm.config.font_family.clone(), wm.config.font_size_pt);
        let old = wm.snapshot_session("s");
        let mut text = toml::to_string_pretty(&old).unwrap();
        text = text.replace("[font]", "[ignored_font]");
        let mut v: toml::Value = toml::from_str(&text).unwrap();
        v.as_table_mut().unwrap().remove("font");
        v.as_table_mut().unwrap().remove("ignored_font");
        let loaded: crate::wm::session::SavedWorkspaceSession = v.try_into().unwrap();
        assert_eq!(loaded.font, None);
        wm.apply_saved_font(loaded.font.as_ref());
        assert_eq!((wm.config.font_family.clone(), wm.config.font_size_pt), before);
    }

    #[test]
    fn session_font_round_trips_and_applies() {
        let mut wm = WindowManager::new_headless(24, 80);
        wm.config.font_family = "Iosevka".into();
        wm.config.font_size_pt = 20;
        let snap = wm.snapshot_session("s");
        let text = toml::to_string_pretty(&snap).unwrap();
        let loaded: crate::wm::session::SavedWorkspaceSession = toml::from_str(&text).unwrap();
        assert_eq!(loaded.font, Some(SavedFont { family: Some("Iosevka".into()), size_pt: Some(20) }));
        let mut other = WindowManager::new_headless(24, 80);
        other.apply_saved_font(loaded.font.as_ref());
        assert_eq!((other.config.font_family.as_str(), other.config.font_size_pt), ("Iosevka", 20));
    }

    #[test]
    fn invalid_saved_values_are_ignored() {
        let mut wm = WindowManager::new_headless(24, 80);
        let before = (wm.config.font_family.clone(), wm.config.font_size_pt);
        wm.apply_saved_font(Some(&SavedFont { family: Some("bad\u{7}name".into()), size_pt: Some(500) }));
        assert_eq!((wm.config.font_family.clone(), wm.config.font_size_pt), before);
        wm.apply_saved_font(Some(&SavedFont { family: Some("x".repeat(300)), size_pt: Some(2) }));
        assert_eq!((wm.config.font_family.clone(), wm.config.font_size_pt), before);
    }

    #[test]
    fn headless_manager_never_writes_the_user_config() {
        let mut wm = WindowManager::new_headless(24, 80);
        assert_eq!(wm.persist_font_settings(&["font_family"]), None);
    }

    #[test]
    fn api_origin_needs_allow_config_write() {
        let mut wm = WindowManager::new_headless(24, 80);
        wm.host_ptys = true; // behave like a host so persistence is attempted
        wm.set_api_origin(true);
        assert!(wm.persist_font_settings(&["font_family"]).unwrap().contains("allow_config_write"));
    }
}
