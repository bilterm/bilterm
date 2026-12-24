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

/// `[links]` settings. `editor` and `pager` are commands, so they are file-only settings and are
/// deliberately absent from the `:set` key table.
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
}
