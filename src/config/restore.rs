//! `[restore]` config section (R1): how a restored session relaunches what was running.
//!
//! `mode = "resume"` (default) relaunches agents, ssh sessions and watchers on their own, paced
//! by the restore scheduler (`wm::restore_sched`), and parks every other typed command (pre-typed
//! in the prompt, never run) unless `session_restore_processes = true`. `layout-only` parks
//! everything; `off` neither queues nor parks. `background = "on-focus"` restores panes of
//! unfocused sessions when the session is first focused; `"trickle"` also lets them start once
//! the focused session has drained.

use serde::{Deserialize, Serialize};

/// What a restore does with saved running commands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RestoreMode {
    #[default]
    Resume,
    LayoutOnly,
    Off,
}

/// Which unfocused sessions start in the background.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RestoreBackground {
    #[default]
    OnFocus,
    Trickle,
}

/// `[restore]` settings.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RestoreConfig {
    pub mode: RestoreMode,
    pub background: RestoreBackground,
    /// Agents that may be starting at once.
    pub agent_concurrency: usize,
    /// Minimum milliseconds between two agent launches (plus up to 1 s of jitter).
    pub agent_spacing_ms: u64,
    /// Defer launches while load average per core is at or above this.
    pub load_ceiling: f64,
}

/// `load_ceiling` is a plain finite number from the config file, so equality is total in practice.
impl Eq for RestoreConfig {}

impl Default for RestoreConfig {
    fn default() -> Self {
        Self {
            mode: RestoreMode::Resume,
            background: RestoreBackground::OnFocus,
            agent_concurrency: 2,
            agent_spacing_ms: 2_000,
            load_ceiling: 0.75,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::BiltermConfig;

    #[test]
    fn defaults_parse_round_trip_and_invalid() {
        let d = BiltermConfig::default();
        assert_eq!(d.restore, RestoreConfig::default());
        let cfg: BiltermConfig = toml::from_str(
            "[restore]\nmode = \"layout-only\"\nbackground = \"trickle\"\nagent_concurrency = 3\nagent_spacing_ms = 500\nload_ceiling = 1.5\n",
        )
        .unwrap();
        assert_eq!(cfg.restore.mode, RestoreMode::LayoutOnly);
        assert_eq!(cfg.restore.background, RestoreBackground::Trickle);
        assert_eq!((cfg.restore.agent_concurrency, cfg.restore.agent_spacing_ms), (3, 500));
        let back: BiltermConfig = toml::from_str(&toml::to_string(&cfg).unwrap()).unwrap();
        assert_eq!(back.restore, cfg.restore);
        assert!(toml::from_str::<BiltermConfig>("[restore]\nmode = \"nope\"\n").is_err());
    }
}
