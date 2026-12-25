//! Clickable-URL detection on the visible canvas (`URL-01`).
//!
//! Pure functions over a row model so they are testable without a terminal: soft-wrapped rows are
//! joined into one logical line first, so a URL that wraps across rows is found whole and its span
//! covers every row it touches. Only `http`, `https`, `file` and `mailto` URLs are recognised.
//! Trailing sentence punctuation and unbalanced closing brackets are trimmed (`(see https://x/y).`
//! yields `https://x/y`, while `https://en.wikipedia.org/wiki/Rust_(language)` keeps its paren).

use super::VtParser;

/// Schemes recognised on screen (matched case-insensitively).
const SCHEMES: [&str; 4] = ["https://", "http://", "file://", "mailto:"];

/// One visible row: the grapheme of each column (`""` for the right half of a wide character)
/// and whether the row soft-wraps into the next one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RowText {
    pub cells: Vec<String>,
    pub wrapped: bool,
}

impl RowText {
    /// Test/helper constructor: one ASCII character per column.
    pub fn from_ascii(text: &str, wrapped: bool) -> Self {
        Self { cells: text.chars().map(|c| c.to_string()).collect(), wrapped }
    }
}

/// A URL on the canvas. `start` and `end` are inclusive `(row, col)` viewport cells in reading
/// order; for a wrapped URL `end.0 > start.0`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UrlSpan {
    pub start: (u16, u16),
    pub end: (u16, u16),
    pub url: String,
}

impl UrlSpan {
    /// `true` when viewport cell `(row, col)` lies inside the span.
    pub fn contains(&self, row: u16, col: u16) -> bool {
        (row, col) >= self.start && (row, col) <= self.end
    }
}

/// A grapheme of a logical line and the cell it came from (`last_col` covers a wide character).
pub(super) struct Glyph<'a> {
    pub(super) text: &'a str,
    pub(super) row: u16,
    pub(super) col: u16,
    pub(super) last_col: u16,
}

/// `true` for a character that may appear inside an on-screen URL.
fn is_url_char(g: &str) -> bool {
    let mut chars = g.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else { return false };
    c.is_ascii_graphic() && !matches!(c, '<' | '>' | '"' | '`' | '{' | '}' | '|' | '\\' | '^')
}

