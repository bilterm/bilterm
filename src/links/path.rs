//! Path tokens in terminal text and their resolution. Only [`resolve`] and
//! [`canonical`] touch the file system.

use std::path::{Component, Path, PathBuf};

/// A path as written, with the position that followed it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathRef {
    pub raw: String,
    pub line: Option<u32>,
    pub col: Option<u32>,
}

/// Why [`resolve`] found no file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResolveError {
    /// The path is relative and the working directory is unknown.
    NoCwd,
    NotFound,
    /// The filesystem holding it did not answer.
    NotResponding,
}

/// Whether a whitespace token looks like a path (anything after `:` is ignored).
/// Canvas hints use this; links accept more, see [`is_link_path`].
pub fn is_path_token(token: &str) -> bool {
    has_path_shape(token.split(':').next().unwrap_or(token), |_| false)
}

/// The path shape shared by hints and links; `extra` allows more characters.
fn has_path_shape(path: &str, extra: impl Fn(char) -> bool) -> bool {
    let anchored = ["/", "./", "../", "~/"]
        .iter()
        .any(|prefix| path.starts_with(prefix));
    let valid_chars = path.chars().all(|c| {
        c.is_ascii_alphanumeric()
            || matches!(c, '/' | '.' | '_' | '-')
            || c == '~' && anchored
            || extra(c)
    });
    if anchored {
        return path.len() > 2 && valid_chars;
    }
    path.contains('/') && path.len() >= 4 && valid_chars && path.chars().any(char::is_alphabetic)
}

/// A letter or digit of any script, or a combining accent.
fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '\u{300}'..='\u{36f}')
}

/// Whether `s` starts with a Windows drive root such as `C:\`.
fn has_drive(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'/' | b'\\')
}

/// Whether `s` starts with two separators: a UNC share or device on Windows.
fn is_network_path(s: &str) -> bool {
    let mut bytes = s.bytes();
    let mut separator = || matches!(bytes.next(), Some(b'/' | b'\\'));
    separator() && separator()
}

/// [`is_path_token`] with more file name characters. Backslash and drive paths
/// count on Windows only: elsewhere `\` is mostly an escape or a regex.
fn is_link_path(path: &str, windows: bool) -> bool {
    let extra = |c| is_word_char(c) || matches!(c, '+' | '@' | '[' | ']');
    if !windows {
        return has_path_shape(path, extra);
    }
    if is_network_path(path) || path.starts_with('\\') {
        return false;
    }
    let rest = if has_drive(path) { &path[2..] } else { path };
    has_path_shape(&rest.replace('\\', "/"), extra)
}

/// `name.ext` without a directory: a path only when a line number follows it.
fn is_bare_file_name(name: &str) -> bool {
    let Some((stem, ext)) = name.rsplit_once('.') else {
        return false;
    };
    !stem.is_empty()
        && ext.chars().any(|c| c.is_ascii_alphabetic())
        && name
            .chars()
            .all(|c| is_word_char(c) || matches!(c, '.' | '_' | '-' | '+'))
}

/// Leading digits of `s` as a number, and their byte length.
fn number(s: &str) -> Option<(u32, usize)> {
    let len = s.bytes().take_while(u8::is_ascii_digit).count();
    Some((s[..len].parse().ok()?, len))
}

/// A number that is not glued to further letters or digits (`3x` is not one).
fn whole_number(s: &str) -> Option<(u32, usize)> {
    number(s).filter(|&(_, len)| !s[len..].starts_with(char::is_alphanumeric))
}

/// `:L[:C]` or `(L,C)` at the start of `s`: line, column, bytes consumed.
fn position(s: &str) -> Option<(u32, Option<u32>, usize)> {
    if let Some(rest) = s.strip_prefix(':') {
        let (line, len) = whole_number(rest)?;
        let col = rest[len..].strip_prefix(':').and_then(whole_number);
        let used = 1 + len + col.map_or(0, |(_, n)| 1 + n);
        return Some((line, col.map(|(c, _)| c), used));
    }
    let rest = s.strip_prefix('(')?;
    let (line, len) = number(rest)?;
    let tail = rest[len..].strip_prefix(',')?;
    let (col, col_len) = number(tail)?;
    tail[col_len..].strip_prefix(')')?;
    Some((line, Some(col), len + col_len + 3))
}

