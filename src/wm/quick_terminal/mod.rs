//! Per-session Guake/Quake-style quick terminal (`WM-05`, `QT1`).

mod cd;
mod cwds;
mod op;
mod preset;

use std::path::PathBuf;

use ratatui::layout::Rect;
use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::pane::CompositePane;
use crate::pty::PtyConfig;
use crate::wm::WindowManager;

pub use cd::{format_cd_command, quick_terminal_idle_check, validate_local_dir};
pub use cwds::{CwdEntry, git_repo_root};
pub use op::{QuickOp, QuickState};
pub use preset::{FloatRect, QuickPreset, quick_rect};

/// Persistent Guake/Quake-style quick terminal (`WM-05`).
///
/// Toggles over the workspace via `Alt+\`` / `Ctrl+Space` / `:quake` for rapid "by-the-way" shell
/// commands while keeping its underlying PTY process alive when hidden. Each session owns one
/// (`[quick_terminal] scope = "session"`); it is parked and restored with its session.
pub struct QuickTerminal {
    pub pane: CompositePane,
    pub visible: bool,
    /// Height of the `drop` preset as a percentage of the workspace height (`20..=80`, default `40`).
    pub height_pct: u16,
    /// Sizing preset (default [`QuickPreset::Drop`]).
    pub preset: QuickPreset,
    /// Preset to return to after restoring from [`QuickPreset::Minimize`].
    pub restore_preset: Option<QuickPreset>,
    /// Geometry used by [`QuickPreset::Float`]; `None` = the default centered 60% x 60%.
    pub float_rect: Option<FloatRect>,
    /// `false` while the pane is a model-only placeholder awaiting its first toggle (lazy spawn).
    pub spawned: bool,
    /// Directory the lazily spawned shell starts in (restored session), else the focused window's.
    pub spawn_cwd: Option<PathBuf>,
    /// Target directory awaiting a second `--new` confirmation while a foreground job is running.
    pub confirm_respawn: Option<PathBuf>,
}

impl QuickTerminal {
    /// A not-yet-spawned quick terminal (model-only pane; also the headless test default).
    pub fn new_headless(rows: u16, cols: u16) -> Self {
        let overlay_rows = ((u32::from(rows) * 40) / 100).max(5) as u16;
        let mut pane = CompositePane::new_headless(0, overlay_rows, cols);
        pane.set_title("QUAKE QUICK TERM [~]");
        Self {
            pane,
            visible: false,
            height_pct: 40,
            preset: QuickPreset::Drop,
            restore_preset: None,
            float_rect: None,
            spawned: false,
            spawn_cwd: None,
            confirm_respawn: None,
        }
    }

    pub fn spawn(mut cfg: PtyConfig) -> Result<Self> {
        let overlay_rows = ((u32::from(cfg.rows) * 40) / 100).max(5) as u16;
        cfg.rows = overlay_rows;
        let mut pane = CompositePane::spawn(0, cfg)?;
        pane.set_title("QUAKE QUICK TERM [~]");
        let mut qt = Self::new_headless(overlay_rows, 1);
        qt.pane = pane;
        qt.spawned = true;
        Ok(qt)
    }

    /// Toggles visibility without terminating or resetting the underlying PTY session.
    pub fn toggle(&mut self) {
        self.visible = !self.visible;
    }

    /// Outer rectangle of the quick terminal inside the workspace area `screen`.
    pub fn overlay_rect(&self, screen: Rect) -> Rect {
        quick_rect(self.preset, screen, self.height_pct, self.float_rect.unwrap_or_default())
    }
}

/// Session-file form of a quick terminal (`[quick_terminal]` in a saved session). Scrollback is
/// never saved (it may hold secrets typed around `sudo`); the shell respawns on the first toggle.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedQuickTerminal {
    /// [`QuickPreset::label`] spelling.
    pub preset: String,
    /// [`QuickPreset::label`] spelling to restore when `preset == "min"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restore_preset: Option<String>,
    /// `[x, y, w, h]` percent of the workspace for the float preset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub float_rect: Option<[u16; 4]>,
    /// Directory the shell restarts in.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub cwd: String,
}

