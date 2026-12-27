//! Link hit test over the visible viewport: a URL or a local path under a cell.

use std::cell::RefCell;
use std::collections::HashMap;

use crate::links::path::{PathRef, path_at};
use crate::links::{LinkSpan, LinkTarget};
use crate::vt::VtParser;
use crate::vt::url_detect::{Glyph, RowText, find_urls, logical_lines, url_span_at};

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

impl VtParser {
    /// Every link on the visible viewport, in reading order: the cells of each span are exactly
    /// those [`VtParser::link_span_at`] hits with its target.
    pub fn visible_link_spans(&self, exists: &dyn Fn(&PathRef) -> bool) -> Vec<LinkSpan> {
        // Each lookup touches the file system: ask once per name, and about `MAX_PROBES` names.
        let seen = RefCell::new(HashMap::<String, bool>::new());
        let exists = |p: &PathRef| {
            let mut seen = seen.borrow_mut();
            if let Some(&known) = seen.get(&p.raw) {
                return known;
            }
            let found = seen.len() < MAX_PROBES && exists(p);
            if seen.len() < MAX_PROBES {
                seen.insert(p.raw.clone(), found);
            }
            found
        };
        let rows = self.visible_row_texts();
        let urls = find_urls(&rows);
        let mut spans: Vec<LinkSpan> = urls
            .iter()
            .map(|u| LinkSpan { start: u.start, end: u.end, target: LinkTarget::Url(u.url.clone()) })
            .collect();
        for line in logical_lines(&rows) {
            let line = Line::new(line);
            let mut i = 0;
            while i < line.glyphs.len() {
                let cell = (line.glyphs[i].row, line.glyphs[i].col);
                // A URL has priority; a word too long for a path is not probed cell by cell.
                let skip = urls.iter().any(|u| u.contains(cell.0, cell.1)) || line.word_too_long(i);
                match if skip { None } else { line.path_span(i, &exists) } {
                    Some(span) => {
                        while i < line.glyphs.len() && (line.glyphs[i].row, line.glyphs[i].col) <= span.end {
                            i += 1;
                        }
                        spans.push(span);
                    }
                    None => i += 1,
                }
            }
        }
        spans.sort_by_key(|s| s.start);
        spans
    }
}

/// Most names one screen scan looks up.
const MAX_PROBES: usize = 256;

/// Longest whitespace-free word scanned for a path (`PATH_MAX` plus a position).
const MAX_WORD: usize = 4160;

/// A logical (soft-wrap joined) line and the byte offset of each glyph in its text.
struct Line<'a> {
    glyphs: Vec<Glyph<'a>>,
    text: String,
    offsets: Vec<usize>,
}

impl<'a> Line<'a> {
    fn new(glyphs: Vec<Glyph<'a>>) -> Self {
        let mut text = String::new();
        let mut offsets = Vec::with_capacity(glyphs.len());
        for g in &glyphs {
            offsets.push(text.len());
            text.push_str(g.text);
        }
        Self { glyphs, text, offsets }
    }

    fn word_too_long(&self, at: usize) -> bool {
        let b = self.offsets[at];
        let start = self.text[..b].rfind(char::is_whitespace).unwrap_or(0);
        let end = self.text[b..].find(char::is_whitespace).map_or(self.text.len(), |n| b + n);
        end - start > MAX_WORD
    }

    /// The path under glyph `at`, if `exists` accepts it.
    fn path_span(&self, at: usize, exists: &dyn Fn(&PathRef) -> bool) -> Option<LinkSpan> {
        let clicked = self.offsets[at];
        let (start, end, path) = path_at(&self.text, clicked)?;
        // `path_at` also answers for a position next to the path; a click there must not open it.
        if !(start..end).contains(&clicked) || !exists(&path) {
            return None;
        }
        // The glyph that holds byte `b` of the text.
        let glyph = |b: usize| &self.glyphs[self.offsets.partition_point(|&o| o <= b) - 1];
        let (first, last) = (glyph(start), glyph(end.checked_sub(1)?));
        Some(LinkSpan {
            start: (first.row, first.col),
            end: (last.row, last.last_col),
            target: LinkTarget::Path { raw: path.raw, line: path.line, col: path.col },
        })
    }
}

/// The path under `(row, col)`.
fn path_span_at(
    rows: &[RowText],
    row: u16,
    col: u16,
    exists: &dyn Fn(&PathRef) -> bool,
) -> Option<LinkSpan> {
    let under = |g: &Glyph<'_>| g.row == row && (g.col..=g.last_col).contains(&col);
    let line = logical_lines(rows).into_iter().find(|l| l.iter().any(under))?;
    let at = line.iter().position(under)?;
    Line::new(line).path_span(at, exists)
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

    #[test]
    fn visible_link_spans_agrees_with_link_span_at_on_every_cell() {
        let mut vt = VtParser::new(12, 40, 100);
        vt.process(
            concat!(
                "see https://example.com/a?b=1 now\r\n",
                "at src/lib.rs:12:7: error\r\n",
                "go https://example.com/a/very/long/path/that/wraps/around ok\r\n",
                "(\"src/wm/mod.rs\") and [docs/a.md]\r\n",
                "main.rs:42 gone/nope.rs done\r\n",
            )
            .as_bytes(),
        );
        let exists = |p: &PathRef| p.raw != "gone/nope.rs";
        let spans = vt.visible_link_spans(&exists);
        let found: Vec<String> = spans
            .iter()
            .map(|s| match &s.target {
                LinkTarget::Url(u) => u.clone(),
                LinkTarget::Path { raw, .. } => raw.clone(),
            })
            .collect();
        assert_eq!(
            found,
            [
                "https://example.com/a?b=1",
                "src/lib.rs",
                "https://example.com/a/very/long/path/that/wraps/around",
                "src/wm/mod.rs",
                "docs/a.md",
                "main.rs",
            ]
        );
        assert!(spans.iter().any(|s| s.end.0 > s.start.0), "one span wraps");
        for row in 0..12u16 {
            for col in 0..40u16 {
                let want = spans.iter().find(|s| s.start <= (row, col) && (row, col) <= s.end);
                assert_eq!(vt.link_span_at(row, col, &exists).as_ref(), want, "({row}, {col})");
            }
        }
    }

    #[test]
    fn the_screen_scan_looks_up_a_bounded_number_of_paths() {
        let mut vt = VtParser::new(60, 120, 0);
        let text: String = (0..600).map(|i| format!("d/f{i:04}.rs ")).collect();
        vt.process(text.as_bytes());
        let probes = std::cell::Cell::new(0);
        let spans = vt.visible_link_spans(&|_| {
            probes.set(probes.get() + 1);
            true
        });
        assert_eq!((probes.get(), spans.len()), (MAX_PROBES, MAX_PROBES));
    }
}
