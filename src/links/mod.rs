//! Link and path opening (Phase 72.1). Pure: imports nothing from `wm`, `pane`, `ui` or `api`.

pub mod editor;
pub mod fileurl;
pub mod path;
pub mod safety;

/// Invisible or direction-changing: not seen on screen, yet part of a path or URL.
pub fn is_hidden_char(c: char) -> bool {
    matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}')
}

/// What to do with a path (`Action::OpenPath`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenHow {
    /// Chosen from the file's class.
    Default,
    Editor,
    Pager,
    App,
    Reveal,
    NewPaneHere,
    Copy,
    Insert,
}

impl OpenHow {
    const WORDS: [(Self, &'static str); 8] = [
        (Self::Default, "default"),
        (Self::Editor, "editor"),
        (Self::Pager, "pager"),
        (Self::App, "app"),
        (Self::Reveal, "reveal"),
        (Self::NewPaneHere, "here"),
        (Self::Copy, "copy"),
        (Self::Insert, "insert"),
    ];

    /// The verb as `:open-path` spells it.
    pub fn parse(word: &str) -> Option<Self> {
        Self::WORDS.iter().find(|(_, w)| *w == word).map(|(how, _)| *how)
    }

    pub fn as_str(self) -> &'static str {
        Self::WORDS.iter().find(|(how, _)| *how == self).map_or("default", |(_, w)| w)
    }
}

/// What picking a link hint does by default (`[links] hints_default`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HintsDefault {
    /// Open the target (default).
    #[default]
    Open,
    /// Insert the target at the prompt.
    Insert,
}

/// What a clickable span points at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkTarget {
    Url(String),
    Path { raw: String, line: Option<u32>, col: Option<u32> },
}

/// A link on the canvas: inclusive `(row, col)` viewport cells in reading order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkSpan {
    pub start: (u16, u16),
    pub end: (u16, u16),
    pub target: LinkTarget,
}
