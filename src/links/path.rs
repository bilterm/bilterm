//! Path tokens in terminal text and their resolution. Only [`resolve`] and
//! [`canonical`] touch the file system.

use std::path::{Path, PathBuf};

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
}

/// Whether a whitespace token looks like a path (anything after `:` is ignored).
pub fn is_path_token(token: &str) -> bool {
    let path_part = token.split(':').next().unwrap_or(token);
    if path_part.starts_with('/')
        || path_part.starts_with("./")
        || path_part.starts_with("../")
        || path_part.starts_with("~/")
    {
        return path_part.len() > 2
            && path_part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | '~'));
    }
    if path_part.contains('/') && path_part.len() >= 4 {
        let valid_chars = path_part
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-'));
        let has_alpha = path_part.chars().any(|c| c.is_ascii_alphabetic());
        return valid_chars && has_alpha;
    }
    false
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
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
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

/// Parses `token` and also returns the byte range of the path and its position.
fn locate(token: &str) -> Option<(usize, usize, PathRef)> {
    if token.chars().any(char::is_control) || token.contains("://") {
        return None;
    }
    let body = token.trim_start_matches(['(', '[', '<', '"', '\'']);
    let start = token.len() - body.len();
    let found = body
        .match_indices([':', '('])
        .find_map(|(i, _)| Some((i, position(&body[i..])?)));
    let (mut raw, line, col, mut used) = match found {
        Some((i, (line, col, used))) => (&body[..i], Some(line), col, i + used),
        None => {
            let mut rest = body;
            // A trailing `/..` is a directory, not sentence punctuation.
            while !rest.ends_with("/..") {
                match rest.strip_suffix(['.', ',', ';', ':', ')', ']', '>', '"', '\'']) {
                    Some(shorter) => rest = shorter,
                    None => break,
                }
            }
            (rest, None, None, rest.len())
        }
    };
    if let Some((head, _)) = raw.split_once(':') {
        // Trailing text such as `grep` output without a line number.
        (raw, used) = (head, head.len());
    }
    // Without a directory only `name.ext:LINE` counts, not `name.ext(L,C)`.
    let colon_line = line.is_some() && body[raw.len()..].starts_with(':');
    if !(is_path_token(raw) || colon_line && is_bare_file_name(raw)) {
        return None;
    }
    let path = PathRef {
        raw: raw.to_string(),
        line,
        col,
    };
    Some((start, start + used, path))
}

/// Parses one token of terminal text; text after the position is ignored.
pub fn parse_path_token(token: &str) -> Option<PathRef> {
    locate(token).map(|(_, _, path)| path)
}

/// The path under byte `byte_col` of `line`, with the byte range it covers.
pub fn path_at(line: &str, byte_col: usize) -> Option<(usize, usize, PathRef)> {
    if line.get(byte_col..)?.chars().next()?.is_whitespace() {
        return None;
    }
    let token_start = line[..byte_col]
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_whitespace())
        .map_or(0, |(i, c)| i + c.len_utf8());
    let token = line[token_start..].split(char::is_whitespace).next()?;
    let (start, end, mut path) = locate(token)?;
    let (start, end) = (token_start + start, token_start + end);
    // Python traceback: `File "app/x.py", line 12`.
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

/// Resolves `raw` (absolute, `~/`, or relative to `cwd`) to an existing file.
/// A leading `a/` or `b/` from a diff is dropped if the path does not exist.
pub fn resolve(
    raw: &str,
    cwd: Option<&Path>,
    home: Option<&Path>,
) -> Result<PathBuf, ResolveError> {
    if raw.is_empty() {
        return Err(ResolveError::NotFound);
    }
    let join = |rel: &str| -> Result<PathBuf, ResolveError> {
        if Path::new(rel).is_absolute() {
            Ok(PathBuf::from(rel))
        } else if let Some(rest) = rel.strip_prefix("~/") {
            Ok(home.ok_or(ResolveError::NotFound)?.join(rest))
        } else {
            Ok(cwd.ok_or(ResolveError::NoCwd)?.join(rel))
        }
    };
    let mut full = join(raw)?;
    if full.symlink_metadata().is_err()
        && let Some(rest) = raw.strip_prefix("a/").or_else(|| raw.strip_prefix("b/"))
    {
        full = join(rest)?;
    }
    canonical(&full).map_err(|_| ResolveError::NotFound)
}

#[cfg(test)]
#[path = "path_tests.rs"]
mod tests;
