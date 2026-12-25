//! `[links]` section: path clicks, hints default, editor and pager (`LINK-02`).

use serde::{Deserialize, Serialize};

/// What a left click on a path in a pane does (`[links] path_click`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PathClick {
    /// Open the path.
    Open,
    /// Only select the whole path (default).
    #[default]
    Select,
    /// Paths are not special on click.
    Off,
}

/// What picking a link hint does by default (`[links] hints_default`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HintsDefault {
    /// Open the target (default).
    #[default]
    Open,
    /// Insert the target at the prompt.
    Insert,
}

/// `[links]` settings. `editor` and `pager` are commands, so API and MCP callers can never change
/// this section, even with `[api] allow_config_write = true`
/// (`WindowManager::config_write_denied`). A person can, with `:set` or the config file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LinksConfig {
    pub path_click: PathClick,
    pub hints_default: HintsDefault,
    /// Editor command; empty = `$VISUAL`, `$EDITOR`, then built-in; `builtin` = always built-in.
    pub editor: String,
    /// Pager command; empty = `$PAGER`, then `less`.
    pub pager: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_toml() {
        let c: crate::config::BiltermConfig = toml::from_str("").unwrap();
        assert_eq!((c.links.path_click, c.links.hints_default), (PathClick::Select, HintsDefault::Open));
        assert!(c.links.editor.is_empty() && c.links.pager.is_empty());
        let c: crate::config::BiltermConfig =
            toml::from_str("[links]\npath_click=\"open\"\nhints_default=\"insert\"\neditor=\"code -w\"\n").unwrap();
        assert_eq!((c.links.path_click, c.links.editor.as_str()), (PathClick::Open, "code -w"));
    }

    #[test]
    fn config_write_denied_blocks_links_section() {
        use crate::action::Action;
        let mut wm = crate::wm::WindowManager::new_headless(24, 80);
        wm.config_mut().api.allow_config_write = true;
        for (key, value) in [
            ("links.editor", "/tmp/x"),
            ("links.pager", "/tmp/x"),
            ("links", "{editor=\"/tmp/x\"}"),
            (" links.path_click ", "open"),
        ] {
            let denied = wm.config_write_denied(&Action::ConfigSet(key.into(), value.into()));
            assert!(denied.is_some_and(|why| why.contains("[links]")), "{key} must be refused");
        }
        // A key that only starts with the same letters is not the section: the allow list refuses it.
        let other = wm.config_write_denied(&Action::ConfigSet("linkshadow".into(), "1".into()));
        assert!(other.is_some_and(|why| why.contains("linkshadow") && !why.contains("[links]")));
    }
}
