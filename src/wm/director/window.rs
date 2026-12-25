//! Floating mode of the Director console: the same console, drawn as a non-modal side window that
//! stays above the panes (and across session switches) like the agents window.
//!
//! State is `active` + `focused` + an optional user geometry; the console content lives in
//! [`super::DirectorConsoleState`] and is drawn and driven by the modal's code
//! (`ui::director_console`, `input::director_console`). The window can be dragged by its top
//! border and resized by its bottom/right edges and corner, or set with `:director move|size`; every
//! position is clamped to the workspace, so a resized terminal never strands it off screen. Open
//! state and geometry persist in `<session_dir>/ui/director_window.toml` (private, atomic).
//! Everything is reachable as [`super::op::DirectorOp`] (`Float`, `Unfloat`, `Close`, `Move`, `Size`).

use ratatui::layout::Rect;
use serde::{Deserialize, Serialize};

use crate::wm::WindowManager;

/// Smallest window (the console's own minimum, `ui::director_console::MIN_AREA`).
pub const MIN_SIZE: (u16, u16) = (48, 10);

/// User geometry, in workspace cells relative to the workspace origin. A field left `None` keeps the
/// default placement for that axis.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectorWindowGeom {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub w: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub h: Option<u16>,
}

/// What a pointer press on the window grabbed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DirectorGrab {
    /// Top border: move; the offset is where inside the window the pointer took hold.
    Move { dx: u16, dy: u16 },
    /// Right edge, bottom edge or the corner: resize with the top-left corner fixed.
    Resize { right: bool, bottom: bool },
}

/// Floating console state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DirectorWindowState {
    /// The window is open (drawn above the panes).
    pub active: bool,
    /// The window owns the keyboard.
    pub focused: bool,
    pub geom: DirectorWindowGeom,
    /// A drag in progress (never saved).
    pub grab: Option<DirectorGrab>,
}

impl DirectorWindowState {
    /// `true` when key input should be routed to the window.
    pub fn captures_input(&self) -> bool {
        self.active && self.focused
    }

    pub fn blur(&mut self) {
        self.focused = false;
    }
}

/// Smallest workspace in which the window is laid out.
const MIN_WS: (u16, u16) = (40, 10);

/// The default, right-anchored placement.
fn default_rect(ws: Rect) -> Rect {
    let w = ws.width.saturating_sub(4).clamp(60, 100).min(ws.width);
    let h = ws.height.saturating_sub(2).clamp(12, 30).min(ws.height);
    Rect::new(ws.right() - w, ws.y + (ws.height - h) / 2, w, h)
}

/// `geom` laid over the default placement and clamped into `ws` (size first, then position).
pub fn resolve_rect(ws: Rect, geom: &DirectorWindowGeom) -> Rect {
    let d = default_rect(ws);
    let w = geom.w.unwrap_or(d.width).clamp(MIN_SIZE.0.min(ws.width), ws.width);
    let h = geom.h.unwrap_or(d.height).clamp(MIN_SIZE.1.min(ws.height), ws.height);
    let x = geom.x.map_or(d.x, |x| ws.x.saturating_add(x)).min(ws.right() - w);
    let y = geom.y.map_or(d.y, |y| ws.y.saturating_add(y)).min(ws.bottom() - h);
    Rect::new(x.max(ws.x), y.max(ws.y), w, h)
}

/// Which part of `outer` a press at (`col`, `row`) grabs, if any. The top border row moves the
/// window (its two outer cells excepted); the last column/row and the corner resize it.
pub fn grab_at(outer: Rect, col: u16, row: u16) -> Option<DirectorGrab> {
    if !crate::wm::rect_contains(outer, col, row) {
        return None;
    }
    let right = col + 1 == outer.right();
    let bottom = row + 1 == outer.bottom();
    if right || bottom {
        return Some(DirectorGrab::Resize { right, bottom });
    }
    (row == outer.y).then_some(DirectorGrab::Move { dx: col - outer.x, dy: 0 })
}

/// The geometry after the pointer moved to (`col`, `row`) while holding `grab` on a window that
/// was at `outer`. Clamping happens in [`resolve_rect`].
pub fn dragged(ws: Rect, outer: Rect, grab: DirectorGrab, col: u16, row: u16) -> DirectorWindowGeom {
    let mut g = DirectorWindowGeom {
        x: Some(outer.x.saturating_sub(ws.x)),
        y: Some(outer.y.saturating_sub(ws.y)),
        w: Some(outer.width),
        h: Some(outer.height),
    };
    match grab {
        DirectorGrab::Move { dx, dy } => {
            g.x = Some(col.saturating_sub(dx).saturating_sub(ws.x));
            g.y = Some(row.saturating_sub(dy).saturating_sub(ws.y));
        }
        DirectorGrab::Resize { right, bottom } => {
            if right {
                g.w = Some(col.saturating_sub(outer.x) + 1);
            }
            if bottom {
                g.h = Some(row.saturating_sub(outer.y) + 1);
            }
        }
    }
    g
}

/// What is saved between runs.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct PersistedDirectorWindow {
    #[serde(default)]
    open: bool,
    #[serde(default, flatten)]
    geom: DirectorWindowGeom,
}