/// Splits a trailing `:L[:C]` or `(L,C)` off an explicit path argument.
/// Everything else is kept verbatim.
pub fn split_position(s: &str) -> PathRef {
    for (i, _) in s.match_indices([':', '(']) {
        if let Some((line, col, used)) = position(&s[i..])
            && i > 0
            && i + used == s.len()
        {
            return PathRef {
                raw: s[..i].to_string(),
                line: Some(line),
                col,
            };
        }
    }
    PathRef {
        raw: s.to_string(),
        line: None,
        col: None,
    }
}

/// The compiler form `(L):`. Not part of [`position`]: `notes (1)` is a name.
fn line_only(s: &str) -> Option<(u32, Option<u32>, usize)> {
    let (line, len) = number(s.strip_prefix('(')?)?;
    s[len + 1..]
        .starts_with("):")
        .then_some((line, None, len + 2))
}

/// The file in a Java frame such as `com.x.Foo.bar(Foo.java:12)`.
fn locate_java(token: &str) -> Option<(usize, usize, PathRef)> {
    let (method, rest) = token.split_once('(')?;
    let method_chars = |c: char| c.is_alphanumeric() || "._$<>/@-".contains(c);
    if method.is_empty() || !method.chars().all(method_chars) {
        return None;
    }
    let (name, line) = rest.split_once(')')?.0.split_once(':')?;
    let (number, len) = number(line)?;
    if len != line.len() || !is_bare_file_name(name) {
        return None;
    }
    let start = method.len() + 1;
    let path = PathRef {
        raw: name.to_string(),
        line: Some(number),
        col: None,
    };
    Some((start, start + name.len() + 1 + len, path))
}

/// Drops opening quotes and brackets, but not the `[` of `[id]/page.tsx`.
fn trim_openers(mut s: &str) -> &str {
    while let Some(rest) = s.strip_prefix(['(', '[', '<', '"', '\'', '`']) {
        if s.starts_with('[')
            && rest
                .split_once(']')
                .is_some_and(|(_, t)| t.starts_with('/'))
        {
            break;
        }
        s = rest;
    }
    s
}

/// Drops closing quotes and brackets, and with `punctuation` also `.,;`.
/// The `]` of `app/[id]` and the dots of `src/..` stay.
fn trim_closers(mut s: &str, punctuation: bool) -> &str {
    while let Some(last) = s.chars().next_back() {
        let drop = match last {
            ')' | '>' | '"' | '\'' | '`' => true,
            ']' => s.matches(']').count() > s.matches('[').count(),
            '.' => punctuation && !ends_in_dots(s),
            ',' | ';' => punctuation,
            _ => false,
        };
        if !drop {
            break;
        }
        s = &s[..s.len() - last.len_utf8()];
    }
    s
}

/// Whether the last component is `..`, `...` or longer.
fn ends_in_dots(s: &str) -> bool {
    let last = s.rsplit(['/', '\\']).next().unwrap_or(s);
    last.len() >= 2 && last.bytes().all(|b| b == b'.')
}

