//! Font persistence: the font a session was saved with, and the write-back of font changes to
//! the user's config file.
//!
//! * A saved session carries its font family and size ([`SavedFont`], absent in older files) only
//!   after the font was changed at runtime in this run, or restored from a session that had one;
//!   otherwise `config.toml` stays in charge. Restoring or switching to a session that has a font
//!   applies it ([`WindowManager::apply_saved_font`]).
//! * `:font` writes the new value to `config.toml` at once ([`WindowManager::persist_font_settings`]);
//!   zoom steps (`Cmd`+`=`/`-`/`0`, wheel, `:fontsize`) change memory at once and write the file once,
//!   [`FONT_WRITE_DEBOUNCE`] after the last step, on a later tick or when the manager is dropped.
//!   The writer is `:config save` (comments kept, atomic private write). API/MCP callers need
//!   `[api] allow_config_write`.

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::WindowManager;
use crate::config::{BiltermConfig, dotted};

/// Longest accepted font family name in bytes.
const MAX_FAMILY_LEN: usize = 128;

/// How long after the last zoom step the font keys are written to `config.toml`.
pub const FONT_WRITE_DEBOUNCE: Duration = Duration::from_secs(1);

/// Font-persistence state of one window manager.
#[derive(Debug, Default)]
pub struct FontPersist {
    /// The font was changed at runtime (or restored from a session that had one): sessions save it.
    runtime_changed: bool,
    /// Config keys waiting for the debounced write, and when it is due.
    pending: Vec<String>,
    due: Option<Instant>,
    /// Config writes performed (observable in tests).
    writes: u32,
}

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
        if !self.font_persist.runtime_changed {
            return None;
        }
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
            self.font_persist.runtime_changed = true;
        }
        if let Some(size) = saved.valid_size() {
            self.config.font_size_pt = size;
            self.font_persist.runtime_changed = true;
        }
    }

    /// Why a font write must not happen now: `Ok(false)` for a model-only manager, `Err(reason)`
    /// for an API caller without `[api] allow_config_write`.
    fn font_write_gate(&self) -> Result<bool, String> {
        if self.headless_mode && !self.host_ptys {
            return Ok(false); // model-only manager (tests, scripts): there is no user config to update
        }
        if self.is_api_origin() && !self.config.api.allow_config_write {
            return Err("not saved to config: set [api] allow_config_write = true".to_string());
        }
        Ok(true)
    }

    /// A zoom step: the change is already in memory; the config write waits [`FONT_WRITE_DEBOUNCE`]
    /// after the last step. Returns the reason when the write is not allowed at all.
    pub(crate) fn persist_font_settings_debounced(&mut self, keys: &[&str], now: Instant) -> Option<String> {
        self.font_persist.runtime_changed = true;
        match self.font_write_gate() {
            Ok(false) => None,
            Err(why) => Some(why),
            Ok(true) => {
                for k in keys {
                    if !self.font_persist.pending.iter().any(|p| p == k) {
                        self.font_persist.pending.push((*k).to_string());
                    }
                }
                self.font_persist.due = Some(now + FONT_WRITE_DEBOUNCE);
                None
            }
        }
    }

    /// Writes the pending zoom keys when due (or `force`d, e.g. on exit). Returns a failure reason.
    pub(crate) fn flush_font_persist(&mut self, now: Instant, force: bool) -> Option<String> {
        self.flush_font_persist_to(now, force, BiltermConfig::default_path())
    }

    pub(crate) fn flush_font_persist_to(
        &mut self,
        now: Instant,
        force: bool,
        path: Option<std::path::PathBuf>,
    ) -> Option<String> {
        let due = self.font_persist.due?;
        if !force && now < due {
            return None;
        }
        self.font_persist.due = None;
        let keys = std::mem::take(&mut self.font_persist.pending);
        let path = path?;
        let refs: Vec<&str> = keys.iter().map(String::as_str).collect();
        self.font_persist.writes += 1;
        write_font_keys(&self.config, &path, &refs).err().map(|e| format!("config not saved: {e}"))
    }

    /// Number of config writes this manager performed for fonts (tests).
    #[cfg(test)]
    pub(crate) fn font_config_writes(&self) -> u32 {
        self.font_persist.writes
    }

    /// Writes the given font config keys (`font_family`, `font_size_pt`, `font_scale_pct`) to the
    /// user's config file. Returns a short reason when nothing was written because it is not
    /// allowed or failed; `None` on success and when there is nothing to persist.
    pub(crate) fn persist_font_settings(&mut self, keys: &[&str]) -> Option<String> {
        self.font_persist.runtime_changed = true;
        match self.font_write_gate() {
            Ok(false) => return None,
            Err(why) => return Some(why),
            Ok(true) => {}
        }
        self.font_persist.writes += 1;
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
        wm.persist_font_settings(&["font_family"]); // a runtime change (headless: marks only)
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

    #[test]
    fn a_fresh_session_saves_no_font_and_a_runtime_change_saves_it() {
        let mut wm = WindowManager::new_headless(24, 80);
        wm.config.font_family = "Iosevka".into(); // e.g. from config.toml
        assert_eq!(wm.snapshot_session("s").font, None);
        wm.font_zoom_in();
        let font = wm.snapshot_session("s").font.expect("saved after a runtime change");
        assert_eq!(font.family.as_deref(), Some("Iosevka"));
    }

    #[test]
    fn restoring_a_session_with_a_font_keeps_saving_it() {
        let mut wm = WindowManager::new_headless(24, 80);
        wm.apply_saved_font(Some(&SavedFont { family: Some("Hack".into()), size_pt: None }));
        assert_eq!(wm.snapshot_session("s").font.and_then(|f| f.family).as_deref(), Some("Hack"));
    }

    #[test]
    fn hand_edited_config_font_is_not_overridden_by_an_older_session() {
        let mut wm = WindowManager::new_headless(24, 80);
        wm.config.font_family = "Fira Code".into();
        let saved = wm.snapshot_session("old"); // never changed at runtime: no [font]
        let text = toml::to_string_pretty(&saved).unwrap();
        assert!(!text.contains("[font]"), "{text}");
        let mut next = WindowManager::new_headless(24, 80);
        next.config.font_family = "Iosevka".into(); // hand-edited since
        let loaded: crate::wm::session::SavedWorkspaceSession = toml::from_str(&text).unwrap();
        next.apply_saved_font(loaded.font.as_ref());
        assert_eq!(next.config.font_family, "Iosevka");
    }

    #[test]
    fn rapid_zoom_steps_cause_one_config_write() {
        let path = tmp("debounce");
        let mut wm = WindowManager::new_headless(24, 80);
        wm.host_ptys = true; // persistence is attempted like in a real host
        let t0 = Instant::now();
        for i in 0..20u64 {
            wm.config.font_scale_pct = 100 + i as u16;
            let step = t0 + Duration::from_millis(i * 20);
            assert_eq!(wm.persist_font_settings_debounced(&["font_size_pt", "font_scale_pct"], step), None);
            assert_eq!(wm.flush_font_persist_to(step, false, Some(path.clone())), None, "not due mid-burst");
        }
        assert!(!path.exists(), "nothing written during the burst");
        let end = t0 + Duration::from_millis(19 * 20);
        assert_eq!(wm.flush_font_persist_to(end + FONT_WRITE_DEBOUNCE, false, Some(path.clone())), None);
        assert_eq!(wm.font_config_writes(), 1);
        let back = BiltermConfig::load(&path).unwrap().unwrap();
        assert_eq!(back.font_scale_pct, 119, "the last value is what was written");
        assert_eq!(wm.flush_font_persist_to(end + FONT_WRITE_DEBOUNCE * 3, false, Some(path)), None);
        assert_eq!(wm.font_config_writes(), 1, "nothing pending, nothing written");
    }

    #[test]
    fn exit_flushes_a_pending_zoom_write() {
        let path = tmp("flush");
        let mut wm = WindowManager::new_headless(24, 80);
        wm.host_ptys = true;
        let now = Instant::now();
        wm.persist_font_settings_debounced(&["font_scale_pct"], now);
        wm.config.font_scale_pct = 130;
        assert_eq!(wm.flush_font_persist_to(now, true, Some(path.clone())), None);
        assert_eq!(BiltermConfig::load(&path).unwrap().unwrap().font_scale_pct, 130);
    }

    #[test]
    fn headless_zoom_never_queues_a_write() {
        let mut wm = WindowManager::new_headless(24, 80);
        let now = Instant::now();
        wm.font_zoom_in();
        assert_eq!(wm.flush_font_persist_to(now + FONT_WRITE_DEBOUNCE * 2, false, Some(tmp("none"))), None);
        assert_eq!(wm.font_config_writes(), 0);
    }
}
