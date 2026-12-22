//! `[hosts]` config section (SOS phase 2): which host links start with the session host.

use serde::{Deserialize, Serialize};

/// Most names `autoconnect` may list (matches [`crate::hosts::MAX_LINKS`]).
pub const MAX_AUTOCONNECT: usize = crate::hosts::MAX_LINKS;

/// Swarm-of-swarms link settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HostsConfig {
    /// Names of `[remotes.<name>]` profiles (or bare `user@host` destinations) linked when the
    /// session host starts. Links are unattended (`BatchMode=yes`): keys or an agent are required.
    pub autoconnect: Vec<String>,
}

impl HostsConfig {
    pub fn is_empty(&self) -> bool {
        self.autoconnect.is_empty()
    }

    /// Entries that can start a link: valid link names, first occurrence only, at most [`MAX_AUTOCONNECT`].
    /// The second list holds what was skipped and why, for a startup warning.
    pub fn plan(&self) -> (Vec<&str>, Vec<String>) {
        let mut ok: Vec<&str> = Vec::new();
        let mut skipped = Vec::new();
        for name in &self.autoconnect {
            if ok.contains(&name.as_str()) {
                continue;
            }
            if ok.len() >= MAX_AUTOCONNECT {
                skipped.push(format!("{name}: more than {MAX_AUTOCONNECT} links"));
            } else if let Err(e) = crate::hosts::validate_link_name(name) {
                skipped.push(format!("{name}: {e}"));
            } else {
                ok.push(name);
            }
        }
        (ok, skipped)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_defaults_empty() {
        let cfg = crate::config::BiltermConfig::from_toml_str("[hosts]\nautoconnect = [\"monster\", \"gpu.1\"]\n").unwrap();
        assert_eq!(cfg.hosts.autoconnect, ["monster", "gpu.1"]);
        assert!(crate::config::BiltermConfig::from_toml_str("").unwrap().hosts.is_empty());
    }

    #[test]
    fn plan_drops_duplicates_and_bad_names() {
        let h = HostsConfig { autoconnect: vec!["a".into(), "a".into(), "-bad".into(), "b c".into(), "b".into()] };
        let (ok, skipped) = h.plan();
        assert_eq!(ok, ["a", "b"]);
        assert_eq!(skipped.len(), 2);
    }

    #[test]
    fn empty_section_is_not_serialised() {
        let s = toml::to_string(&crate::config::BiltermConfig::default()).unwrap();
        assert!(!s.contains("[hosts]"), "{s}");
    }
}
