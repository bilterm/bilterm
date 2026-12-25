//! Keys an API caller may change with `:set` and persist with `:config save`.
//!
//! API callers may only change how bilterm draws. This is an allow list: a new config field is
//! closed to the API until someone adds it here.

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
}
