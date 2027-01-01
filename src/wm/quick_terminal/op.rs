//! `QuickOp`: every user-triggerable quick-terminal operation (`QT1`, `UNI-R01`).
//!
//! Keys, mouse chips, `:quake ...`, `quick.*` RPC / ctl and the MCP `quick_*` actions all lower to
//! `Action::QuickTerminal(QuickOp)` and run through [`WindowManager::apply_quick_op`].

use super::{FloatRect, QuickPreset, QuickTerminal};
use crate::pty::PtyConfig;
use crate::wm::WindowManager;

/// One quick-terminal operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QuickOp {
    Toggle,
    Show,
    Hide,
    /// Show and focus (the visible quick terminal always has focus).
    Focus,
    /// Minimize to the session tray (`QT3`).
    Minimize,
    /// Restore from the session tray (`QT3`).
    Restore,
    /// Pick a sizing preset (also shows the quick terminal).
    Size(QuickPreset),
    /// Set the drop-down height in percent (`15..=95`, clamped) and use the `drop` preset.
    DropHeight(u16),
    /// Set the `float` geometry (percent of the workspace) and switch to the float preset.
    SetFloatRect(FloatRect),
    /// Open the directory picker (`:find dir`) to jump the quick terminal (`QT2`).
    Picker,
    /// List session working directories on the status line (`:quake cwds`, `QT2`).
    Cwds,
    /// Change the quick terminal's working directory (`:quake cd <dir> [--new]`, `QT2`).
    Cd { path: String, new: bool },
    /// Report state on the status line.
    State,
}

fn quote_colon_path(path: &str) -> String {
    if path.is_empty() || path.chars().any(|c| c.is_whitespace() || matches!(c, '\'' | '"')) {
        format!("'{}'", path.replace('\'', "'\\''"))
    } else {
        path.to_string()
    }
}

impl QuickOp {
    /// `true` when executing this op writes into the quick terminal PTY (`[api] allow_quick_terminal_write`).
    pub fn is_pty_write(&self) -> bool {
        matches!(self, Self::Cd { .. })
    }

    /// Canonical `:quake ...` spelling (parses back to the same op).
    pub fn colon_form(&self) -> String {
        match self {
            Self::Toggle => ":quake".to_string(),
            Self::Show => ":quake show".to_string(),
            Self::Hide => ":quake hide".to_string(),
            Self::Focus => ":quake focus".to_string(),
            Self::Minimize => ":quake min".to_string(),
            Self::Restore => ":quake restore".to_string(),
            Self::DropHeight(p) => format!(":quake size drop {p}"),
            Self::Size(p) => format!(":quake size {}", p.label()),
            Self::SetFloatRect(r) => format!(":quake size float {} {} {} {}", r.x, r.y, r.w, r.h),
            Self::Picker => ":quake cd".to_string(),
            Self::Cwds => ":quake cwds".to_string(),
            Self::Cd { path, new: false } => format!(":quake cd {}", quote_colon_path(path)),
            Self::Cd { path, new: true } => format!(":quake cd {} --new", quote_colon_path(path)),
            Self::State => ":quake state".to_string(),
        }
    }

    /// Window-mode key (only honoured while the quick terminal is focused) -> op.
    pub fn from_window_mode_key(c: char) -> Option<Self> {
        if c == 'g' {
            return Some(Self::Picker);
        }
        if c == '_' {
            return Some(Self::Minimize);
        }
        QuickPreset::from_window_mode_key(c).map(Self::Size)
    }
}

/// Snapshot returned by `quick.state` / `:quake state`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuickState {
    pub visible: bool,
    pub spawned: bool,
    pub preset: QuickPreset,
    pub height_pct: u16,
    pub float_rect: FloatRect,
    pub session: String,
    pub scope: crate::config::QuickScope,
    pub password_pending: bool,
}

impl WindowManager {
    /// `true` while the quick terminal is hidden/minimized and waiting on a password prompt (`QT3`).
    pub fn quick_has_pending_password(&self) -> bool {
        !self.is_quick_terminal_visible() && self.quick_terminal.pane.is_password_prompt()
    }

    /// Snapshot of the active session's quick terminal.
    pub fn quick_state(&self) -> QuickState {
        let qt = &self.quick_terminal;
        QuickState {
            visible: qt.visible,
            spawned: qt.spawned,
            preset: qt.preset,
            height_pct: qt.height_pct,
            float_rect: qt.float_rect.unwrap_or_default(),
            session: self.config.history_session.clone(),
            scope: self.config.quick_terminal.scope,
            password_pending: self.quick_has_pending_password(),
        }
    }