impl WindowManager {
    pub fn director_window(&self) -> &DirectorWindowState {
        &self.director.window
    }

    /// `true` while the console is open as the floating window.
    pub fn is_director_window_open(&self) -> bool {
        self.director.window.active
    }

    /// Where the floating console is drawn; `None` while closed or when the workspace is too small.
    pub fn director_window_rect(&self, ws: Rect) -> Option<Rect> {
        if !self.director.window.active || ws.width < MIN_WS.0 || ws.height < MIN_WS.1 {
            return None;
        }
        Some(resolve_rect(ws, &self.director.window.geom))
    }

    /// Where the console is drawn right now: the floating window, else the modal.
    pub fn director_console_rect(&self, ws: Rect) -> Option<Rect> {
        if self.director.window.active {
            self.director_window_rect(ws)
        } else if matches!(self.modal, crate::wm::Modal::DirectorConsole) {
            self.active_modal_rect(ws)
        } else {
            None
        }
    }

    /// Moves the console out of the modal into the floating window and gives it the keyboard.
    pub(crate) fn open_director_window(&mut self) {
        if matches!(self.modal, crate::wm::Modal::DirectorConsole) {
            self.modal = crate::wm::Modal::None;
        }
        let geom = self.director.window.geom;
        self.director.window = DirectorWindowState { active: true, focused: true, geom, grab: None };
        self.save_director_window();
    }

    /// Closes the floating window (the keyboard goes back to the pane); the geometry is kept.
    pub(crate) fn close_director_window(&mut self) {
        let geom = self.director.window.geom;
        self.director.window = DirectorWindowState { geom, ..DirectorWindowState::default() };
        self.save_director_window();
    }

    /// Starts a drag/resize when a press at (`col`, `row`) lands on a grab zone of the window.
    pub(crate) fn begin_director_grab(&mut self, ws: Rect, col: u16, row: u16) -> bool {
        let Some(outer) = self.director_window_rect(ws) else { return false };
        let grab = grab_at(outer, col, row);
        self.director.window.grab = grab;
        grab.is_some()
    }

    /// Follows the pointer while a grab is held; the result is clamped into the workspace.
    pub(crate) fn drag_director_window(&mut self, ws: Rect, col: u16, row: u16) {
        let (Some(grab), Some(outer)) = (self.director.window.grab, self.director_window_rect(ws)) else { return };
        self.director.window.geom = dragged(ws, outer, grab, col, row);
        // Store what is drawn, so later workspace changes clamp from the visible placement.
        let shown = resolve_rect(ws, &self.director.window.geom);
        self.director.window.geom = dragged(ws, shown, DirectorGrab::Resize { right: false, bottom: false }, 0, 0);
    }

    /// Ends a grab and saves the result. `false` when none was held.
    pub(crate) fn end_director_grab(&mut self) -> bool {
        let held = self.director.window.grab.take().is_some();
        if held {
            self.save_director_window();
        }
        held
    }

    /// Sets the window position (workspace cells), or `None` back to the default; saves it.
    pub(crate) fn set_director_window_pos(&mut self, pos: Option<[u16; 2]>) {
        let g = &mut self.director.window.geom;
        (g.x, g.y) = pos.map_or((None, None), |[x, y]| (Some(x), Some(y)));
        self.save_director_window();
    }

    /// Sets the window size (columns, rows; clamped when drawn), or `None` back to the default.
    pub(crate) fn set_director_window_size(&mut self, size: Option<[u16; 2]>) {
        let g = &mut self.director.window.geom;
        (g.w, g.h) = size.map_or((None, None), |[w, h]| (Some(w), Some(h)));
        self.save_director_window();
    }

    fn director_window_file(&self) -> Option<std::path::PathBuf> {
        if !self.should_persist_sessions_to_disk() {
            return None;
        }
        Some(self.resolve_session_dir().ok()?.join("ui").join("director_window.toml"))
    }

    /// Saves open state and geometry (best effort; headless managers without a session dir skip it).
    pub(crate) fn save_director_window(&self) {
        let Some(path) = self.director_window_file() else { return };
        let w = &self.director.window;
        let payload = PersistedDirectorWindow { open: w.active, geom: w.geom };
        if let Some(dir) = path.parent() {
            let _ = crate::secure_fs::create_private_dir_all(dir);
        }
        if let Ok(text) = toml::to_string_pretty(&payload) {
            let _ = crate::secure_fs::write_private_file(&path, text.as_bytes());
        }
    }

    /// Restores the saved geometry and, when it was open at the last quit, reopens the window
    /// (without taking the keyboard). Call once at startup.
    pub fn load_director_window(&mut self) {
        let Some(path) = self.director_window_file() else { return };
        let Ok(meta) = std::fs::symlink_metadata(&path) else { return };
        if !meta.file_type().is_file() || meta.len() > 4096 {
            return;
        }
        let Ok(raw) = std::fs::read_to_string(&path) else { return };
        let Ok(saved) = toml::from_str::<PersistedDirectorWindow>(&raw) else { return };
        self.director.window =
            DirectorWindowState { active: saved.open, focused: false, geom: saved.geom, grab: None };
    }
}
