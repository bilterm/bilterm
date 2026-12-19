//! `[windows]` configuration section (`BW2`): per-window float vs session-wide Stacked.

use serde::{Deserialize, Serialize};

/// What `DropZoneKind::Float` (and grip-drag floating) does in a Tiled session (`BW2`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FloatMode {
    /// Float only the target window over the tiled session (`float_layer`).
    Window,
    /// Switch the whole session to `WorkspaceLayoutMode::Stacked` (Legacy default).
    Session,
}

/// `[windows]` section in `config.toml`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowsConfig {
    /// `None` resolves to `"window"` in explicit modern profiles and `"session"` in Legacy.
    pub float_mode: Option<FloatMode>,
}
