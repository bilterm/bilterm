//! The overlay registry (`INPUT-C1`): everything drawn above the panes, listed once. Pointer
//! containment, window mouse dispatch and the GUI pane-pixel occlusion all read it.
//!
//! A new overlay must join [`Overlay`]: a new [`KeyboardOwner`] or [`Modal`] variant does not compile
//! until it is mapped here, and `overlays_tests` fails when the workspace renderer draws something
//! the registry does not claim.

use ratatui::layout::Rect;

use crate::ui::typography::{PanelTarget, scaled_panel_real_rect};

use super::keyboard_focus::KeyboardOwner;
use super::{Modal, WindowManager};

/// Declares the enum and [`Overlay::ALL`] from one list, so a variant cannot be missing from it.
macro_rules! overlay_registry {
    ($($variant:ident),+ $(,)?) => {
        /// One surface drawn above the panes.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Overlay { $($variant),+ }

        impl Overlay {
            /// Every overlay, bottom to top: the order `WorkspaceWidget` draws them in.
            pub const ALL: &'static [Overlay] = &[$(Self::$variant),+];
        }
    };
}

overlay_registry! {
    Drawer, DrawerPreview, TrayStrip, QuickTerminal, MenubarDropdown, AgentsWindow, AgentsList,
    SessionMap, Fonts, Daemon, Director, CommandWindow, Clipboard, Wall, TrafficMonitor, GroupView, ScriptStudio,
    AgentsHud, Modal, WhichKey, McpConsole, WallNotice, ContextMenu, RenameDialog, LinkMenu,
}

impl Overlay {
    /// The panel whose own font scale (GUI only) sizes this overlay.
    const fn panel_target(self) -> Option<PanelTarget> {
        Some(match self {
            Self::Drawer => PanelTarget::Drawer,
            Self::McpConsole => PanelTarget::Mcp,
            Self::AgentsWindow => PanelTarget::Agents,
            Self::AgentsList => PanelTarget::AgentsList,
            Self::SessionMap => PanelTarget::SessionMap,
            Self::Clipboard => PanelTarget::Clipboard,
            Self::TrafficMonitor => PanelTarget::Traffic,
            _ => return None,
        })
    }

    /// The screen cells the overlay occupies for the pointer; `None` while it is closed. A scaled
    /// panel (GUI) is laid out in its own virtual grid and mapped back to real cells.
    pub fn rect(self, wm: &WindowManager, screen: Rect) -> Option<Rect> {
        let ws = wm.shell_layout(screen).workspace;
        match self.panel_target().map(|t| (t, wm.scale_pct(t))) {
            Some((target, scale)) if scale != 100 => self
                .rect_in(wm, screen, wm.panel_virtual_area(ws, target))
                .map(|r| scaled_panel_real_rect(ws, r, scale)),
            _ => self.rect_in(wm, screen, ws),
        }
    }

    /// The cells the overlay paints, for renderers that must not draw over it. Differs from
    /// [`Self::rect`] for the rename dialog, which captures the whole screen.
    pub fn drawn_rect(self, wm: &WindowManager, screen: Rect) -> Option<Rect> {
        match self {
            Self::RenameDialog => {
                wm.rename_dialog().map(|d| crate::ui::rename_dialog_ui::rename_dialog_rect(screen, d))
            }
            _ => self.rect(wm, screen),
        }
    }

    /// The overlay's rect with its panel laid out in `ws`.
    fn rect_in(self, wm: &WindowManager, screen: Rect, ws: Rect) -> Option<Rect> {
        match self {
            Self::Drawer => wm.drawer_rect(ws),
            Self::DrawerPreview => wm.drawer_preview_rect(ws),
            Self::TrayStrip => wm.tray_strip_rect(ws),
            Self::QuickTerminal => wm.is_quick_terminal_visible().then(|| wm.quick_terminal().overlay_rect(ws)),
            Self::MenubarDropdown => {
                wm.menubar_open_category().map(|c| crate::ui::modals::menubar_dropdown_rect(c, ws))
            }
            Self::AgentsWindow => wm.agents_window_rect(ws),
            Self::AgentsList => wm.agents_list_rect(ws),
            Self::SessionMap => wm.session_map_rect(ws),
            Self::Fonts => wm.fonts_window_rect(ws),
            Self::Daemon => wm.daemon_window_rect(ws),
            Self::CommandWindow => wm.command_window_rect(ws),
            Self::Clipboard => wm.clipboard_window_rect(ws),
            Self::Wall => wm.wall_window_rect(ws),
            Self::WallNotice => wm.wall_notice_rect(ws),
            Self::TrafficMonitor => wm.traffic_monitor_rect(ws),
            Self::GroupView => wm.group_view_rect(ws),
            Self::ScriptStudio => wm.script_studio_rect(ws),
            Self::AgentsHud => wm.agents_hud_rect(ws),
            Self::Director => wm.director_window_rect(ws),
            Self::Modal => wm.active_modal_rect(ws),
            Self::WhichKey => crate::ui::which_key_ui::which_key_rect(wm, ws),
            Self::McpConsole => wm.mcp_console().panel_rect(ws),
            Self::ContextMenu => {
                crate::ui::drawer::navigator::standalone_context_menu_layout(wm, screen).map(|m| m.rect)
            }
            // The dialog captures the whole screen while it is open.
            Self::RenameDialog => wm.rename_dialog_open().then_some(screen),
            Self::LinkMenu => wm
                .link_menu()
                .and_then(|m| crate::ui::link_menu_ui::link_menu_layout(m, screen))
                .map(|l| l.rect),
        }
    }