/// Parses `token` and also returns the byte range of the path and its position.
fn locate(token: &str, windows: bool) -> Option<(usize, usize, PathRef)> {
    if token.chars().any(char::is_control) || token.contains("://") {
        return None;
    }
    if let Some(found) = locate_java(token) {
        return Some(found);
    }
    let body = trim_openers(token);
    let start = token.len() - body.len();
    let skip = if windows && has_drive(body) { 2 } else { 0 };
    // The path ends at the first `:` or position; only a position right there
    // belongs to it.
    let (head_len, pos) = body[skip..]
        .match_indices([':', '('])
        .map(|(i, sep)| {
            let tail = &body[skip + i..];
            (skip + i, sep, position(tail).or_else(|| line_only(tail)))
        })
        .find(|(_, sep, pos)| *sep == ":" || pos.is_some())
        .map_or((body.len(), None), |(i, _, pos)| (i, pos));
    let head = &body[..head_len];
    let raw = if pos.is_none() {
        trim_closers(head, true)
    } else if start > 0 {
        trim_closers(head, false)
    } else {
        head
    };
    // `./...` is a Go package pattern, not a directory.
    if ends_in_dots(raw) && raw.ends_with("...") {
        return None;
    }
    // Without a directory only `name.ext:LINE` counts, not `name.ext(L,C)`.
    let colon_line = pos.is_some() && body[raw.len()..].starts_with(':');
    if !(is_link_path(raw, windows) || colon_line && is_bare_file_name(raw)) {
        return None;
    }
    let path = PathRef {
        raw: raw.to_string(),
        line: pos.map(|(line, _, _)| line),
        col: pos.and_then(|(_, col, _)| col),
    };
    let used = pos.map_or(raw.len(), |(_, _, n)| head_len + n);
    Some((start, start + used, path))
}

/// Whether byte `at` of `text`, the part of a token outside its path, belongs
/// to another path (`/usr/bin:/usr/local/bin`).
fn other_path_at(text: &str, at: usize, windows: bool) -> bool {
    let separators = [':', '(', ')', '[', ']', ',', ';', '=', '|', '"', '\'', '`'];
    std::iter::once(0)
        .chain(text.match_indices(separators).map(|(i, _)| i + 1))
        .take_while(|&from| from <= at)
        .any(|from| {
            locate(&text[from..], windows)
                .is_some_and(|(start, end, _)| (from + start..from + end).contains(&at))
        })
}

/// The path of a Python frame (`File "my dir/x.py", line 12`) whose quoted part
/// covers `byte_col`. `Some(None)` if that is a pseudo file such as `<stdin>`.
fn traceback_at(line: &str, byte_col: usize) -> Option<Option<(usize, usize, PathRef)>> {
    line.match_indices("File \"").find_map(|(i, open)| {
        let start = i + open.len();
        let end = start + line[start..].find('"')?;
        let (number, _) = whole_number(line[end..].strip_prefix("\", line ")?)?;
        // Both quotes and the comma count as part of the path.
        if !(start - 1..end + 2).contains(&byte_col) {
            return None;
        }
        let raw = &line[start..end];
        let refused = raw.is_empty()
            || raw.starts_with('<')
            || raw.contains("://")
            || raw.chars().any(char::is_control);
        let path = PathRef {
            raw: raw.to_string(),
            line: Some(number),
            col: None,
        };
        Some((!refused).then_some((start, end, path)))
    })
}

/// Parses one token of terminal text; text after the position is ignored.
pub fn parse_path_token(token: &str) -> Option<PathRef> {
    locate(token, cfg!(windows)).map(|(_, _, path)| path)
}

/// The path under byte `byte_col` of `line`, with the byte range it covers.
/// The range may miss `byte_col`: a click on `let` in `src/a.rs:12:let` finds
/// `src/a.rs:12`. A click on a second path in the token finds nothing.
pub fn path_at(line: &str, byte_col: usize) -> Option<(usize, usize, PathRef)> {
    let clicked = line.get(byte_col..)?.chars().next()?;
    if let Some(found) = traceback_at(line, byte_col) {
        return found;
    }
    if clicked.is_whitespace() {
        return None;
    }
    let token_start = line[..byte_col]
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_whitespace())
        .map_or(0, |(i, c)| i + c.len_utf8());
    let token = line[token_start..].split(char::is_whitespace).next()?;
    let windows = cfg!(windows);
    let (start, end, mut path) = locate(token, windows)?;
    let at = byte_col - token_start;
    let other = if at < start {
        other_path_at(token[..start].trim_end_matches('('), at, windows)
    } else {
        at >= end && other_path_at(&token[end..], at - end, windows)
    };
    if other {
        return None;
    }
    let (start, end) = (token_start + start, token_start + end);
    // As in a traceback, without `File`: `"app/x.py", line 12`.
    if path.line.is_none() && line[..start].ends_with('"') {
        path.line = line[end..]
            .strip_prefix("\", line ")
            .and_then(whole_number)
            .map(|(n, _)| n);
    }
    Some((start, end, path))
}

