//! `[director]` TOML configuration: daemon federation peers and headless advisor worker (`SEC-R01..04`).
//!
//! Never API-writable: `WindowManager::config_write_denied` rejects `"director"` and `"director.*"`.

use std::path::Path;

use serde::{Deserialize, Serialize};

pub const DEFAULT_MAX_CONCURRENT_ADVISOR: usize = 2;
pub const DEFAULT_ADVISOR_DEBOUNCE_MS: u64 = 800;
pub const DEFAULT_ADVISOR_TIMEOUT_SECS: u64 = 20;

const MAX_CONCURRENT_CAP: usize = 16;
const MAX_DEBOUNCE_MS_CAP: u64 = 60_000;
const MAX_TIMEOUT_SECS_CAP: u64 = 300;

/// `[director]` settings in `config.toml`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DirectorConfig {
    pub enabled: bool,
    pub sweep_batch_sessions: usize,
    pub sweep_interval_ms: u64,
    pub snooze_default_secs: u64,
    /// Optional explicit Unix socket paths for multi-daemon federation.
    pub daemon_sockets: Vec<String>,
    /// Optional headless advisor CLI argv (`["claude", "-p", "--output-format", "json"]`).
    /// Empty disables the background worker. `AdviceBundle` JSON is passed on stdin only.
    pub advisor_cmd: Vec<String>,
    /// Maximum concurrent headless `advisor_cmd` subprocesses (`1..=16`, default `2`).
    pub max_concurrent_advisor: usize,
    /// Per-target debounce window before spawning `advisor_cmd` (`0..=60000` ms, default `800`).
    pub advisor_debounce_ms: u64,
    /// Hard timeout per `advisor_cmd` invocation before PGID `SIGKILL` (`1..=300` s, default `20`).
    pub advisor_timeout_secs: u64,
    #[serde(flatten)]
    pub auto: super::director_auto::DirectorAutoConfig,
}

impl Default for DirectorConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            sweep_batch_sessions: 16,
            sweep_interval_ms: 100,
            snooze_default_secs: 300,
            daemon_sockets: Vec::new(),
            advisor_cmd: Vec::new(),
            max_concurrent_advisor: DEFAULT_MAX_CONCURRENT_ADVISOR,
            advisor_debounce_ms: DEFAULT_ADVISOR_DEBOUNCE_MS,
            advisor_timeout_secs: DEFAULT_ADVISOR_TIMEOUT_SECS,
            auto: Default::default(),
        }
    }
}

impl DirectorConfig {
    /// Validates bounds and refuses empty or NUL-containing `advisor_cmd` entries.
    pub fn validate(&self) -> Result<(), String> {
        if !(1..=MAX_CONCURRENT_CAP).contains(&self.max_concurrent_advisor) {
            return Err(format!(
                "director.max_concurrent_advisor must be 1..={MAX_CONCURRENT_CAP}, got {}",
                self.max_concurrent_advisor
            ));
        }
        if self.advisor_debounce_ms > MAX_DEBOUNCE_MS_CAP {
            return Err(format!(
                "director.advisor_debounce_ms must be 0..={MAX_DEBOUNCE_MS_CAP}, got {}",
                self.advisor_debounce_ms
            ));
        }
        if !(1..=MAX_TIMEOUT_SECS_CAP).contains(&self.advisor_timeout_secs) {
            return Err(format!(
                "director.advisor_timeout_secs must be 1..={MAX_TIMEOUT_SECS_CAP}, got {}",
                self.advisor_timeout_secs
            ));
        }
        if let Some(exe) = self.advisor_cmd.first() {
            if exe.trim().is_empty() {
                return Err("director.advisor_cmd[0] must not be empty".to_string());
            }
            for (idx, arg) in self.advisor_cmd.iter().enumerate() {
                if arg.contains('\0') {
                    return Err(format!("director.advisor_cmd[{idx}] must not contain NUL bytes"));
                }
            }
        }
        Ok(())
    }