    /// Whether the GUI draws this overlay in its own grid, at a panel font scale other than 100 %.
    pub fn is_scaled(self, wm: &WindowManager) -> bool {
        self.panel_target().is_some_and(|t| wm.scale_pct(t) != 100)
    }

    /// `true` when a pointer event on the overlay that no handler claimed is swallowed. The quick
    /// terminal is not: it is a pane, and hit-testing routes its events into it.
    pub const fn swallows_pointer(self) -> bool {
        !matches!(self, Self::QuickTerminal)
    }

    /// The overlay a keyboard owner is drawn as; `None` only for the pane.
    pub const fn for_owner(owner: KeyboardOwner) -> Option<Overlay> {
        Some(match owner {
            KeyboardOwner::Pane => return None,
            KeyboardOwner::AgentsHud => Self::AgentsHud,
            KeyboardOwner::CommandWindow => Self::CommandWindow,
            KeyboardOwner::Clipboard => Self::Clipboard,
            KeyboardOwner::Wall => Self::Wall,
            KeyboardOwner::TrafficMonitor => Self::TrafficMonitor,
            KeyboardOwner::GroupView => Self::GroupView,
            KeyboardOwner::Fonts => Self::Fonts,
            KeyboardOwner::Daemon => Self::Daemon,
            KeyboardOwner::ScriptStudio => Self::ScriptStudio,
            KeyboardOwner::AgentsList => Self::AgentsList,
            KeyboardOwner::SessionMap => Self::SessionMap,
            KeyboardOwner::AgentsWindow => Self::AgentsWindow,
            KeyboardOwner::Drawer => Self::Drawer,
            KeyboardOwner::McpConsole => Self::McpConsole,
            KeyboardOwner::Director => Self::Director,
            KeyboardOwner::Tray => Self::TrayStrip,
        })
    }

    /// The overlay a workspace modal is drawn as; `None` only for no modal.
    pub const fn for_modal(modal: &Modal) -> Option<Overlay> {
        Some(match modal {
            Modal::None => return None,
            Modal::Menubar { .. } => Self::MenubarDropdown,
            Modal::Help { .. }
            | Modal::Version { .. }
            | Modal::Inspector { .. }
            | Modal::Palette { .. }
            | Modal::ExitGuard(_)
            | Modal::Find { .. }
            | Modal::SessionList { .. }
            | Modal::TmuxManager { .. }
            | Modal::DirectorConsole
            | Modal::PromptPopup
            | Modal::QuitConfirm(_) => Self::Modal,
        })
    }
}

/// What input containment remembers between two events.
#[derive(Default)]
pub(crate) struct InputCapture {
    /// The current press was consumed, so its drag and release must not reach a pane.
    press_swallowed: bool,
    /// The last key was kept from the pane because a window holds the keyboard.
    key_refused: bool,
}

impl WindowManager {
    pub(crate) fn press_swallowed(&self) -> bool {
        self.input_capture.press_swallowed
    }

    pub(crate) fn set_press_swallowed(&mut self, swallowed: bool) {
        self.input_capture.press_swallowed = swallowed;
    }

    pub(crate) fn note_key_refused(&mut self) {
        self.input_capture.key_refused = true;
    }

    /// Whether a key was refused since the last call (RPC key injection reports it).
    pub(crate) fn take_key_refused(&mut self) -> bool {
        std::mem::take(&mut self.input_capture.key_refused)
    }
}

#[cfg(test)]
#[path = "overlays_tests.rs"]
mod tests;
