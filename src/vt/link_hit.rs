//! Link hit test over the visible viewport: a URL or a local path under a cell.

use crate::links::path::{PathRef, path_at};
use crate::links::{LinkSpan, LinkTarget};
use crate::vt::VtParser;
use crate::vt::url_detect::{Glyph, RowText, logical_lines, url_span_at};

impl VtParser {
    /// The link under viewport cell `(row, col)`: a URL, else a path that `exists` accepts.
    /// A position after the path may leave `(row, col)` just outside the span, see [`path_at`].
    pub fn link_span_at(
        &self,
        row: u16,
        col: u16,
        exists: &dyn Fn(&PathRef) -> bool,
    ) -> Option<LinkSpan> {
        let rows = self.visible_row_texts();
        // `Osc8` slot: an explicit hyperlink on the cell takes priority over the text below.
        if let Some(u) = url_span_at(&rows, row, col) {
            return Some(LinkSpan { start: u.start, end: u.end, target: LinkTarget::Url(u.url) });
        }
        path_span_at(&rows, row, col, exists)
    }
}

/// The path under `(row, col)` on the logical (soft-wrap joined) line.
fn path_span_at(
    rows: &[RowText],
    row: u16,
    col: u16,
    exists: &dyn Fn(&PathRef) -> bool,
) -> Option<LinkSpan> {
    let under = |g: &Glyph<'_>| g.row == row && (g.col..=g.last_col).contains(&col);
    let line = logical_lines(rows).into_iter().find(|l| l.iter().any(under))?;
    let mut text = String::new();
    let mut offsets = Vec::with_capacity(line.len());
    for g in &line {
        offsets.push(text.len());
        text.push_str(g.text);
    }
    let clicked = offsets[line.iter().position(under)?];
    let (start, end, path) = path_at(&text, clicked)?;
    if !exists(&path) {
        return None;
    }
    // The glyph that holds byte `b` of `text`.
    let glyph = |b: usize| &line[offsets.partition_point(|&o| o <= b) - 1];
    let (first, last) = (glyph(start), glyph(end.checked_sub(1)?));
    Some(LinkSpan {
        start: (first.row, first.col),
        end: (last.row, last.last_col),
        target: LinkTarget::Path { raw: path.raw, line: path.line, col: path.col },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::links::LinkTarget;

    #[test]
    fn url_wins_over_path_and_path_needs_the_predicate() {
        let mut vt = VtParser::new(4, 60, 100);
        vt.process(b"https://a.b/src/x.rs src/x.rs:9 gone/y.rs\r\n");
        let yes = |r: &PathRef| r.raw == "src/x.rs";
        assert!(matches!(vt.link_span_at(0, 3, &yes).unwrap().target, LinkTarget::Url(_)));
        let s = vt.link_span_at(0, 23, &yes).unwrap();
        assert_eq!(s.target, LinkTarget::Path { raw: "src/x.rs".into(), line: Some(9), col: None });
        assert!(vt.link_span_at(0, 33, &yes).is_none());
    }

    #[test]
    fn wrapped_path_is_found_whole() {
        let mut vt = VtParser::new(4, 10, 100);
        vt.process(b"x src/abcdefgh.rs:3\r\n");
        let s = vt.link_span_at(1, 1, &|_| true).unwrap();
        assert_eq!((s.start, s.end.0), ((0, 2), 1));
    }
}
