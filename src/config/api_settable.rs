//! Keys an API caller may change with `:set` and persist with `:config save`.
//!
//! By default API callers may only change how bilterm draws: a new config field is closed to the
//! API until someone adds it here, or the owner names it in `[api] settable_keys`.
//!
//! Entry forms: an exact dotted key, `prefix.*` (every key below `prefix.`), or `*`. The `[api]`,
//! `[director]` and `[links]` sections are a fixed floor that no entry opens.

/// Exact leaf keys, sorted.
pub const API_SETTABLE_KEYS: &[&str] = &[
    "appearance.active_custom",
    "appearance.border",
    "appearance.corner_radius_px",
    "appearance.density",
    "appearance.display_mode",
    "appearance.drag_zones",
    "appearance.focus_ring",
    "appearance.glow_pct",
    "appearance.lightcycle_speed",
    "appearance.opacity_pct",
    "appearance.profile",
    "appearance.title",
    "appearance.ui_font",
    "cell_height_px",
    "cell_width_px",
    "crosshair_cursor",
    "crosshair_fullscreen",
    "crt_scanlines",
    "cursor_blink",
    "cursor_color",
    "cursor_custom_char",
    "cursor_style",
    "cursor_text_color",
    "drawer.classic_row_lines",
    "drawer.color_by_session",
    "drawer.edge",
    "drawer.height_rows",
    "drawer.layout",
    "drawer.navigator_width_cols",
    "drawer.open",
    "drawer.row_lines",
    "drawer.style",
    "drawer.visibility",
    "drawer.width_cols",
    "drop_shadows",
    "focal_zoom_feather_pct",
    "focal_zoom_fullscreen",
    "focal_zoom_mode",
    "focal_zoom_pct",
    "focal_zoom_pixelated",
    "focal_zoom_rx",
    "focal_zoom_ry",
    "font_family",
    "font_scale_pct",
    "font_size_pt",
    "glass_mode",
    "glyphs",
    "liquid_glass",
    "modern_mode",
    "prompt_outline",
    "scrollbar",
    "shadow_style",
    "show_dos_fkey_bar",
    "show_top_menubar",
    "show_version_badge",
    "snazzy_mode",
    "spotlight_feather_pct",
    "spotlight_fullscreen",
    "spotlight_mode",
    "spotlight_pixelated",
    "spotlight_rx",
    "spotlight_ry",
    "theme",
    "window_outline",
    "window_outline_bold",
];

/// `true` when `key` is exactly one of [`API_SETTABLE_KEYS`] (no prefixes, no trimming).
pub fn is_api_settable(key: &str) -> bool {
    API_SETTABLE_KEYS.binary_search(&key).is_ok()
}

/// Sections no owner entry opens.
const FLOOR: &[&str] = &["api", "director", "links"];

/// `true` when `entry` (trimmed) has one of the three `[api] settable_keys` forms.
pub(crate) fn is_valid_entry(entry: &str) -> bool {
    let entry = entry.trim();
    let body = entry.strip_suffix(".*").unwrap_or(entry);
    entry == "*" || (!body.is_empty() && !body.contains('*') && !body.contains(char::is_whitespace))
}

fn entry_matches(entry: &str, key: &str) -> bool {
    let entry = entry.trim();
    if !is_valid_entry(entry) {
        return false;
    }
    match entry.strip_suffix('*') {
        // "" for `*`, otherwise `prefix.` including the dot.
        Some(prefix) => key.starts_with(prefix),
        None => entry == key,
    }
}

/// `true` when an API caller may change `key` with the config write switch on: outside the floor,
/// and either built in or matched by an owner entry.
pub fn may_set_over_api(key: &str, owner: &[String]) -> bool {
    let section = key.split('.').next().unwrap_or(key);
    !FLOOR.contains(&section) && (is_api_settable(key) || owner.iter().any(|e| entry_matches(e, key)))
}

/// The refusal for a gated API action.
pub(crate) fn api_refusal(what: &str) -> String {
    format!("{what} over the API are disabled; set [api] allow_config_write = true in config.toml")
}

/// [`api_refusal`] subject for theme files looked up from caller text.
pub(crate) const THEME_FILES: &str = "theme import and browse from a path";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{dotted, BiltermConfig};

    #[test]
    fn list_is_sorted_without_duplicates() {
        assert!(API_SETTABLE_KEYS.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn every_entry_resolves_on_the_default_config() {
        let cfg = BiltermConfig::default();
        for key in API_SETTABLE_KEYS {
            assert!(dotted::get_key(&cfg, key).is_ok(), "{key}");
        }
    }

    fn may(entry: &str, key: &str) -> bool {
        may_set_over_api(key, &[entry.to_string()])
    }

    #[test]
    fn the_three_entry_forms_match() {
        assert!(may("keys.profile", "keys.profile") && may(" keys.profile ", "keys.profile"));
        assert!(!may("keys.profile", "keys.profiles") && !may("Keys.profile", "keys.profile"));
        assert!(may("voice.*", "voice.a") && may("voice.*", "voice.a.b"));
        assert!(!may("voice.*", "voicemail.x") && !may("voice.*", "voice"));
        assert!(may("*", "leader_key"));
    }

    #[test]
    fn no_entry_opens_the_floor() {
        for key in ["api", "api.settable_keys", "director", "director.advisor_cmd", "links", "links.editor"] {
            assert!(!may("*", key) && !may(key, key), "{key}");
        }
    }

    #[test]
    fn a_malformed_entry_matches_nothing() {
        for entry in ["", "  ", "**", "voice*", "voice.**", "*.a", ".*", "a b", "a.*.b"] {
            assert!(!is_valid_entry(entry), "{entry:?}");
            for key in ["voice.a", "a", "a.b", "voicemail"] {
                assert!(!may(entry, key), "{entry:?} {key}");
            }
        }
    }
}