    /// Runs one [`QuickOp`]; returns a status line for ops that report (and records errors for automation).
    pub fn apply_quick_op(&mut self, op: QuickOp) -> Option<String> {
        if !matches!(op, QuickOp::Cd { new: true, .. }) {
            self.quick_terminal.confirm_respawn = None;
        }
        match op {
            QuickOp::Toggle if self.quick_terminal.visible => self.quick_hide(),
            QuickOp::Toggle | QuickOp::Show | QuickOp::Focus => {
                if self.quick_terminal.preset == QuickPreset::Minimize || self.window_manage.tray.contains_quick() {
                    self.quick_restore();
                } else {
                    self.quick_show();
                }
            }
            QuickOp::Hide => self.quick_hide(),
            QuickOp::Minimize | QuickOp::Size(QuickPreset::Minimize) => self.quick_minimize(),
            QuickOp::Restore => self.quick_restore(),
            QuickOp::Size(p) => {
                let removed = self.tray_remove_quick_quiet();
                self.quick_terminal.restore_preset = None;
                self.quick_terminal.preset = p;
                self.quick_show();
                if removed {
                    self.after_tray_change();
                }
            }
            QuickOp::DropHeight(pct) => {
                let removed = self.tray_remove_quick_quiet();
                self.quick_terminal.restore_preset = None;
                self.quick_terminal.height_pct = pct.clamp(15, 95);
                self.quick_terminal.preset = QuickPreset::Drop;
                self.quick_show();
                if removed {
                    self.after_tray_change();
                }
            }
            QuickOp::SetFloatRect(r) => {
                let removed = self.tray_remove_quick_quiet();
                self.quick_terminal.restore_preset = None;
                self.quick_terminal.float_rect = Some(r.clamped());
                self.quick_terminal.preset = QuickPreset::Float;
                self.quick_show();
                if removed {
                    self.after_tray_change();
                }
            }
            QuickOp::Picker => {
                let _ = self.apply(crate::action::Action::Find(crate::wm::find_cmd::FindOp::Open {
                    kind: crate::wm::find_cmd::FindKind::Dir,
                    query: String::new(),
                }));
            }
            QuickOp::Cwds => {
                let entries = self.session_cwds(None);
                let msg = if entries.is_empty() {
                    "cwds: none".to_string()
                } else {
                    entries
                        .iter()
                        .take(5)
                        .map(|e| format!("{} [{}]", e.display, e.source.tag()))
                        .collect::<Vec<_>>()
                        .join(" | ")
                };
                return Some(msg);
            }
            QuickOp::Cd { path, new } => match self.quick_cd(&path, new) {
                Ok(msg) => return Some(msg),
                Err(err) => {
                    self.record_automation_error(err.clone());
                    return Some(err);
                }
            },
            QuickOp::State => {
                let s = self.quick_state();
                return Some(format!(
                    "quick terminal: {} preset={} session={} scope={:?}",
                    if s.visible { "visible" } else { "hidden" },
                    s.preset.label(),
                    s.session,
                    s.scope
                ));
            }
        }
        None
    }

    /// `Action::QuickTerminal` executor: runs the op and shows any report on the status line.
    pub fn run_quick_op(&mut self, op: QuickOp) -> bool {
        if let Some(msg) = self.apply_quick_op(op) {
            self.active_pane_mut().set_status_message(Some(msg));
        }
        false
    }

    pub(crate) fn quick_hide(&mut self) {
        self.quick_terminal.visible = false;
    }

    /// Minimizes the quick terminal into the session tray (or behaves as hide when tray is off).
    pub(crate) fn quick_minimize(&mut self) {
        if self.quick_terminal.preset != QuickPreset::Minimize {
            self.quick_terminal.restore_preset = Some(self.quick_terminal.preset);
        }
        self.quick_terminal.preset = QuickPreset::Minimize;
        self.quick_terminal.visible = false;
        if self.tray_enabled() {
            self.tray_minimize_quick_quiet();
            self.after_tray_change();
        }
    }

    /// Restores the quick terminal from the session tray and shows it with its previous preset.
    pub(crate) fn quick_restore(&mut self) {
        self.tray_remove_quick_quiet();
        if self.quick_terminal.preset == QuickPreset::Minimize {
            self.quick_terminal.preset = self.quick_terminal.restore_preset.take().unwrap_or(QuickPreset::Drop);
        }
        self.window_manage.tray.focused = false;
        self.quick_show();
        self.after_tray_change();
    }

    /// Shows the quick terminal, spawning its shell on first use, and reflows its PTY.
    pub(crate) fn quick_show(&mut self) {
        self.quick_ensure_spawned();
        self.quick_terminal.visible = true;
        self.reflow_default_viewport();
    }

    /// First-use spawn: the shell starts in the restored cwd, else the focused window's cwd.
    /// Model-only (headless) workspaces never spawn.
    fn quick_ensure_spawned(&mut self) {
        if self.quick_terminal.spawned || self.model_only_panes() {
            return;
        }
        let cwd = self
            .quick_terminal
            .spawn_cwd
            .clone()
            .filter(|p| crate::fs_guard::may_be_dir(p))
            .or_else(|| Some(self.active_pane().resolve_cwd()).filter(|p| crate::fs_guard::may_be_dir(p)));
        let (rows, cols) = self.default_size;
        let cfg = PtyConfig { rows: rows + 1, cols, cwd, ..Default::default() };
        let Ok(mut qt) = QuickTerminal::spawn(cfg) else { return };
        let old = &self.quick_terminal;
        qt.visible = old.visible;
        qt.height_pct = old.height_pct;
        qt.preset = old.preset;
        qt.restore_preset = old.restore_preset;
        qt.float_rect = old.float_rect;
        self.quick_terminal = qt;
        self.configure_quick_terminal();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colon_forms_are_stable() {
        assert_eq!(QuickOp::Size(QuickPreset::HalfBottom).colon_form(), ":quake size half-h bottom");
        assert_eq!(QuickOp::Toggle.colon_form(), ":quake");
        assert_eq!(QuickOp::Minimize.colon_form(), ":quake min");
        assert_eq!(QuickOp::Restore.colon_form(), ":quake restore");
    }

    #[test]
    fn window_mode_keys_map_to_presets() {
        assert_eq!(QuickOp::from_window_mode_key('F'), Some(QuickOp::Size(QuickPreset::Full)));
        assert_eq!(QuickOp::from_window_mode_key('D'), Some(QuickOp::Size(QuickPreset::Drop)));
        assert_eq!(QuickOp::from_window_mode_key('_'), Some(QuickOp::Minimize));
        assert_eq!(QuickOp::from_window_mode_key('z'), None);
    }
}
