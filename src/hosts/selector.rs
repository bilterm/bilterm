//! Host-prefixed selectors: `monster:w1:p2`, `@gpu` (SOS phase 3, `docs/plans/swarm-of-swarms.md`).
//!
//! Pure parsing: splits an optional host or tag prefix off a selector and leaves the rest for the
//! local coordinate grammar ([`TargetCoord`]) on whichever host it lands on.

use crate::wm::coordinates::TargetCoord;

/// Longest selector accepted, in bytes.
pub const MAX_SELECTOR_LEN: usize = 256;

/// Which host(s) a selector addresses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostPart {
    Local,
    Name(String),
    Tag(String),
}

/// A selector split into its host part and the selector to resolve there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostSelector {
    pub host: HostPart,
    /// The remaining local selector to resolve on that host (e.g. "w1:p2"); None = the whole host.
    pub local: Option<String>,
}

/// Splits an optional host prefix off a selector. `is_host(name)` says whether `name` is a known host link.
///
/// * `@tag` and `@tag:<rest>` address every host carrying the tag.
/// * `<name>` and `<name>:<rest>` address one host, only when `is_host(name)`.
/// * Anything else is [`HostPart::Local`] with `local` = `raw`, byte for byte.
///
/// **Precedence: host links win.** Only the text before the first `:` is offered to `is_host`, and if
/// it says yes that text is a host even when it is also a valid coordinate head (a link named `w1`
/// turns `w1:p2` into pane `p2` on host `w1`). The `/` and tuple spellings (`w1/p2`, `(w1,s1,y2)`)
/// still reach the local coordinate.
///
/// A `<rest>` that is a tuple, or whose `:`/`/` segments are all coordinate components, must parse
/// with [`TargetCoord::parse`]; any other `<rest>` (a title, an agent name) is kept as it is for the
/// target host to resolve. `<rest>` is never split into a further host.
///
/// # Errors
/// Empty or whitespace-only input, more than [`MAX_SELECTOR_LEN`] bytes, control characters, a leading
/// `-`, and on a host or tag selector: a bad name, an empty or malformed `<rest>`, or whitespace around
/// either part.
pub fn parse_host_selector(raw: &str, is_host: impl Fn(&str) -> bool) -> Result<HostSelector, String> {
    // Checked first so that no error below echoes an unbounded or terminal-escaping input.
    if raw.len() > MAX_SELECTOR_LEN {
        return Err(format!("selector is longer than {MAX_SELECTOR_LEN} bytes"));
    }
    if raw.chars().any(char::is_control) {
        return Err("selector contains control characters".to_string());
    }
    if raw.trim().is_empty() {
        return Err("empty selector".to_string());
    }
    if raw.starts_with('-') {
        return Err(format!("selector {raw:?} must not start with '-'"));
    }
    let (head, rest) = match raw.split_once(':') {
        Some((head, rest)) => (head, Some(rest)),
        None => (raw, None),
    };
    let bare = head.trim();
    if !bare.starts_with('@') && !is_host(bare) {
        return Ok(HostSelector { host: HostPart::Local, local: Some(raw.to_string()) });
    }
    if bare != head {
        return Err(format!("whitespace around the host in {raw:?}"));
    }
    let host = match head.strip_prefix('@') {
        Some(tag) => {
            validate_tag(tag)?;
            HostPart::Tag(tag.to_string())
        }
        None => {
            super::validate_link_name(head)?;
            HostPart::Name(head.to_string())
        }
    };
    if let Some(rest) = rest {
        validate_rest(rest)?;
    }
    Ok(HostSelector { host, local: rest.map(str::to_string) })
}

fn validate_tag(tag: &str) -> Result<(), String> {
    if tag.is_empty() || !tag.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) {
        return Err(format!("invalid host tag {tag:?}: use letters, digits, '-', '_' and '.'"));
    }
    Ok(())
}

fn validate_rest(rest: &str) -> Result<(), String> {
    if rest.is_empty() {
        return Err("nothing after ':' in host selector".to_string());
    }
    if rest != rest.trim() || rest.starts_with('-') {
        return Err(format!("invalid selector after the host: {rest:?}"));
    }
    // One component at a time through the coordinate parser, so its grammar is not restated here.
    let component = |s: &str| s.is_empty() || s == "*" || TargetCoord::parse(s).is_ok();
    if rest.starts_with('(') || rest.split([':', '/']).all(component) {
        TargetCoord::parse(rest).map_err(|e| format!("invalid coordinate {rest:?}: {e}"))?;
    }
    Ok(())
}

impl HostSelector {
    pub fn is_remote(&self) -> bool {
        self.host != HostPart::Local
    }

    /// Text that [`parse_host_selector`] reads back as `self` (given the same `is_host`).
    pub fn to_selector_string(&self) -> String {
        let prefix = match &self.host {
            HostPart::Local => return self.local.clone().unwrap_or_default(),
            HostPart::Name(name) => name.clone(),
            HostPart::Tag(tag) => format!("@{tag}"),
        };
        match &self.local {
            Some(local) => format!("{prefix}:{local}"),
            None => prefix,
        }
    }
}

#[cfg(test)]
#[path = "selector_tests.rs"]
mod tests;
