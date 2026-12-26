use super::VtParser;
use super::url_detect::{Glyph, UrlSpan, find_urls, logical_lines};
use crate::links::LinkTarget;
use crate::links::path::path_at;

/// Explicit `OSC 8` hyperlink recorded from the terminal stream (`VAL-03`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Osc8Hyperlink {
    pub id: Option<String>,
    pub uri: String,
}

/// Detected clickable URL span on the visible `OutputCanvas` (`VAL-03`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetectedUrl {
    pub row: u16,
    pub start_col: u16,
    pub end_col: u16,
    pub url: String,
}

/// Match location found by `VtParser::search_canvas` across visible screen and scrollback (`VAL-02`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CanvasSearchMatch {
    pub row: u16,
    pub start_col: u16,
    pub end_col: u16,
}

/// Classification of an actionable token detected on the `OutputCanvas` by QuickSelect 3270 Field Hints (`ECO-01`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CanvasHintKind {
    Url,
    Path,
    IpAddr,
    GitSha,
}

/// Actionable token on the `OutputCanvas` with a short alphabetic jump label (`[a]..[z]`, `ECO-01`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CanvasHint {
    pub label: String,
    pub row: u16,
    pub start_col: u16,
    pub end_col: u16,
    pub text: String,
    pub kind: CanvasHintKind,
    /// What the label opens, fixed when it was drawn (`None`: the text is only inserted or copied).
    pub target: Option<LinkTarget>,
}

impl VtParser {
    /// Returns all explicit `OSC 8` hyperlinks recorded in the stream (`VAL-03`).
    pub fn osc8_links(&self) -> &[Osc8Hyperlink] {
        &self.osc8_links
    }

    /// Scans the currently visible viewport grid for `https://`, `http://`, and `file://` URLs (`VAL-03`).
    pub fn detect_visible_urls(&self) -> Vec<DetectedUrl> {
        let (rows, cols) = self.parser.screen().size();
        let mut urls = Vec::new();
        for r in 0..rows {
            let mut row_str = String::with_capacity(usize::from(cols));
            for c in 0..cols {
                let ch = self
                    .parser
                    .screen()
                    .cell(r, c)
                    .map(|cell| cell.contents())
                    .unwrap_or_default();
                if ch.is_empty() {
                    row_str.push(' ');
                } else {
                    row_str.push_str(ch);
                }
            }
            for scheme in ["https://", "http://", "file://"] {
                let mut search_from = 0usize;
                while let Some(rel_idx) = row_str[search_from..].find(scheme) {
                    let start_byte = search_from + rel_idx;
                    let after = &row_str[start_byte..];
                    let raw_len = after
                        .find(|ch: char| {
                            ch.is_whitespace()
                                || matches!(ch, '<' | '>' | '"' | '\'' | '(' | ')' | '[' | ']')
                        })
                        .unwrap_or(after.len());
                    let trimmed =
                        after[..raw_len].trim_end_matches(['.', ',', ';', ':', '!', '?']);
                    if trimmed.len() > scheme.len() {
                        let start_col = row_str[..start_byte].chars().count() as u16;
                        let url_cols = trimmed.chars().count() as u16;
                        urls.push(DetectedUrl {
                            row: r,
                            start_col,
                            end_col: start_col.saturating_add(url_cols).saturating_sub(1),
                            url: trimmed.to_string(),
                        });
                    }
                    search_from = start_byte + raw_len.max(scheme.len());
                }
            }
        }
        urls
    }

    /// Returns the URL at viewport cell `(row, col)` if present (`VAL-03`).
    /// Wrapped URLs are found whole (`URL-01`, [`VtParser::url_span_at`]).
    pub fn url_at(&self, row: u16, col: u16) -> Option<String> {
        self.url_span_at(row, col).map(|u| u.url)
    }

    /// Scans the visible `OutputCanvas` grid for actionable tokens (URLs, file paths, IPv4 addresses,
    /// and Git commit SHAs) and assigns keyboard jump labels (`a`..`z`, `aa`..`az`) (`ECO-01`).
    ///
    /// URLs and paths come from the detectors clicks use (`LINK-03`), so soft-wrapped lines are read
    /// whole. Text only: no path is looked up.
    pub fn detect_visible_hints(&self) -> Vec<CanvasHint> {
        let cols = self.parser.screen().size().1;
        let rows = self.visible_row_texts();
        let urls = find_urls(&rows);
        let mut hints: Vec<CanvasHint> = urls
            .iter()
            .map(|u| CanvasHint {
                label: String::new(),
                row: u.start.0,
                start_col: u.start.1,
                // A wrapped URL is highlighted on its first row.
                end_col: if u.end.0 == u.start.0 { u.end.1 } else { cols.saturating_sub(1) },
                text: u.url.clone(),
                kind: CanvasHintKind::Url,
                target: Some(LinkTarget::Url(u.url.clone())),
            })
            .collect();
        for line in logical_lines(&rows) {
            line_hints(&line, &urls, cols, &mut hints);
        }
        hints.sort_by_key(|h| (h.row, h.start_col));
        for (idx, hint) in hints.iter_mut().enumerate() {
            hint.label = hint_index_to_label(idx);
        }
        hints
    }

