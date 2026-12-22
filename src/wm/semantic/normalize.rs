//! Token normalisation: lowercase, split on non-alphanumerics, camelCase and snake_case, stopwords,
//! light deterministic suffix stemming. No NFKC (no dependency available); only `char` lowercase.

use super::{MAX_QUERY_BYTES, MAX_QUERY_TOKENS};

/// Longest token kept, in chars (bounds edit-distance cost on hostile input).
pub const MAX_TOKEN_CHARS: usize = 64;

const STOPWORDS: &[&str] = &[
    "a", "an", "the", "my", "pane", "panes", "window", "windows", "in", "of", "to", "for", "on",
    "tab", "please", "go", "show", "me",
];

/// Truncates `s` to at most `max` bytes on a char boundary.
pub fn truncate_bytes(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Splits into lowercase alphanumeric tokens, breaking on punctuation, `_`, camelCase and
/// acronym boundaries (`HTTPServer` -> `http`, `server`).
pub fn split_tokens(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let flush = |cur: &mut String, out: &mut Vec<String>| {
        if !cur.is_empty() {
            out.push(std::mem::take(cur));
        }
    };
    if s.is_ascii() {
        let bytes = s.as_bytes();
        for (i, &b) in bytes.iter().enumerate() {
            if !b.is_ascii_alphanumeric() {
                flush(&mut cur, &mut out);
                continue;
            }
            if !cur.is_empty() && i > 0 {
                let p = bytes[i - 1];
                let camel = p.is_ascii_lowercase() && b.is_ascii_uppercase();
                let acronym = p.is_ascii_uppercase()
                    && b.is_ascii_uppercase()
                    && bytes.get(i + 1).is_some_and(u8::is_ascii_lowercase);
                if camel || acronym {
                    flush(&mut cur, &mut out);
                }
            }
            if cur.len() < MAX_TOKEN_CHARS {
                cur.push(b.to_ascii_lowercase() as char);
            }
        }
        flush(&mut cur, &mut out);
        return out;
    }
    let chars: Vec<char> = s.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        if !c.is_alphanumeric() {
            flush(&mut cur, &mut out);
            continue;
        }
        if !cur.is_empty() && i > 0 {
            let p = chars[i - 1];
            let camel = p.is_lowercase() && c.is_uppercase();
            let acronym = p.is_uppercase()
                && c.is_uppercase()
                && chars.get(i + 1).is_some_and(|n| n.is_lowercase());
            if camel || acronym {
                flush(&mut cur, &mut out);
            }
        }
        if cur.chars().count() < MAX_TOKEN_CHARS {
            cur.extend(c.to_lowercase());
        }
    }
    flush(&mut cur, &mut out);
    out
}

pub fn is_stopword(t: &str) -> bool {
    STOPWORDS.contains(&t)
}

fn is_vowel(c: char) -> bool {
    matches!(c, 'a' | 'e' | 'i' | 'o' | 'u')
}

/// Light suffix stemmer (`builds`, `building`, `builder` -> `build`). Never leaves fewer than 3 chars.
pub fn stem(t: &str) -> String {
    let n = t.chars().count();
    let strip = |suffix: &str| -> Option<String> {
        let base = t.strip_suffix(suffix)?;
        (base.chars().count() >= 3).then(|| base.to_string())
    };
    let undouble = |mut b: String| -> String {
        let cs: Vec<char> = b.chars().collect();
        if let [.., x, y] = cs[..]
            && x == y
            && x.is_ascii_alphabetic()
            && !is_vowel(x)
            && !matches!(x, 'l' | 's' | 'z')
        {
            b.pop();
        }
        b
    };
    if n < 4 {
        return t.to_string();
    }
    if let Some(b) = t.strip_suffix("ies")
        && b.chars().count() >= 2
    {
        return format!("{b}y");
    }
    if let Some(b) = strip("ing") {
        return undouble(b);
    }
    if let Some(b) = strip("ers").or_else(|| strip("er")) {
        return undouble(b);
    }
    if let Some(b) = strip("ed") {
        return undouble(b);
    }
    if let Some(b) = strip("es")
        && (b.ends_with(['s', 'x', 'z']) || b.ends_with("ch") || b.ends_with("sh"))
    {
        return b;
    }
    if !t.ends_with("ss")
        && let Some(b) = strip("s")
    {
        return b;
    }
    t.to_string()
}

/// Tokens of a query: truncated to [`MAX_QUERY_BYTES`], stopwords removed, de-duplicated, sorted
/// (so word order cannot matter), at most [`MAX_QUERY_TOKENS`].
pub fn query_tokens(q: &str) -> Vec<String> {
    let mut toks: Vec<String> = split_tokens(truncate_bytes(q, MAX_QUERY_BYTES))
        .into_iter()
        .filter(|t| !is_stopword(t))
        .collect();
    toks.sort();
    toks.dedup();
    toks.truncate(MAX_QUERY_TOKENS);
    toks
}
