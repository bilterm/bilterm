//! `[director]` TOML configuration (Spec 1).

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DirectorConfig {
    pub enabled: bool,
    pub sweep_batch_sessions: usize,
    pub sweep_interval_ms: u64,
    pub snooze_default_secs: u64,
    /// Optional explicit Unix socket paths for multi-daemon federation.
    pub daemon_sockets: Vec<String>,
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
            auto: Default::default(),
        }
    }
}