    /// Searches the currently visible viewport grid for case-insensitive occurrences of `query` (`VAL-02`).
    pub fn search_canvas(&self, query: &str) -> Vec<CanvasSearchMatch> {
        if query.is_empty() {
            return Vec::new();
        }
        let needle = query.to_ascii_lowercase();
        let needle_cols = needle.chars().count() as u16;
        if needle_cols == 0 {
            return Vec::new();
        }
        let (rows, cols) = self.parser.screen().size();
        let mut matches = Vec::new();
        for r in 0..rows {
            let mut row_chars: Vec<char> = Vec::with_capacity(usize::from(cols));
            for c in 0..cols {
                let ch = self
                    .parser
                    .screen()
                    .cell(r, c)
                    .and_then(|cell| cell.contents().chars().next())
                    .unwrap_or(' ');
                row_chars.push(ch.to_ascii_lowercase());
            }
            let hay: String = row_chars.iter().collect();
            let mut from = 0usize;
            while let Some(pos) = hay[from..].find(&needle) {
                let byte_idx = from + pos;
                let start_col = hay[..byte_idx].chars().count() as u16;
                matches.push(CanvasSearchMatch {
                    row: r,
                    start_col,
                    end_col: start_col.saturating_add(needle_cols).saturating_sub(1),
                });
                from = byte_idx + needle.len().max(1);
            }
        }
        matches
    }

    /// Searches for `query` case-insensitively across scrollback history and active screen (`COPY-02`).
    /// Returns `(abs_row, start_col, end_col)` tuples bounded to at most 10,000 matches.
    pub fn search_history(&mut self, query: &str) -> Vec<(usize, u16, u16)> {
        if query.is_empty() {
            return Vec::new();
        }
        let needle = query.to_ascii_lowercase();
        let needle_cols = needle.chars().count() as u16;
        if needle_cols == 0 {
            return Vec::new();
        }
        let total = self.total_available_rows();
        let mut matches = Vec::new();
        for abs_r in 0..total {
            if matches.len() >= 10_000 {
                break;
            }
            if let Some(text) = self.abs_row_text(abs_r) {
                let hay = text.to_ascii_lowercase();
                let mut from = 0usize;
                while let Some(pos) = hay[from..].find(&needle) {
                    let byte_idx = from + pos;
                    let start_col = hay[..byte_idx].chars().count() as u16;
                    matches.push((
                        abs_r,
                        start_col,
                        start_col.saturating_add(needle_cols).saturating_sub(1),
                    ));
                    from = byte_idx + needle.len().max(1);
                    if matches.len() >= 10_000 {
                        break;
                    }
                }
            }
        }
        matches
    }
}

/// The path, address and SHA hints of one logical line; text inside a URL in `urls` is taken.
fn line_hints(line: &[Glyph<'_>], urls: &[UrlSpan], cols: u16, out: &mut Vec<CanvasHint>) {
    let mut text = String::new();
    let mut offsets = Vec::with_capacity(line.len());
    for g in line {
        offsets.push(text.len());
        text.push_str(g.text);
    }
    // The glyph that holds byte `b` of `text`.
    let glyph = |b: usize| &line[offsets.partition_point(|&o| o <= b) - 1];
    let mut byte_idx = 0usize;
    let mut taken = 0usize;
    for token in text.split_whitespace() {
        let Some(rel) = text[byte_idx..].find(token) else {
            continue;
        };
        let token_start = byte_idx + rel;
        byte_idx = token_start + token.len();
        let clean = token
            .trim_start_matches(['(', '[', '<', '"', '\'', '`'])
            .trim_end_matches([')', ']', '>', '"', '\'', ',', ';', '.']);
        if clean.is_empty() || token_start < taken {
            continue;
        }
        let clean_start = token_start + token.find(clean).unwrap_or(0);
        let first = glyph(clean_start);
        if urls.iter().any(|u| u.contains(first.row, first.col)) {
            continue;
        }
        let found = if clean.len() >= 4 && is_ipv4_token(clean) {
            Some((clean_start, clean_start + clean.len(), CanvasHintKind::IpAddr, None))
        } else if let Some((start, end, path)) = path_at(&text, clean_start).filter(|&(s, e, _)| s < byte_idx && e > token_start) {
            let target = LinkTarget::Path { raw: path.raw, line: path.line, col: path.col };
            Some((start, end, CanvasHintKind::Path, Some(target)))
        } else if is_git_sha_token(clean) {
            Some((clean_start, clean_start + clean.len(), CanvasHintKind::GitSha, None))
        } else {
            None
        };
        let Some((start, end, kind, target)) = found else {
            continue;
        };
        if start < taken || end <= start {
            continue;
        }
        taken = end;
        let (first, last) = (glyph(start), glyph(end - 1));
        out.push(CanvasHint {
            label: String::new(),
            row: first.row,
            start_col: first.col,
            end_col: if last.row == first.row { last.last_col } else { cols.saturating_sub(1) },
            text: text[start..end].to_string(),
            kind,
            target,
        });
    }
}

fn hint_index_to_label(idx: usize) -> String {
    if idx < 26 {
        ((b'a' + idx as u8) as char).to_string()
    } else {
        let first = (b'a' + ((idx / 26 - 1) % 26) as u8) as char;
        let second = (b'a' + (idx % 26) as u8) as char;
        format!("{first}{second}")
    }
}

fn is_ipv4_token(token: &str) -> bool {
    let host = token.split(':').next().unwrap_or(token);
    let parts: Vec<&str> = host.split('.').collect();
    if parts.len() != 4 {
        return false;
    }
    parts.iter().all(|p| !p.is_empty() && p.parse::<u8>().is_ok())
}

fn is_git_sha_token(token: &str) -> bool {
    if !(7..=40).contains(&token.len()) {
        return false;
    }
    let all_hex = token.chars().all(|c| c.is_ascii_hexdigit());
    let has_digit = token.chars().any(|c| c.is_ascii_digit());
    let has_hex_alpha = token
        .chars()
        .any(|c| matches!(c, 'a'..='f' | 'A'..='F'));
    all_hex && has_digit && has_hex_alpha
}
