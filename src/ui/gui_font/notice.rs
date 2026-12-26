//! The "font not installed" notice, built in one place for every GUI canvas (CoreText, Xft, GDI).
//!
//! Each canvas resolves the requested family to a face (`resolved_face_name`) and silently falls
//! back along its candidate chain. [`fallback_notice`] compares the two so the status line can say
//! so, e.g. `font 'Iosevka' not installed, using Menlo`.

use crate::pane::typography::FontFamilyPreset;

/// Generic system faces every platform's chain ends in. Landing on one of these when something
/// else was asked for means the request was not found.
const GENERIC_FACES: &[&str] = &[
    "SF Mono",
    "Menlo",
    "Monaco",
    "Andale Mono",
    "Courier New",
    "Consolas",
    "Lucida Console",
    "DejaVu Sans Mono",
    "Liberation Mono",
    "Noto Sans Mono",
    "Ubuntu Mono",
    "monospace",
];

/// Lowercased family name with spacing and punctuation dropped (`JetBrains Mono` == `JetBrainsMono`).
fn norm(name: &str) -> String {
    name.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

fn same_face(a: &str, b: &str) -> bool {
    let (a, b) = (norm(a), norm(b));
    !a.is_empty() && !b.is_empty() && (a == b || a.starts_with(&b) || b.starts_with(&a))
}

fn is_generic(name: &str) -> bool {
    GENERIC_FACES.iter().any(|g| same_face(g, name) && norm(g) == norm(name))
}

/// `Some(text)` when `requested` was asked for but the canvas resolved to a different `resolved`
/// face, `None` when the request was honoured (or there is nothing to compare).
pub fn fallback_notice(requested: &str, resolved: &str) -> Option<String> {
    let (req, got) = (requested.trim(), resolved.trim());
    if req.is_empty() || got.is_empty() || same_face(req, got) {
        return None;
    }
    if let Some(preset) = FontFamilyPreset::from_name(req)
        && preset.candidate_os_font_faces().into_iter().any(|c| !is_generic(c) && same_face(c, got))
    {
        return None;
    }
    Some(format!("font '{req}' not installed, using {got}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn honoured_request_has_no_notice() {
        assert_eq!(fallback_notice("Menlo", "Menlo"), None);
        assert_eq!(fallback_notice("JetBrains Mono", "JetBrainsMono"), None);
        assert_eq!(fallback_notice("  menlo ", "Menlo"), None);
    }

    #[test]
    fn missing_font_names_both_faces() {
        assert_eq!(
            fallback_notice("Iosevka Fancy", "Menlo").as_deref(),
            Some("font 'Iosevka Fancy' not installed, using Menlo")
        );
    }

    #[test]
    fn preset_resolving_to_a_generic_face_is_a_fallback() {
        assert!(fallback_notice("JetBrains Mono", "Menlo").is_some());
        assert_eq!(fallback_notice("JetBrains Mono", "JetBrainsMono Nerd Font"), None);
    }

    #[test]
    fn empty_inputs_are_silent() {
        assert_eq!(fallback_notice("", "Menlo"), None);
        assert_eq!(fallback_notice("Iosevka", ""), None);
    }
}
