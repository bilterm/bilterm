//! Link hit test over the visible viewport: a URL or a local path under a cell.

use std::cell::RefCell;
use std::collections::HashMap;

use crate::links::path::{PathRef, path_at};
use crate::links::{LinkSpan, LinkTarget};
use crate::vt::VtParser;
use crate::vt::url_detect::{Glyph, RowText, UrlSpan, find_urls, logical_lines, url_span_at};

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
        // An explicit `OSC 8` hyperlink on the cell takes priority over the text below.
        if let Some(span) = self.osc8.span_at(self.is_alternate_screen(), self.parser.screen(), row, col) {
            return Some(span);
        }
        let rows = self.visible_row_texts();
        if let Some(u) = url_span_at(&rows, row, col) {
            return Some(LinkSpan { start: u.start, end: u.end, target: LinkTarget::Url(u.url) });
        }
        path_span_at(&rows, row, col, exists)
    }
}

fn spans_overlap(a_start: (u16, u16), a_end: (u16, u16), b_start: (u16, u16), b_end: (u16, u16)) -> bool {
    a_start <= b_end && b_start <= a_end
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
        let osc8 = self.osc8.visible_spans(self.is_alternate_screen(), self.parser.screen());
        let rows = self.visible_row_texts();
        let urls: Vec<UrlSpan> = find_urls(&rows)
            .into_iter()
            .filter(|u| !osc8.iter().any(|s| spans_overlap(u.start, u.end, s.start, s.end)))
            .collect();
        let mut occupied: Vec<UrlSpan> = urls.clone();
        occupied.extend(osc8.iter().map(|s| UrlSpan { start: s.start, end: s.end, url: String::new() }));
        let mut spans = osc8;
        spans.extend(urls.iter().map(|u| LinkSpan {
            start: u.start,
            end: u.end,
            target: LinkTarget::Url(u.url.clone()),
        }));
        path_spans(&rows, &occupied, &exists, &mut spans);
        spans.sort_by_key(|s| s.start);
        spans
    }
}

/// Appends the path spans of `rows` to `spans` and returns how many cells were probed.
///
/// A probe costs more the further into a long word it is, so the work is bounded: a word is left
/// after `MAX_WORD_MISSES` cells that start no span, and a scan stops after `MAX_SCAN_PROBES`.
/// Only for such words can this differ from [`VtParser::link_span_at`].
fn path_spans(rows: &[RowText], urls: &[UrlSpan], exists: &dyn Fn(&PathRef) -> bool, spans: &mut Vec<LinkSpan>) -> usize {
    let mut probes = 0;
    for line in logical_lines(rows) {
        let line = Line::new(line);
        let (mut i, mut misses) = (0, 0);
        // The word being walked: the glyph where it ends and whether it is too long for a path.
        let mut word = (0, false);
        while i < line.glyphs.len() && probes < MAX_SCAN_PROBES {
            let g = &line.glyphs[i];
            if g.text.chars().all(char::is_whitespace) {
                (i, misses) = (i + 1, 0);
                continue;
            }
            // Measured once per word, so a long word costs its length and not its length squared.
            if i >= word.0 {
                word = line.word_at(i);
            }
            // A word that is too long for a path, or keeps missing, is left in one step.
            if word.1 {
                i = word.0;
                continue;
            }
            if misses >= MAX_WORD_MISSES {
                while i < line.glyphs.len() && !line.glyphs[i].text.chars().all(char::is_whitespace) {
                    i += 1;
                }
                continue;
            }
            // A URL has priority.
            if urls.iter().any(|u| u.contains(g.row, g.col)) {
                i += 1;
                continue;
            }
            probes += 1;
            match line.probe(i, exists) {
                Probe::Hit(span) => {
                    while i < line.glyphs.len() && (line.glyphs[i].row, line.glyphs[i].col) <= span.end {
                        i += 1;
                    }
                    spans.push(span);
                }
                // The path starts further on (a long Java frame): go there.
                Probe::Ahead(next) => (i, misses) = (next.max(i + 1), misses + 1),
                Probe::Miss => (i, misses) = (i + 1, misses + 1),
            }
        }
    }
    probes
}

