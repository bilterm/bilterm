//! Link and path opening (Phase 72.1). Pure: imports nothing from `wm`, `pane`, `ui` or `api`.

pub mod editor;
pub mod fileurl;
pub mod path;
pub mod safety;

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