/// `fs::canonicalize` without the Windows verbatim (`\\?\`) prefix.
pub fn canonical(p: &Path) -> std::io::Result<PathBuf> {
    let full = std::fs::canonicalize(p)?;
    #[cfg(windows)]
    if let Some(text) = full.to_str() {
        if let Some(share) = text.strip_prefix(r"\\?\UNC\") {
            return Ok(PathBuf::from(format!(r"\\{share}")));
        }
        if let Some(plain) = text.strip_prefix(r"\\?\") {
            return Ok(PathBuf::from(plain));
        }
    }
    Ok(full)
}

/// Joins `rest`, the text after a stripped prefix, so that it stays relative.
fn join_below(base: &Path, rest: &str) -> Result<PathBuf, ResolveError> {
    let separators: &[char] = if cfg!(windows) { &['/', '\\'] } else { &['/'] };
    let rest = rest.trim_start_matches(separators);
    // A drive (`a/C:/x`) would replace `base`.
    if let Some(Component::Prefix(_)) = Path::new(rest).components().next() {
        return Err(ResolveError::NotFound);
    }
    Ok(base.join(rest))
}

/// Whether nothing exists at `p`; any other error counts as existing.
fn is_absent(p: &Path) -> bool {
    p.symlink_metadata()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}

/// Resolves `raw` (absolute, `~/`, or relative to `cwd`) to an existing file.
/// A leading `a/` or `b/` from a diff is dropped if `cwd` has no such entry.
/// On Windows network and device paths are refused without touching them.
pub fn resolve(
    raw: &str,
    cwd: Option<&Path>,
    home: Option<&Path>,
) -> Result<PathBuf, ResolveError> {
    if raw.is_empty() || cfg!(windows) && is_network_path(raw) {
        return Err(ResolveError::NotFound);
    }
    // What will be looked up, for the guard: the same joins, without touching anything.
    let key = if Path::new(raw).is_absolute() {
        PathBuf::from(raw)
    } else if let Some(rest) = raw.strip_prefix("~/") {
        join_below(home.ok_or(ResolveError::NotFound)?, rest)?
    } else {
        cwd.ok_or(ResolveError::NoCwd)?.join(raw)
    };
    let (raw, cwd, home) = (raw.to_string(), cwd.map(Path::to_path_buf), home.map(Path::to_path_buf));
    match crate::fs_guard::run(&key, move |_| Ok(look_up(&raw, cwd.as_deref(), home.as_deref()))) {
        crate::fs_guard::Answer::Ready(found) => found,
        crate::fs_guard::Answer::Failed(_) => Err(ResolveError::NotFound),
        crate::fs_guard::Answer::Unresponsive => Err(ResolveError::NotResponding),
    }
}

fn look_up(raw: &str, cwd: Option<&Path>, home: Option<&Path>) -> Result<PathBuf, ResolveError> {
    let full = if Path::new(raw).is_absolute() {
        PathBuf::from(raw)
    } else if let Some(rest) = raw.strip_prefix("~/") {
        join_below(home.ok_or(ResolveError::NotFound)?, rest)?
    } else {
        let cwd = cwd.ok_or(ResolveError::NoCwd)?;
        let full = cwd.join(raw);
        match raw.split_once('/') {
            Some((prefix @ ("a" | "b"), rest))
                if !rest.trim_start_matches('/').is_empty()
                    && is_absent(&full)
                    && is_absent(&cwd.join(prefix)) =>
            {
                join_below(cwd, rest)?
            }
            _ => full,
        }
    };
    canonical(&full).map_err(|_| ResolveError::NotFound)
}

#[cfg(test)]
#[path = "path_tests.rs"]
mod tests;