    /// Returns `"cmd:<basename>"` when `advisor_cmd` is configured.
    pub fn advisor_source_label(&self) -> Option<String> {
        let exe = self.advisor_cmd.first()?.trim();
        if exe.is_empty() {
            return None;
        }
        let name = Path::new(exe)
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty())
            .unwrap_or(exe);
        Some(format!("cmd:{name}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::Action;
    use crate::config::BiltermConfig;
    use crate::wm::WindowManager;

    #[test]
    fn defaults_and_toml_parsing_match_spec() {
        let cfg = BiltermConfig::from_toml_str("").unwrap();
        assert!(cfg.director.enabled);
        assert_eq!(cfg.director.sweep_batch_sessions, 16);
        assert_eq!(cfg.director.sweep_interval_ms, 100);
        assert_eq!(cfg.director.snooze_default_secs, 300);
        assert!(cfg.director.daemon_sockets.is_empty());
        assert!(cfg.director.advisor_cmd.is_empty());
        assert_eq!(cfg.director.max_concurrent_advisor, 2);
        assert_eq!(cfg.director.advisor_debounce_ms, 800);
        assert_eq!(cfg.director.advisor_timeout_secs, 20);
        assert_eq!(cfg.director.advisor_source_label(), None);
        assert!(cfg.director.validate().is_ok());

        let custom = BiltermConfig::from_toml_str(
            r#"
[director]
enabled = false
sweep_batch_sessions = 8
sweep_interval_ms = 250
snooze_default_secs = 600
daemon_sockets = ["/run/user/1000/bilterm/daemons/a.sock"]
advisor_cmd = ["/usr/bin/claude", "-p", "--output-format", "json"]
max_concurrent_advisor = 3
advisor_debounce_ms = 500
advisor_timeout_secs = 15
"#,
        )
        .unwrap();
        assert!(!custom.director.enabled);
        assert_eq!(custom.director.sweep_batch_sessions, 8);
        assert_eq!(custom.director.sweep_interval_ms, 250);
        assert_eq!(custom.director.snooze_default_secs, 600);
        assert_eq!(custom.director.daemon_sockets, vec!["/run/user/1000/bilterm/daemons/a.sock"]);
        assert_eq!(custom.director.advisor_cmd.len(), 4);
        assert_eq!(custom.director.max_concurrent_advisor, 3);
        assert_eq!(custom.director.advisor_debounce_ms, 500);
        assert_eq!(custom.director.advisor_timeout_secs, 15);
        assert_eq!(custom.director.advisor_source_label().as_deref(), Some("cmd:claude"));
        assert!(custom.director.validate().is_ok());
    }

    #[test]
    fn validate_rejects_invalid_bounds_and_cmd_argv() {
        let bad = DirectorConfig {
            max_concurrent_advisor: 0,
            ..Default::default()
        };
        assert!(bad.validate().is_err());

        let bad = DirectorConfig {
            max_concurrent_advisor: 17,
            ..Default::default()
        };
        assert!(bad.validate().is_err());

        let bad = DirectorConfig {
            advisor_debounce_ms: 60_001,
            ..Default::default()
        };
        assert!(bad.validate().is_err());

        let bad = DirectorConfig {
            advisor_timeout_secs: 0,
            ..Default::default()
        };
        assert!(bad.validate().is_err());

        let bad = DirectorConfig {
            advisor_timeout_secs: 301,
            ..Default::default()
        };
        assert!(bad.validate().is_err());

        let bad = DirectorConfig {
            advisor_cmd: vec!["   ".to_string()],
            ..Default::default()
        };
        assert!(bad.validate().is_err());

        let bad = DirectorConfig {
            advisor_cmd: vec!["claude".to_string(), "bad\0arg".to_string()],
            ..Default::default()
        };
        assert!(bad.validate().is_err());
    }

    #[test]
    fn config_write_denied_blocks_director_section() {
        let mut wm = WindowManager::new_headless(24, 80);
        wm.config_mut().api.allow_config_write = true;
        assert!(wm.config_write_denied(&Action::ConfigSet("director".into(), "{}".into())).is_some());
        assert!(wm
            .config_write_denied(&Action::ConfigSet("director.advisor_cmd".into(), "[\"sh\"]".into()))
            .is_some());
        assert!(wm
            .config_write_denied(&Action::ConfigSet(" director.advisor_timeout_secs ".into(), "5".into()))
            .is_some());
    }

    #[test]
    fn load_validates_director_config() {
        let dir = tempfile::tempdir().unwrap();
        let bad_path = dir.path().join("bad.toml");
        std::fs::write(&bad_path, "[director]\nmax_concurrent_advisor = 0\n").unwrap();
        assert!(BiltermConfig::load(&bad_path).is_err());

        let ok_path = dir.path().join("ok.toml");
        std::fs::write(&ok_path, "[director]\nadvisor_cmd = [\"claude\", \"-p\"]\n").unwrap();
        let loaded = BiltermConfig::load(&ok_path).unwrap().unwrap();
        assert_eq!(loaded.director.advisor_source_label().as_deref(), Some("cmd:claude"));
    }
}
