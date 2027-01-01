//! Link and path opening (Phase 72.1). Pure: imports nothing from `wm`, `pane`, `ui` or `api`.

pub mod apps;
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
    /// Let the user choose the application.
    With,
    Reveal,
    NewPaneHere,
    Copy,
    Insert,
}

impl OpenHow {
    const WORDS: [(Self, &'static str); 9] = [
        (Self::Default, "default"),
        (Self::Editor, "editor"),
        (Self::Pager, "pager"),
        (Self::App, "app"),
        (Self::With, "with"),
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

/// Whether an `OSC 8` hyperlink's visible text matches its real URI closely enough
/// that a left click may navigate directly instead of opening the link menu first.
pub fn osc8_text_matches_uri(text: &str, uri: &str) -> bool {
    let t = text.trim();
    let u = uri.trim();
    !t.is_empty() && t.eq_ignore_ascii_case(u)
}

/// What a clickable span points at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkTarget {
    Url(String),
    Path { raw: String, line: Option<u32>, col: Option<u32> },
    /// Explicit `OSC 8` hyperlink carrying both the real destination URI and the displayed text.
    Osc8 { uri: String, text: String },
}

/// A link on the canvas: inclusive `(row, col)` viewport cells in reading order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkSpan {
    pub start: (u16, u16),
    pub end: (u16, u16),
    pub target: LinkTarget,
}