/// Logical lines: runs of rows joined while the previous row soft-wraps.
pub(super) fn logical_lines(rows: &[RowText]) -> Vec<Vec<Glyph<'_>>> {
    let mut lines = Vec::new();
    let mut cur: Vec<Glyph<'_>> = Vec::new();
    for (r, row) in rows.iter().enumerate() {
        let r = r as u16;
        for (c, cell) in row.cells.iter().enumerate() {
            let c = c as u16;
            if cell.is_empty() {
                // Right half of a wide character: widen the previous glyph.
                if let Some(last) = cur.last_mut().filter(|g| g.row == r) {
                    last.last_col = c;
                    continue;
                }
            }
            let text = if cell.is_empty() { " " } else { cell.as_str() };
            cur.push(Glyph { text, row: r, col: c, last_col: c });
        }
        if !row.wrapped {
            lines.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}

/// Scheme length when a recognised scheme starts at glyph `i` on a word boundary.
fn scheme_at(line: &[Glyph<'_>], i: usize) -> Option<usize> {
    if i > 0 && line[i - 1].text.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    SCHEMES.iter().find_map(|s| {
        let n = s.len();
        let matches = line.len() >= i + n
            && line[i..i + n].iter().zip(s.chars()).all(|(g, sc)| {
                let mut it = g.text.chars();
                matches!((it.next(), it.next()), (Some(c), None) if c.eq_ignore_ascii_case(&sc))
            });
        matches.then_some(n)
    })
}

/// Drops trailing punctuation and unbalanced closing brackets from `url[..len]`.
fn trimmed_len(url: &[&str]) -> usize {
    let mut len = url.len();
    loop {
        let Some(&last) = url[..len].last() else { return 0 };
        let count = |s: &str| url[..len].iter().filter(|g| **g == s).count();
        let drop = match last {
            "." | "," | ";" | ":" | "!" | "?" | "'" | "*" => true,
            ")" => count("(") < count(")"),
            "]" => count("[") < count("]"),
            _ => false,
        };
        if !drop {
            return len;
        }
        len -= 1;
    }
}

/// Every URL on the visible rows, in reading order.
pub fn find_urls(rows: &[RowText]) -> Vec<UrlSpan> {
    let mut out = Vec::new();
    for line in logical_lines(rows) {
        let mut i = 0;
        while i < line.len() {
            let Some(scheme_len) = scheme_at(&line, i) else {
                i += 1;
                continue;
            };
            let mut j = i;
            while j < line.len() && is_url_char(line[j].text) {
                j += 1;
            }
            let texts: Vec<&str> = line[i..j].iter().map(|g| g.text).collect();
            let len = trimmed_len(&texts);
            if len > scheme_len {
                let first = &line[i];
                let last = &line[i + len - 1];
                out.push(UrlSpan {
                    start: (first.row, first.col),
                    end: (last.row, last.last_col),
                    url: texts[..len].concat(),
                });
            }
            i = j.max(i + 1);
        }
    }
    out
}

/// The URL whose span contains viewport cell `(row, col)`.
pub fn url_span_at(rows: &[RowText], row: u16, col: u16) -> Option<UrlSpan> {
    find_urls(rows).into_iter().find(|u| u.contains(row, col))
}

impl VtParser {
    /// The visible viewport as [`RowText`] rows (soft-wrap flags included).
    pub fn visible_row_texts(&self) -> Vec<RowText> {
        let screen = self.parser.screen();
        let (rows, cols) = screen.size();
        (0..rows)
            .map(|r| RowText {
                cells: (0..cols)
                    .map(|c| match screen.cell(r, c) {
                        Some(cell) if cell.is_wide_continuation() => String::new(),
                        Some(cell) if cell.has_contents() => cell.contents().to_string(),
                        _ => " ".to_string(),
                    })
                    .collect(),
                wrapped: screen.row_wrapped(r),
            })
            .collect()
    }

    /// The URL (with its full, possibly wrapped, extent) under viewport cell `(row, col)` (`URL-01`).
    pub fn url_span_at(&self, row: u16, col: u16) -> Option<UrlSpan> {
        url_span_at(&self.visible_row_texts(), row, col)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(lines: &[(&str, bool)]) -> Vec<RowText> {
        lines.iter().map(|(t, w)| RowText::from_ascii(t, *w)).collect()
    }

    fn one(text: &str) -> Vec<String> {
        find_urls(&rows(&[(text, false)])).into_iter().map(|u| u.url).collect()
    }

    #[test]
    fn finds_each_scheme_and_ignores_others() {
        assert_eq!(one("see https://a.example/x?q=1 now"), ["https://a.example/x?q=1"]);
        assert_eq!(one("http://h/p"), ["http://h/p"]);
        assert_eq!(one("open file:///tmp/a.txt"), ["file:///tmp/a.txt"]);
        assert_eq!(one("mail mailto:me@x.org."), ["mailto:me@x.org"]);
        assert_eq!(one("HTTPS://UP.CASE/x"), ["HTTPS://UP.CASE/x"]);
        assert!(one("ftp://x javascript:alert(1) data:text/html,hi").is_empty());
        assert!(one("https:// alone").is_empty());
        assert!(one("xhttps://glued.example").is_empty(), "scheme must start on a word boundary");
    }

    #[test]
    fn trims_trailing_punctuation_and_unbalanced_brackets() {
        assert_eq!(one("(see https://a.b/c)."), ["https://a.b/c"]);
        assert_eq!(one("https://a.b/c, and"), ["https://a.b/c"]);
        assert_eq!(one("'https://a.b/c'"), ["https://a.b/c"]);
        assert_eq!(one("[https://a.b/c]"), ["https://a.b/c"]);
        assert_eq!(one("<https://a.b/c>"), ["https://a.b/c"]);
        assert_eq!(one("\"https://a.b/c\""), ["https://a.b/c"]);
        assert_eq!(
            one("https://en.wikipedia.org/wiki/Rust_(language) ok"),
            ["https://en.wikipedia.org/wiki/Rust_(language)"]
        );
        assert_eq!(one("(https://w/x_(y))"), ["https://w/x_(y)"]);
        assert_eq!(one("https://a.b/c?x=1&y=2#frag!"), ["https://a.b/c?x=1&y=2#frag"]);
    }

    #[test]
    fn finds_several_urls_on_one_row() {
        assert_eq!(one("https://a.b/1 http://c.d/2"), ["https://a.b/1", "http://c.d/2"]);
    }

    #[test]
    fn wrapped_url_spans_rows_and_is_found_from_any_cell() {
        // 10 columns; the URL starts at col 4 of row 0 and continues on rows 1 and 2.
        let r = rows(&[("go https:/", true), ("/example.c", true), ("om/a/b end", false)]);
        let spans = find_urls(&r);
        assert_eq!(spans.len(), 1);
        let s = &spans[0];
        assert_eq!(s.url, "https://example.com/a/b");
        assert_eq!(s.start, (0, 3));
        assert_eq!(s.end, (2, 5));
        for (row, col) in [(0, 3), (0, 9), (1, 0), (1, 9), (2, 0), (2, 5)] {
            assert_eq!(url_span_at(&r, row, col).map(|u| u.url).as_deref(), Some("https://example.com/a/b"));
        }
        assert!(url_span_at(&r, 0, 2).is_none());
        assert!(url_span_at(&r, 2, 6).is_none());
    }

    #[test]
    fn unwrapped_rows_do_not_join() {
        let r = rows(&[("https://a.", false), ("b/c", false)]);
        assert_eq!(find_urls(&r).into_iter().map(|u| u.url).collect::<Vec<_>>(), ["https://a"]);
    }

    #[test]
    fn wide_characters_end_a_url_and_keep_columns() {
        let mut row = RowText::from_ascii("界 https://a.b/c", false);
        // `界` is wide: insert its continuation cell so columns shift by one.
        row.cells.insert(1, String::new());
        let spans = find_urls(&[row]);
        assert_eq!(spans[0].url, "https://a.b/c");
        assert_eq!(spans[0].start, (0, 3));
    }

    #[test]
    fn vt_parser_detects_a_url_wrapped_by_the_terminal() {
        let mut vt = VtParser::new(4, 14, 100);
        vt.process(b"x https://example.com/abc\r\n");
        let span = vt.url_span_at(1, 3).expect("url on wrapped row");
        assert_eq!(span.url, "https://example.com/abc");
        assert_eq!(span.start, (0, 2));
        assert_eq!(span.end, (1, 10));
        assert_eq!(vt.url_span_at(0, 0), None);
    }
}
