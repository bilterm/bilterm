//! Static, versioned synonym table plus a parser for an optional user extension (a `&str`; the
//! caller owns file IO via `secure_fs` in a later stage).

use super::normalize::{split_tokens, stem};
use std::collections::BTreeMap;

/// Bump when [`BUILTIN`] changes.
pub const CONCEPTS_VERSION: u32 = 1;

/// Limits for the user extension.
pub const MAX_USER_LINES: usize = 256;
const MAX_GROUP_TERMS: usize = 16;

/// Built-in groups; terms are single lowercase tokens separated by `~`.
const BUILTIN: &[&str] = &[
    "build~compile~make~cargo~gradle~cmake~bazel",
    "test~verify~check~ci~pytest~jest~spec",
    "editor~vim~nvim~neovim~hx~helix~emacs~nano",
    "shell~bash~zsh~fish~sh~terminal~prompt",
    "log~logs~tail~journal~journalctl",
    "server~serve~daemon~service",
    "git~commit~branch~diff~vcs",
    "claude~claud~clod~cloud~anthropic",
    "cursor~cursoragent",
    "codex~openai",
    "gemini~bard",
    "docker~container~compose~podman",
    "monitor~top~htop~btop",
];

/// Longest user term, in chars.
const MAX_TERM_CHARS: usize = 48;

/// One group line (comments already stripped) as terms, or why it is malformed.
fn parse_group(line: &str) -> Result<Vec<String>, &'static str> {
    let mut terms = Vec::new();
    for t in line.split('~') {
        let toks = split_tokens(t);
        match toks.as_slice() {
            [one] if one.chars().count() <= MAX_TERM_CHARS => terms.push(one.clone()),
            [_] => return Err("term too long"),
            _ => return Err("each term must be exactly one word"),
        }
    }
    if terms.len() < 2 {
        return Err("a group needs at least two terms");
    }
    if terms.len() > MAX_GROUP_TERMS {
        return Err("too many terms in group");
    }
    Ok(terms)
}

/// Error from [`Concepts::with_user`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConceptError {
    /// 1-based line number.
    pub line: usize,
    pub msg: &'static str,
}

/// Synonym groups with a token index.
#[derive(Clone, Debug)]
pub struct Concepts {
    groups: Vec<Vec<String>>,
    index: BTreeMap<String, Vec<usize>>,
}

impl Default for Concepts {
    fn default() -> Self {
        Self::builtin()
    }
}

impl Concepts {
    /// The empty table (exact, stem, phonetic and edit tiers still work).
    pub fn empty() -> Self {
        Self {
            groups: Vec::new(),
            index: BTreeMap::new(),
        }
    }

    /// Shared built-in table, built once.
    pub fn builtin_ref() -> &'static Self {
        static BUILTIN_TABLE: std::sync::OnceLock<Concepts> = std::sync::OnceLock::new();
        BUILTIN_TABLE.get_or_init(Self::builtin)
    }

    pub fn builtin() -> Self {
        let mut c = Self::empty();
        for line in BUILTIN {
            c.add_group(line.split('~').map(str::to_string).collect());
        }
        c
    }

    /// Built-in table extended with user groups. Format: one group per line, terms joined by `~`,
    /// `#` starts a comment, blank lines ignored. Each term must be a single token.
    /// Strict: the first bad line is an error (see [`Concepts::with_user_lenient`]).
    pub fn with_user(text: &str) -> Result<Self, ConceptError> {
        let mut c = Self::builtin();
        let mut n = 0;
        for (i, raw) in text.lines().enumerate() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            n += 1;
            let err = |msg| ConceptError { line: i + 1, msg };
            if n > MAX_USER_LINES {
                return Err(err("too many lines"));
            }
            c.add_group(parse_group(line).map_err(err)?);
        }
        Ok(c)
    }

    /// Like [`Concepts::with_user`] but for a hand-edited file: a malformed line is skipped, never
    /// fatal, and lines past [`MAX_USER_LINES`] are ignored. Returns the table and how many
    /// non-blank lines were skipped.
    pub fn with_user_lenient(text: &str) -> (Self, usize) {
        let mut c = Self::builtin();
        let (mut n, mut skipped) = (0, 0);
        for raw in text.lines() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            n += 1;
            if n > MAX_USER_LINES {
                skipped += 1;
                continue;
            }
            match parse_group(line) {
                Ok(terms) => c.add_group(terms),
                Err(_) => skipped += 1,
            }
        }
        (c, skipped)
    }

    fn add_group(&mut self, terms: Vec<String>) {
        let id = self.groups.len();
        for t in &terms {
            for key in [t.clone(), stem(t)] {
                let ids = self.index.entry(key).or_default();
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
        }
        self.groups.push(terms);
    }

    /// Group ids containing the raw token or its stem (ascending).
    pub fn groups_of(&self, raw: &str, stemmed: &str) -> Vec<usize> {
        let mut v: Vec<usize> = [raw, stemmed]
            .iter()
            .filter_map(|k| self.index.get(*k))
            .flatten()
            .copied()
            .collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    /// Whether two tokens share a group.
    pub fn related(&self, a: (&str, &str), b: (&str, &str)) -> bool {
        let ga = self.groups_of(a.0, a.1);
        self.groups_of(b.0, b.1).iter().any(|g| ga.contains(g))
    }

    pub fn len(&self) -> usize {
        self.groups.len()
    }

    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }
}
