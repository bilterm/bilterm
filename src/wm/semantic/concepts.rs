//! Static, versioned synonym table plus a parser for an optional user extension (a `&str`; the
//! caller owns file IO via `secure_fs` in a later stage).

use super::normalize::{split_tokens, stem};
use std::collections::BTreeMap;

/// Bump when [`BUILTIN`] changes.
pub const CONCEPTS_VERSION: u32 = 1;

/// Limits for the user extension.
const MAX_USER_LINES: usize = 256;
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
            let mut terms = Vec::new();
            for t in line.split('~') {
                let toks = split_tokens(t);
                match toks.as_slice() {
                    [one] => terms.push(one.clone()),
                    _ => return Err(err("each term must be exactly one word")),
                }
            }
            if terms.len() < 2 {
                return Err(err("a group needs at least two terms"));
            }
            if terms.len() > MAX_GROUP_TERMS {
                return Err(err("too many terms in group"));
            }
            c.add_group(terms);
        }
        Ok(c)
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
