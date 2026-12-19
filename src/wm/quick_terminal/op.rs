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
}

impl WindowManager {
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
        }
    }

    /// Runs one [`QuickOp`]; returns a status line for ops that report (and records errors for automation).
    pub fn apply_quick_op(&mut self, op: QuickOp) -> Option<String> {
        if !matches!(op, QuickOp::Cd { new: true, .. }) {
            self.quick_terminal.confirm_respawn = None;
        }
        match op {
            QuickOp::Toggle if self.quick_terminal.visible => self.quick_hide(),
            QuickOp::Toggle | QuickOp::Show | QuickOp::Focus => self.quick_show(),
            QuickOp::Hide => self.quick_hide(),
            QuickOp::Size(p) => {
                self.quick_terminal.preset = p;
                self.quick_show();
            }
            QuickOp::DropHeight(pct) => {
                self.quick_terminal.height_pct = pct.clamp(15, 95);
                self.quick_terminal.preset = QuickPreset::Drop;
                self.quick_show();
            }
            QuickOp::SetFloatRect(r) => {
                self.quick_terminal.float_rect = Some(r.clamped());
                self.quick_terminal.preset = QuickPreset::Float;
                self.quick_show();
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
            .filter(|p| p.is_dir())
            .or_else(|| Some(self.active_pane().resolve_cwd()).filter(|p| p.is_dir()));
        let (rows, cols) = self.default_size;
        let cfg = PtyConfig { rows: rows + 1, cols, cwd, ..Default::default() };
        let Ok(mut qt) = QuickTerminal::spawn(cfg) else { return };
        let old = &self.quick_terminal;
        qt.visible = old.visible;
        qt.height_pct = old.height_pct;
        qt.preset = old.preset;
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
    }

    #[test]
    fn window_mode_keys_map_to_presets() {
        assert_eq!(QuickOp::from_window_mode_key('F'), Some(QuickOp::Size(QuickPreset::Full)));
        assert_eq!(QuickOp::from_window_mode_key('D'), Some(QuickOp::Size(QuickPreset::Drop)));
        assert_eq!(QuickOp::from_window_mode_key('z'), None);
    }
}
