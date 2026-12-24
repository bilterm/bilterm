//! Link hit test over the visible viewport: a URL or a local path under a cell.

use crate::links::path::{PathRef, path_at};
use crate::links::{LinkSpan, LinkTarget};
use crate::vt::VtParser;
use crate::vt::url_detect::{Glyph, RowText, logical_lines, url_span_at};

impl VtParser {
    /// The link under viewport cell `(row, col)`: a URL, else a path that `exists` accepts.
    /// A path is a hit only when the cell is on it: text after it (`src/a.rs:12:let x`) and
    /// brackets or quotes around it are not.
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
    // `path_at` also answers for a position next to the path; a click there must not open it.
    if !(start..end).contains(&clicked) || !exists(&path) {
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
    fn a_path_span_always_holds_the_queried_cell() {
        for line in ["src/a.rs:12:let x = 1;", "(src/a.rs). \"src/b.rs\", line 3", "at src/a.rs:12:7: done"] {
            let mut vt = VtParser::new(4, 60, 100);
            vt.process(format!("{line}\r\n").as_bytes());
            let mut hits = 0;
            for col in 0..60u16 {
                if let Some(s) = vt.link_span_at(0, col, &|_| true) {
                    assert!(s.start <= (0, col) && (0, col) <= s.end, "{line:?} col {col}: {s:?}");
                    hits += 1;
                }
            }
            assert!(hits > 0, "{line:?} has a path");
        }
        let mut vt = VtParser::new(4, 60, 100);
        vt.process(b"src/a.rs:12:let x\r\n");
        assert!(vt.link_span_at(0, 4, &|_| true).is_some(), "on the path");
        assert!(vt.link_span_at(0, 13, &|_| true).is_none(), "on `let`, after the path");
    }

    #[test]
    fn out_of_range_and_empty_cells_are_not_links() {
        let mut vt = VtParser::new(4, 60, 100);
        vt.process(b"src/a.rs\r\n");
        for (row, col) in [(0, 59), (0, 60), (0, 500), (1, 0), (3, 10), (4, 0), (900, 900)] {
            assert!(vt.link_span_at(row, col, &|_| true).is_none(), "({row}, {col})");
        }
    }

    #[test]
    fn wrapped_path_is_found_whole() {
        let mut vt = VtParser::new(4, 10, 100);
        vt.process(b"x src/abcdefgh.rs:3\r\n");
        let s = vt.link_span_at(1, 1, &|_| true).unwrap();
        assert_eq!((s.start, s.end.0), ((0, 2), 1));
    }
}
