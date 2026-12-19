//! Linear-time, zero-dependency pattern matcher for `ApprovalRule` (no `regex` crate).
//!
//! Supported forms (case-insensitive against pre-lowercased VT lines):
//! - `contains:<text>` (or bare `<text>` without a `:` prefix)
//! - `prefix:<text>`
//! - `suffix:<text>`
//! - `choice:<token>` (matches numbered menu prefixes like `1.`, `❯ 1.`, `[1]`, `(1)`)
//! - `wild:<a*b*c>` (ordered non-backtracking wildcard scan; at most `MAX_WILDCARDS` `*`)

use super::types::{MAX_PATTERN_CHARS, MAX_WILDCARDS};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PatternMatcher {
    Contains(String),
    Prefix(String),
    Suffix(String),
    ChoiceMenu(String),
    Wildcard(Vec<String>),
}

impl PatternMatcher {
    /// Compiles and bounds-checks one rule pattern.
    pub fn compile(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err("pattern must not be empty".to_string());
        }
        if trimmed.chars().count() > MAX_PATTERN_CHARS {
            return Err(format!("pattern exceeds {MAX_PATTERN_CHARS} chars"));
        }
        let lower = trimmed.to_lowercase();
        if let Some((tag, body)) = lower.split_once(':') {
            let body = body.trim();
            if body.is_empty() {
                return Err(format!("pattern '{tag}:' body must not be empty"));
            }
            return match tag {
                "contains" => Ok(Self::Contains(body.to_string())),
                "prefix" => Ok(Self::Prefix(body.to_string())),
                "suffix" => Ok(Self::Suffix(body.to_string())),
                "choice" => Ok(Self::ChoiceMenu(body.to_string())),
                "wild" => compile_wildcard(body),
                _ => Err(format!(
                    "unknown pattern prefix '{tag}:' (use contains:, prefix:, suffix:, choice:, or wild:)"
                )),
            };
        }
        Ok(Self::Contains(lower))
    }

    /// Evaluates against a single ANSI-stripped, lower-cased VT row in O(n) time.
    pub fn is_match(&self, line_lower: &str) -> bool {
        let t = line_lower.trim();
        match self {
            Self::Contains(needle) => t.contains(needle.as_str()),
            Self::Prefix(p) => t.starts_with(p.as_str()),
            Self::Suffix(s) => t.ends_with(s.as_str()),
            Self::ChoiceMenu(tok) => {
                let stripped = t
                    .trim_start_matches(['❯', '>', '•', '*', ' '])
                    .trim_start_matches(['[', '(']);
                stripped.starts_with(tok.as_str())
            }
            Self::Wildcard(parts) => {
                if parts.len() == 1 {
                    return t == parts[0];
                }
                let mut rest = t;
                // Anchor start when there is no leading `*`.
                if !parts[0].is_empty() {
                    let Some(after) = rest.strip_prefix(parts[0].as_str()) else {
                        return false;
                    };
                    rest = after;
                }
                // Anchor end when there is no trailing `*` (after start strip to avoid overlap).
                let last = &parts[parts.len() - 1];
                if !last.is_empty() {
                    let Some(before) = rest.strip_suffix(last.as_str()) else {
                        return false;
                    };
                    rest = before;
                }
                for part in &parts[1..parts.len() - 1] {
                    if part.is_empty() {
                        continue;
                    }
                    let Some(pos) = rest.find(part.as_str()) else {
                        return false;
                    };
                    rest = &rest[pos + part.len()..];
                }
                true
            }
        }
    }
}

fn compile_wildcard(body: &str) -> Result<PatternMatcher, String> {
    let stars = body.chars().filter(|&c| c == '*').count();
    if stars > MAX_WILDCARDS {
        return Err(format!("wildcard pattern exceeds {MAX_WILDCARDS} '*' segments"));
    }
    let parts: Vec<String> = body.split('*').map(ToString::to_string).collect();
    if parts.iter().all(String::is_empty) {
        return Err("wildcard pattern must contain at least one literal segment".to_string());
    }
    Ok(PatternMatcher::Wildcard(parts))
}