/// Cells of one word that may miss before the rest of the word is left.
const MAX_WORD_MISSES: usize = 64;

/// Most cells one screen scan probes.
const MAX_SCAN_PROBES: usize = 65_536;

enum Probe {
    Hit(LinkSpan),
    /// Nothing here; the path of this word starts at this glyph.
    Ahead(usize),
    Miss,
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

    /// The glyph where the word under glyph `at` ends, and whether that word is too long for a path.
    fn word_at(&self, at: usize) -> (usize, bool) {
        let b = self.offsets[at];
        let start = self.text[..b].rfind(char::is_whitespace).unwrap_or(0);
        let end = self.text[b..].find(char::is_whitespace).map_or(self.text.len(), |n| b + n);
        let end_glyph = self.offsets.partition_point(|&o| o < end).max(at + 1);
        (end_glyph, end - start > MAX_WORD)
    }

    /// The path under glyph `at`, if `exists` accepts it.
    fn path_span(&self, at: usize, exists: &dyn Fn(&PathRef) -> bool) -> Option<LinkSpan> {
        match self.probe(at, exists) {
            Probe::Hit(span) => Some(span),
            _ => None,
        }
    }

    fn probe(&self, at: usize, exists: &dyn Fn(&PathRef) -> bool) -> Probe {
        let clicked = self.offsets[at];
        let Some((start, end, path)) = path_at(&self.text, clicked) else { return Probe::Miss };
        if start > clicked {
            return Probe::Ahead(self.offsets.partition_point(|&o| o <= start) - 1);
        }
        // `path_at` also answers for a position next to the path; a click there must not open it.
        if end <= clicked || !exists(&path) {
            return Probe::Miss;
        }
        // The glyph that holds byte `b` of the text.
        let glyph = |b: usize| &self.glyphs[self.offsets.partition_point(|&o| o <= b) - 1];
        let (first, last) = (glyph(start), glyph(end - 1));
        Probe::Hit(LinkSpan {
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
                LinkTarget::Osc8 { uri, .. } => uri.clone(),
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

    #[test]
    fn words_of_separators_cost_a_bounded_number_of_probes() {
        let word = format!("./a{}", ":".repeat(4000));
        let mut vt = VtParser::new(64, 200, 0);
        vt.process(format!("{word} {word} {word}").as_bytes());
        let started = std::time::Instant::now();
        for found in [true, false] {
            let mut spans = Vec::new();
            let probes = path_spans(&vt.visible_row_texts(), &[], &|_| found, &mut spans);
            assert!(probes <= 3 * (MAX_WORD_MISSES + 1), "{probes}");
            assert_eq!(spans.len(), if found { 3 } else { 0 });
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(60), "{:?}", started.elapsed());
    }

    #[test]
    fn a_word_too_long_for_a_path_costs_no_probe_and_the_next_word_is_scanned() {
        let long = "x".repeat(MAX_WORD + 40);
        let mut vt = VtParser::new(64, 200, 0);
        vt.process(format!("{long} src/x.rs {long}").as_bytes());
        let mut spans = Vec::new();
        let probes = path_spans(&vt.visible_row_texts(), &[], &|r| r.raw == "src/x.rs", &mut spans);
        assert_eq!((probes, spans.len()), (1, 1));
    }

    #[test]
    fn one_scan_probes_at_most_its_budget() {
        let mut vt = VtParser::new(400, 200, 0);
        vt.process("abcdefg ".repeat(9999).as_bytes());
        let probes = path_spans(&vt.visible_row_texts(), &[], &|_| true, &mut Vec::new());
        assert_eq!(probes, MAX_SCAN_PROBES);
    }

    #[test]
    fn a_long_java_frame_is_still_found_by_the_scan() {
        let frame = format!("{}.run(Foo.java:12)", "org.example.".repeat(12));
        let mut vt = VtParser::new(4, 200, 0);
        vt.process(frame.as_bytes());
        assert_eq!(vt.visible_link_spans(&|_| true).len(), 1);
    }
}