impl WindowManager {
    /// Saved form of the active quick terminal; `None` while it is default and never used.
    pub(crate) fn quick_terminal_saved(&self) -> Option<SavedQuickTerminal> {
        Self::saved_form_of_quick_terminal(&self.quick_terminal)
    }

    /// [`Self::quick_terminal_saved`] for any session's quick terminal.
    pub(crate) fn saved_form_of_quick_terminal(qt: &QuickTerminal) -> Option<SavedQuickTerminal> {
        if qt.preset == QuickPreset::Drop && qt.float_rect.is_none() && !qt.spawned {
            return None;
        }
        let cwd = if qt.spawned {
            qt.pane.resolve_cwd().to_string_lossy().into_owned()
        } else {
            qt.spawn_cwd.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
        };
        let restore_preset = (qt.preset == QuickPreset::Minimize)
            .then(|| qt.restore_preset.map(|p| p.label().to_string()))
            .flatten();
        Some(SavedQuickTerminal {
            preset: qt.preset.label().to_string(),
            restore_preset,
            float_rect: qt.float_rect.map(|r| [r.x, r.y, r.w, r.h]),
            cwd,
        })
    }

    /// Applies a saved quick terminal (hidden; the shell spawns on the first toggle).
    pub(crate) fn restore_quick_terminal(&mut self, saved: Option<&SavedQuickTerminal>) {
        let Some(s) = saved else { return };
        let words: Vec<&str> = s.preset.split_whitespace().collect();
        let qt = &mut self.quick_terminal;
        qt.preset = QuickPreset::parse(&words).unwrap_or_default();
        qt.restore_preset = s
            .restore_preset
            .as_deref()
            .and_then(|raw| {
                let words: Vec<&str> = raw.split_whitespace().collect();
                QuickPreset::parse(&words)
            })
            .filter(|p| *p != QuickPreset::Minimize);
        if qt.preset == QuickPreset::Minimize {
            qt.visible = false;
        }
        qt.float_rect = s.float_rect.map(|[x, y, w, h]| FloatRect { x, y, w, h }.clamped());
        if !qt.spawned && !s.cwd.is_empty() {
            qt.spawn_cwd = Some(PathBuf::from(&s.cwd));
        }
    }

    /// Parks the active session's quick terminal (per-session scope) and installs a fresh,
    /// unspawned one for whatever session is built next. `None` under `scope = "global"`.
    pub(crate) fn take_quick_terminal_for_park(&mut self) -> Option<QuickTerminal> {
        if self.config.quick_terminal.scope == crate::config::QuickScope::Global {
            self.tray_remove_quick_quiet();
            return None;
        }
        let (rows, cols) = self.default_size;
        let fresh = QuickTerminal::new_headless(rows, cols);
        let parked = std::mem::replace(&mut self.quick_terminal, fresh);
        self.configure_quick_terminal();
        Some(parked)
    }

    /// Re-applies the live config to the (possibly replaced) quick terminal pane.
    pub(crate) fn configure_quick_terminal(&mut self) {
        let settings = self.config.history_settings();
        let (mode, smart, images) =
            (self.config.scroll_mode, self.config.smart_ctrl_v_paste, self.config.clipboard.images.settings());
        let pane = &mut self.quick_terminal.pane;
        pane.set_scroll_mode_from_config(mode);
        pane.set_image_paste(images);
        pane.set_smart_ctrl_v_paste(smart);
        Self::attach_history(pane, &settings);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_terminal_preserves_state_across_hide_and_show_toggles() {
        let mut qt = QuickTerminal::new_headless(25, 80);
        assert!(!qt.visible);
        qt.toggle();
        assert!(qt.visible);

        qt.pane.process_pty_output(b"PERSISTENT_QUAKE_OUTPUT\r\n");
        qt.pane.prompt_mut().insert_str("htop");
        qt.toggle();
        assert!(!qt.visible);

        // Toggle back on: PTY canvas and prompt state remain intact
        qt.toggle();
        assert!(qt.visible);
        assert!(qt.pane.vt().contents().contains("PERSISTENT_QUAKE_OUTPUT"));
        assert_eq!(qt.pane.prompt().text(), "htop");
    }

}
