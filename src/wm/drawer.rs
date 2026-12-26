//! `navigator`-Style Slide-Out Sessions / Windows / Panes & Fleet Drawer (`DRW-01`, `DRW-02`).
//!
//! Provides a dockable (`Left`, `Right`, `Top`, `Bottom`), multi-policy (`OnDemand`, `Fixed`,
//! `AutoHide`) workspace drawer that either floats over panes (`Overlay` with Borland drop shadow
//! and zero `SIGWINCH`) or carves out workspace geometry (`Push` with automatic pane reflow),
//! rendering high-density telemetry status glyphs for every session, layout window, pane, and
//! remote fleet node.

use std::collections::BTreeMap;

use ratatui::layout::Rect;
use serde::{Deserialize, Serialize};

use crate::pane::{CompositePane, PaneId};
use crate::remote::FleetNodeKind;
use crate::vt::Osc133Phase;
use crate::wm::{WindowManager, WorkspaceLayoutMode};

pub mod navigator;
mod host_rows;
pub mod nav;
pub mod menu;
pub mod preview;
mod ops;
mod saved_windows;
mod drag;
pub(crate) mod viewport;
pub use drag::DropHint;
pub(crate) mod navigator_detail;
pub use navigator::{CommsIndicator, DrawerStyle, NavigatorLevel, NavigatorRowMeta};
pub use nav::{DrawerNavOp, ENTER_DOUBLE_TAP_WINDOW};
pub use menu::{NavigatorMenu, NavigatorMenuEntry};
pub use preview::{DrawerPreviewState, DrawerPreviewTarget};

/// 10-frame Braille activity spinner glyphs (`DRW-02`).
pub const BRAILLE_SPINNER_FRAMES: [char; 10] = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];

/// 6-level output throughput sparkline bar glyphs (`DRW-02`).
pub const SPARKLINE_BARS: [char; 6] = ['▁', '▂', '▃', '▅', '▆', '▇'];

/// Screen edge where the slide-out drawer docks (`DRW-01`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DrawerEdge {
    #[default]
    Left,
    Right,
    Top,
    Bottom,
}

impl DrawerEdge {
    pub const fn cycle(self) -> Self {
        match self { Self::Left => Self::Right, Self::Right => Self::Top, Self::Top => Self::Bottom, Self::Bottom => Self::Left }
    }
    pub const fn is_vertical(self) -> bool { matches!(self, Self::Left | Self::Right) }
    pub const fn label(self) -> &'static str {
        match self { Self::Left => "Left", Self::Right => "Right", Self::Top => "Top", Self::Bottom => "Bottom" }
    }
}

/// Visibility policy for the slide-out drawer (`DRW-01`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DrawerVisibilityMode {
    #[default]
    OnDemand,
    Fixed,
    AutoHide,
}

impl DrawerVisibilityMode {
    pub const fn toggle_pin(self) -> Self {
        match self { Self::Fixed => Self::AutoHide, Self::OnDemand | Self::AutoHide => Self::Fixed }
    }
    pub const fn cycle(self) -> Self {
        match self { Self::OnDemand => Self::Fixed, Self::Fixed => Self::AutoHide, Self::AutoHide => Self::OnDemand }
    }
    pub const fn label(self) -> &'static str {
        match self { Self::OnDemand => "OnDemand", Self::Fixed => "Fixed", Self::AutoHide => "AutoHide" }
    }
}

/// Workspace interaction layout mode when the drawer is visible (`DRW-01`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DrawerLayoutMode {
    /// Floats over the active workspace with `occlude_rect` and Borland drop shadow (`zero SIGWINCH`).
    Overlay,
    /// Subtracts `drawer_rect` from `workspace_area` and reflows panes (`Push`).
    #[default]
    Push,
}

impl DrawerLayoutMode {
    pub const fn toggle(self) -> Self {
        match self { Self::Overlay => Self::Push, Self::Push => Self::Overlay }
    }
    pub const fn label(self) -> &'static str {
        match self { Self::Overlay => "Float", Self::Push => "Push" }
    }
}

/// Declarative `[drawer]` configuration in `~/.config/bilterm/config.toml` (`DRW-01`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DrawerConfig {
    pub edge: DrawerEdge,
    pub visibility: DrawerVisibilityMode,
    /// Open at start-up. Unset = open, except under `visibility = "auto-hide"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<bool>,
    pub layout: DrawerLayoutMode,
    pub width_cols: u16,
    pub height_rows: u16,
    pub style: DrawerStyle,
    /// Legacy key `herdr_width_cols` is still accepted when loading configs.
    #[serde(alias = "herdr_width_cols")]
    pub navigator_width_cols: u16,
    /// Navigator style only: `2` (default) draws pane rows over two lines (state/title, then a
    /// shell-prompt style `user@host  path`); `1` restores the single-line layout. Other values are
    /// treated as `2`; read it through [`DrawerConfig::navigator_row_lines`]. Classic style uses
    /// [`Self::classic_row_lines`].
    pub row_lines: u8,
    /// Classic style only: `0` (default) = automatic (two-line cards only in the Liquid Glass look,
    /// as before), `1` = always one line, `2` = always two lines (title, then telemetry). Navigator
    /// uses [`Self::row_lines`].
    pub classic_row_lines: u8,
    /// Color-code drawer rows by session using a restrained per-session accent rail.
    pub color_by_session: bool,
    /// Optional per-session color overrides (`session_name -> "#RRGGBB" | "blue" | "teal" | ...`).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub session_colors: std::collections::BTreeMap<String, String>,
}

impl Default for DrawerConfig {
    fn default() -> Self {
        Self {
            edge: DrawerEdge::Left,
            visibility: DrawerVisibilityMode::OnDemand,
            open: None,
            layout: DrawerLayoutMode::Push,
            width_cols: 34,
            height_rows: 6,
            style: DrawerStyle::Classic,
            navigator_width_cols: 28,
            row_lines: 2,
            classic_row_lines: 0,
            color_by_session: true,
            session_colors: std::collections::BTreeMap::new(),
        }
    }
}

impl DrawerConfig {
    /// Effective Classic-style row-lines mode: `0` (auto), `1` (one line), or `2` (two lines).
    pub const fn classic_row_lines_mode(&self) -> u8 {
        match self.classic_row_lines {
            1 => 1,
            2 => 2,
            _ => 0,
        }
    }
}

/// Semantic kind of a row rendered inside the slide-out drawer (`DRW-02`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DrawerRowKind {
    SessionHeader(String),
    LayoutGroup(WorkspaceLayoutMode),
    Pane(PaneId),
    QuickTerminal,
    FleetNode(String),
    /// A linked machine (`:hosts connect`), SOS phase 2. Read-only.
    HostLink(String),
    /// A session on a linked machine. Read-only.
    RemoteSession { host: String, name: String },
    /// A pane running on a linked machine. Read-only.
    RemotePane { host: String, id: i64 },
    /// A window of a saved-only session, read from its saved layout. Activating it restores the
    /// session (the window itself only exists after the restore).
    SavedWindow { session: String, id: PaneId },
}

/// `title` without the ` [#id]` suffix some pane titles embed: every surface that lists a pane
/// already shows its `#id` in front.
pub(crate) fn without_id_suffix(title: &str, id: PaneId) -> String {
    title.replacen(&format!(" [#{id}]"), "", 1)
}

/// Label of a session's window row: the arrangement that holds its panes.
pub(crate) fn window_label(mode: WorkspaceLayoutMode) -> String {
    let word = match mode {
        WorkspaceLayoutMode::Tiled => "tiled",
        WorkspaceLayoutMode::Stacked => "stacked",
        WorkspaceLayoutMode::Tabbed => "tabs",
    };
    format!("window: {word}")
}

/// Formatted telemetry row in the slide-out drawer (`DRW-02`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DrawerRow {
    pub kind: DrawerRowKind,
    /// `<glyph> <label>` of the pane's agent or foreground program (empty for other rows or when
    /// badges are off).
    pub activity: String,
    pub connector: String,
    /// Gutter mark of the current session, window or pane (`›`, `>` in ASCII), else empty.
    pub gutter: &'static str,
    pub focus_rank_badge: String,
    pub spinner: char,
    pub sparkline: String,
    pub cmd_badge: String,
    pub mode_badges: Vec<String>,
    pub transport_badges: Vec<String>,
    pub title: String,
    pub is_focused_pane: bool,
    pub navigator: Option<NavigatorRowMeta>,
}

impl DrawerRow {
    /// Formats a rich single-line telemetry string for rendering and snapshot inspection.
    pub fn formatted_line(&self) -> String {
        let gutter = if self.gutter.is_empty() { " " } else { self.gutter };
        match &self.kind {
            DrawerRowKind::SavedWindow { .. } => format!("{gutter}   {}", self.title),
            DrawerRowKind::SessionHeader(name) => {
                let mut line = format!("{gutter} {} {name}", self.spinner);
                for b in self.mode_badges.iter().chain(self.transport_badges.iter()) {
                    line.push(' ');
                    line.push_str(b);
                }
                line
            }
            DrawerRowKind::LayoutGroup(_) => {
                format!("{gutter} {}{} {}", self.connector, self.spinner, self.title)
            }
            DrawerRowKind::Pane(_) | DrawerRowKind::QuickTerminal => {
                let title = match self.kind {
                    DrawerRowKind::Pane(id) => without_id_suffix(&self.title, id),
                    _ => self.title.clone(),
                };
                let mut line = format!("{gutter} {}{} {title}", self.connector, self.focus_rank_badge);
                // An idle shell's "✓ 0" says nothing: only a running or failed command is shown.
                if self.cmd_badge != "✓ 0" && !self.cmd_badge.is_empty() {
                    line.push(' ');
                    line.push_str(&self.cmd_badge);
                }
                for b in self.mode_badges.iter().chain(self.transport_badges.iter()) {
                    line.push(' ');
                    line.push_str(b);
                }
                line
            }
            DrawerRowKind::HostLink(_) => {
                let mut line = format!("{gutter} {} {} {}", self.spinner, self.title, self.cmd_badge);
                for t in &self.transport_badges {
                    line.push(' ');
                    line.push_str(t);
                }
                line
            }
            DrawerRowKind::RemoteSession { .. } => {
                let mut line = format!("{gutter} {}{}", self.connector, self.title);
                if !self.cmd_badge.is_empty() {
                    line.push(' ');
                    line.push_str(&self.cmd_badge);
                }
                line
            }
            DrawerRowKind::RemotePane { .. } => {
                let mut line = format!("{gutter} {}{}", self.connector, self.title);
                if !self.activity.is_empty() {
                    line.push(' ');
                    line.push_str(&self.activity);
                }
                for t in &self.transport_badges {
                    line.push(' ');
                    line.push_str(t);
                }
                line
            }
            DrawerRowKind::FleetNode(_) => {
                let mut line = format!(
                    "{gutter} {}{} {} {}",
                    self.connector, self.focus_rank_badge, self.cmd_badge, self.title
                );
                for t in &self.transport_badges {
                    line.push(' ');
                    line.push_str(t);
                }
                line
            }
        }
    }
}

/// A drawer row being dragged. `active` turns true once the pointer has left the source row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowDrag {
    pub source: DrawerRowKind,
    /// Session of the source row: window ids are only unique inside one session.
    pub session: String,
    pub active: bool,
    /// Row index under the pointer (the drop indicator), `None` outside the rows.
    pub target: Option<usize>,
    /// Cell of the press; the pointer must leave it by [`DRAG_THRESHOLD`] cells to start a drag.
    pub press: Option<(u16, u16)>,
    /// Program of the source window: a window that closed mid-drag must not be replaced by another.
    pub generation: Option<u64>,
}

/// Cells the pointer must move from a press in the drawer before it is a drag.
pub const DRAG_THRESHOLD: u16 = 2;

impl RowDrag {
    /// Whether the pointer at `(col, row)` is still part of the click that pressed this row.
    pub(crate) fn within_click(&self, col: u16, row: u16) -> bool {
        !self.active
            && self.press.is_some_and(|(c, r)| c.abs_diff(col).max(r.abs_diff(row)) < DRAG_THRESHOLD)
    }
}

/// Runtime state of the workspace slide-out drawer (`DRW-01`, `DRW-02`).
#[derive(Clone, Debug, Default)]
pub struct WorkspaceDrawer {
    pub open: bool,
    pub focused: bool,
    pub maximized: bool,
    pub hover_active: bool,
    pub selected_index: usize,
    /// Row under the mouse pointer (pointer-only; set by `DrawerNavOp::Hover`, cleared by any selection
    /// change so the last input wins). Rendered with a style distinct from the selection.
    pub hover_row: Option<usize>,
    pub scroll_offset: usize,
    /// Navigator list position; the classic style uses `scroll_offset` and `view_scroll`.
    pub(crate) navigator_view: viewport::ListViewport,
    /// Columns the row text is scrolled left by (46-04); 0 = unchanged rendering.
    pub h_scroll: usize,
    /// Wheel-set viewport `(selected_index it was set for, first visible row)`; ignored once the selection moves.
    pub view_scroll: Option<(usize, usize)>,
    pub resizing_drag: bool,
    /// Pointer drag of a session/window row (see `drawer/drag.rs`); gesture bookkeeping only.
    pub row_drag: Option<RowDrag>,
    /// Open navigator right-click menu (Phase 50-15); changed only through `DrawerNavOp::Menu*`.
    nav_menu: Option<NavigatorMenu>,
    pub navigator: navigator::NavigatorDrawerState,
    /// Live window peek & preview pane state (`DRW-PEEK-01..03`, Phase 56).
    pub preview: DrawerPreviewState,
    pane_prev_bytes: BTreeMap<PaneId, usize>,
    pane_sparklines: BTreeMap<PaneId, [u8; 6]>,
    tick_counter: usize,
    /// Saved-session names snapshot used by the Navigator row builder (WR-05). Refilled lazily
    /// after [`Self::invalidate_saved_sessions`], so one frame or event sees one list and the
    /// directory is not rescanned by every layout helper.
    saved_sessions: std::cell::RefCell<Option<Vec<String>>>,
    /// Saved-only sessions whose windows are listed (unfolded). Drawer state only: never saved.
    pub(crate) saved_expanded: std::collections::BTreeSet<String>,
    /// Window titles of saved sessions, read on first use after an invalidation.
    saved_windows: std::cell::RefCell<std::collections::BTreeMap<String, Vec<(PaneId, String)>>>,
    /// Persisted session order snapshot (same lifetime as `saved_sessions`).
    session_order_cache: std::cell::RefCell<Option<Vec<String>>>,
    /// Pane and tick of a pending Navigator close of a Working pane (WR-06).
    close_armed: Option<(PaneId, usize)>,
    /// Session, delete flag and tick of a pending drawer session end or delete.
    session_armed: Option<(String, bool, usize)>,
    /// Session row last unfolded by `Enter` and when (drawer clock), so a second `Enter` on it within
    /// [`nav::ENTER_DOUBLE_TAP_WINDOW`] switches to it.
    last_enter: Option<(String, std::time::Duration)>,
    /// Test seam: added to the drawer clock by [`Self::advance_clock`] so double-tap tests need no sleeps.
    clock_skew: std::time::Duration,
}

impl WorkspaceDrawer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Saved-session snapshot, filled by `fill` on first use after an invalidation.
    pub(crate) fn cached_saved_sessions(&self, fill: impl FnOnce() -> Vec<String>) -> Vec<String> {
        if let Some(list) = self.saved_sessions.borrow().as_ref() {
            return list.clone();
        }
        let list = fill();
        *self.saved_sessions.borrow_mut() = Some(list.clone());
        list
    }

    /// Windows of the saved session `name`, loaded by `load` on first use after an invalidation.
    pub(crate) fn cached_saved_windows(
        &self,
        name: &str,
        load: impl FnOnce() -> Vec<(PaneId, String)>,
    ) -> Vec<(PaneId, String)> {
        if let Some(v) = self.saved_windows.borrow().get(name) {
            return v.clone();
        }
        let v = load();
        self.saved_windows.borrow_mut().insert(name.to_string(), v.clone());
        v
    }

    /// Drops the saved-session snapshot (any action may create, rename or delete a session).
    pub(crate) fn invalidate_saved_sessions(&self) {
        *self.saved_sessions.borrow_mut() = None;
        self.saved_windows.borrow_mut().clear();
        *self.session_order_cache.borrow_mut() = None;
    }

    /// Persisted session order, filled by `fill` on first use after an invalidation.
    pub(crate) fn cached_session_order(&self, fill: impl FnOnce() -> Vec<String>) -> Vec<String> {
        if let Some(list) = self.session_order_cache.borrow().as_ref() {
            return list.clone();
        }
        let list = fill();
        *self.session_order_cache.borrow_mut() = Some(list.clone());
        list
    }

    /// First visible row: a wheel-set viewport while the selection is unchanged, else pinned to keep `selected` visible.
    pub fn effective_scroll(&self, selected: usize, cap: usize, len: usize) -> usize {
        let max = len.saturating_sub(cap);
        if let Some((sel, v)) = self.view_scroll
            && sel == selected
        {
            return v.min(max);
        }
        let mut scroll = self.scroll_offset;
        if selected < scroll {
            scroll = selected;
        } else if selected >= scroll + cap {
            scroll = selected + 1 - cap;
        }
        scroll.min(max)
    }

    /// Wheel scroll: moves the viewport by `delta` rows without touching the selection.
    pub fn wheel_scroll(&mut self, selected: usize, cap: usize, len: usize, delta: isize) {
        let cur = self.effective_scroll(selected, cap, len) as isize;
        let v = cur.saturating_add(delta).clamp(0, len.saturating_sub(cap) as isize) as usize;
        self.view_scroll = Some((selected, v));
    }

    pub fn sparkline_for(&self, pane_id: PaneId, total_bytes: usize) -> String {
        if let Some(buckets) = self.pane_sparklines.get(&pane_id)
            && buckets.iter().any(|&b| b > 0)
        {
            return buckets
                .iter()
                .map(|&idx| SPARKLINE_BARS[usize::from(idx).min(SPARKLINE_BARS.len() - 1)])
                .collect();
        }
        if total_bytes == 0 {
            "▁▁▁▁▁▁".to_string()
        } else {
            let level = (total_bytes / 16).clamp(1, 5);
            let mut s = String::from("▁▁▁▂▃");
            s.push(SPARKLINE_BARS[level]);
            s
        }
    }

    pub fn spinner_for(&self, pane: &CompositePane) -> char {
        let idx = (pane.vt().total_bytes_processed().wrapping_add(self.tick_counter))
            % BRAILLE_SPINNER_FRAMES.len();
        BRAILLE_SPINNER_FRAMES[idx]
    }
}

fn pane_cmd_badge(pane: &CompositePane) -> String {
    if pane.prompt().running_command.is_some()
        || matches!(pane.vt().osc133_phase(), Some(Osc133Phase::CommandExecuted))
    {
        return "⚙ RUN".to_string();
    }
    if let Some(Osc133Phase::CommandFinished(Some(code))) = pane.vt().osc133_phase() {
        return if code == 0 { "✓ 0".to_string() } else { format!("✗ {code}") };
    }
    if let Some(last_block) = pane.vt().command_blocks().last() {
        return match last_block.exit_code {
            Some(0) => "✓ 0".to_string(),
            Some(code) => format!("✗ {code}"),
            None => "⚙ RUN".to_string(),
        };
    }
    "✓ 0".to_string()
}

fn subtract_dock_rect(area: Rect, edge: DrawerEdge, dr: Rect) -> Rect {
    match edge {
        DrawerEdge::Left => Rect::new(area.x + dr.width, area.y, area.width.saturating_sub(dr.width).max(1), area.height),
        DrawerEdge::Right => Rect::new(area.x, area.y, area.width.saturating_sub(dr.width).max(1), area.height),
        DrawerEdge::Top => Rect::new(area.x, area.y + dr.height, area.width, area.height.saturating_sub(dr.height).max(1)),
        DrawerEdge::Bottom => Rect::new(area.x, area.y, area.width, area.height.saturating_sub(dr.height).max(1)),
    }
}

impl WindowManager {
    pub fn drawer(&self) -> &WorkspaceDrawer { &self.drawer }
    pub fn drawer_mut(&mut self) -> &mut WorkspaceDrawer { &mut self.drawer }
    pub fn drawer_is_open(&self) -> bool { self.drawer.open || self.drawer.focused }
    pub fn drawer_config(&self) -> &DrawerConfig { &self.config.drawer }
    pub fn drawer_config_mut(&mut self) -> &mut DrawerConfig { &mut self.config.drawer }

    /// Returns `true` if any background pane has unread notifications or has exited (`AutoHide` alert trigger).
    pub fn has_background_pane_alert(&self) -> bool {
        let active_id = self.active_pane_id();
        self.panes.iter().any(|(&id, pane)| {
            !pane.vt().notifications().is_empty() || (id != active_id && pane.has_exited())
        })
    }

    /// Returns `true` when the slide-out drawer should be rendered on screen (`DRW-01`).
    pub fn is_drawer_effectively_visible(&self) -> bool {
        if self.drawer.open || self.drawer.focused {
            return true;
        }
        match self.config.drawer.visibility {
            DrawerVisibilityMode::OnDemand => false,
            DrawerVisibilityMode::Fixed => true,
            DrawerVisibilityMode::AutoHide => {
                self.is_leader_pending() || self.drawer.hover_active || self.has_background_pane_alert()
            }
        }
    }

    /// Computes the bounding [`Rect`] of the slide-out drawer within `workspace_area` when visible (`DRW-01`).
    pub fn drawer_rect(&self, workspace_area: Rect) -> Option<Rect> {
        if !self.is_drawer_effectively_visible() || workspace_area.width < 12 || workspace_area.height < 4 {
            return None;
        }
        let cfg = &self.config.drawer;
        let (w, h) = if self.drawer.maximized {
            let mw = ((workspace_area.width * 2) / 3).clamp(44.min(workspace_area.width), workspace_area.width);
            let mh = ((workspace_area.height * 2) / 3).clamp(10.min(workspace_area.height), workspace_area.height);
            (mw, mh)
        } else {
            let max_w = (workspace_area.width / 2).max(12);
            let max_h = (workspace_area.height / 2).max(3);
            (
                cfg.effective_width_cols().clamp(12, max_w).min(workspace_area.width),
                cfg.height_rows.clamp(3, max_h).min(workspace_area.height),
            )
        };
        Some(match cfg.edge {
            DrawerEdge::Left => Rect::new(workspace_area.x, workspace_area.y, w, workspace_area.height),
            DrawerEdge::Right => Rect::new(workspace_area.x + workspace_area.width.saturating_sub(w), workspace_area.y, w, workspace_area.height),
            DrawerEdge::Top => Rect::new(workspace_area.x, workspace_area.y, workspace_area.width, h),
            DrawerEdge::Bottom => Rect::new(workspace_area.x, workspace_area.y + workspace_area.height.saturating_sub(h), workspace_area.width, h),
        })
    }

    /// Returns the effective workspace area available for panes (`Overlay` leaves `workspace_area` unchanged; `Push` subtracts `drawer_rect` and/or `mcp_console` push rect).
    pub fn effective_workspace_area(&self, workspace_area: Rect) -> Rect {
        let mut area = workspace_area;
        if self.config.drawer.layout == DrawerLayoutMode::Push
            && let Some(dr) = self.drawer_rect(area)
        {
            area = subtract_dock_rect(area, self.config.drawer.edge, dr);
        }
        if self.mcp_console.active
            && self.mcp_console.layout_mode == DrawerLayoutMode::Push
            && let Some(mr) = self.mcp_console.panel_rect(area)
        {
            area = subtract_dock_rect(area, self.mcp_console.edge, mr);
        }
        area = self.carve_tray(area);
        self.subtract_docked_panels(area)
    }

    /// Updates rolling throughput sparklines and spinner ticks across all panes (`DRW-02`).
    pub fn update_drawer_telemetry(&mut self) {
        self.drawer.tick_counter = self.drawer.tick_counter.wrapping_add(1);
        // Pick up sessions saved by other processes about twice a second (WR-05).
        if self.drawer.tick_counter.is_multiple_of(32) {
            self.drawer.invalidate_saved_sessions();
        }
        let ids: Vec<(PaneId, usize)> = self
            .panes
            .iter()
            .map(|(&id, p)| (id, p.vt().total_bytes_processed()))
            .collect();
        for (id, total) in ids {
            let prev = self.drawer.pane_prev_bytes.insert(id, total).unwrap_or(0);
            let delta = total.saturating_sub(prev);
            if delta > 0 || !self.drawer.pane_sparklines.contains_key(&id) {
                let bucket = match delta {
                    0 => 0,
                    1..=32 => 1,
                    33..=128 => 2,
                    129..=512 => 3,
                    513..=2048 => 4,
                    _ => 5,
                };
                let entry = self.drawer.pane_sparklines.entry(id).or_insert([0; 6]);
                if delta > 0 {
                    entry.rotate_left(1);
                    entry[5] = bucket;
                }
            }
        }
    }

    /// Returns all active `PaneId`s in their visual layout (`SplitTree` leaf) order (`DRW-02`).
    pub fn ordered_pane_ids(&self) -> Vec<PaneId> {
        let mut ids: Vec<PaneId> = Vec::new();
        for &id in &self.window_manage.window_order {
            if self.panes.contains_key(&id) && !ids.contains(&id) {
                ids.push(id);
            }
        }
        for id in self.split_tree.leaves() {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        for &id in self.panes.keys() {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        // An empty session's placeholder is not a window.
        ids.retain(|id| self.panes.get(id).is_some_and(|p| !p.empty_placeholder));
        ids
    }

    /// Builds the complete list of hierarchical [`DrawerRow`]s with live telemetry glyphs (`DRW-02`).
    fn classic_drawer_rows(&self) -> Vec<DrawerRow> {
        let mut rows = Vec::new();
        let mut sess_modes = Vec::new();
        if self.is_workspace_recording() {
            sess_modes.push("⏺ REC".to_string());
        }
        if self.broadcast_input {
            sess_modes.push("📡 BCAST".to_string());
        }
        if let Some(p) = self
            .daemon_state
            .session_tree
            .node(&self.config.history_session)
            .and_then(|n| n.parent.clone())
        {
            sess_modes.push(format!("[↳ {p}]"));
        }
        let mut sess_transports = Vec::new();
        if self.is_tmux_control_attached() {
            sess_transports.push("🔗 TMUX".to_string());
        }
        let glyphs = self.config.glyph_set();
        let [branch, last, pipe, blank] = glyphs.tree;
        let session_icon = glyphs.session_icon.chars().next().unwrap_or('S');
        rows.push(DrawerRow {
            activity: String::new(),
            kind: DrawerRowKind::SessionHeader(self.config.history_session.clone()),
            connector: String::new(),
            gutter: glyphs.current_mark,
            focus_rank_badge: String::new(),
            spinner: session_icon,
            sparkline: String::new(),
            cmd_badge: format!("{}p", self.panes.len()),
            mode_badges: sess_modes,
            transport_badges: sess_transports,
            title: self.config.history_session.clone(),
            is_focused_pane: false,
            navigator: None,
        });

        let has_extra_groups = self.quick_terminal.visible || !self.fleet.nodes.is_empty();
        rows.push(DrawerRow {
            activity: String::new(),
            kind: DrawerRowKind::LayoutGroup(self.layout_mode),
            connector: if has_extra_groups { branch } else { last }.to_string(),
            gutter: glyphs.current_mark,
            focus_rank_badge: String::new(),
            spinner: glyphs.window_icon.chars().next().unwrap_or('W'),
            sparkline: String::new(),
            cmd_badge: String::new(),
            mode_badges: Vec::new(),
            transport_badges: Vec::new(),
            title: window_label(self.layout_mode),
            is_focused_pane: false,
            navigator: None,
        });

        let top_id = self.z_stack.top();
        let qt_visible = self.quick_terminal.visible;
        let ordered_ids = self.ordered_pane_ids();
        let pane_count = ordered_ids.len();

        for (idx, id) in ordered_ids.into_iter().enumerate() {
            let Some(pane) = self.panes.get(&id) else {
                continue;
            };
            // Panes hang under the window row; its pipe runs on while siblings follow the window.
            let under = if has_extra_groups { pipe } else { blank };
            let connector = format!("{under}{}", if idx + 1 == pane_count { last } else { branch });
            let is_focused = !qt_visible && top_id == Some(id);
            let focus_rank_badge = format!("#{id}");

            let mut mode_badges: Vec<String> = pane.window_kind().drawer_tag().map(str::to_string).into_iter().collect();
            if self.is_minimized(id) { mode_badges.push("_".to_string()); }
            if pane.vt().is_alternate_screen() { mode_badges.push("🖥 ALT".to_string()); }
            if pane.is_password_prompt() || pane.is_active_canvas_password_prompt() {
                mode_badges.push("🔑 !ECHO".to_string());
            }
            if pane.is_read_only() { mode_badges.push("🔒 PROT".to_string()); }
            if pane.vt().is_recording() || self.is_workspace_recording() {
                mode_badges.push("⏺ REC".to_string());
            }
            if self.broadcast_input { mode_badges.push("📡 BCAST".to_string()); }
            let notif_count = pane.vt().notifications().len();
            if notif_count > 0 { mode_badges.push(format!("🔔 {notif_count}")); }
            let unread_mail = self.agent_mail.unread_count_by_pane(id);
            if unread_mail > 0 { mode_badges.push(format!("✉ {unread_mail}")); }
            if let Some(label) = self.restore_tile_label(id) { mode_badges.push(label); }

            let mut transport_badges = Vec::new();
            let is_ssh = pane.remote_target().is_some()
                || self.fleet.nodes.values().any(|n| match &n.kind {
                    FleetNodeKind::SshPane { pane_id, .. } => *pane_id == id,
                    FleetNodeKind::SshTmux { pane_ids, .. } => pane_ids.contains(&id),
                    FleetNodeKind::HostProfile { .. } => false,
                });
            if is_ssh { transport_badges.push("🌐 SSH".to_string()); }
            if let Some(tag) = self.pane_origin_tag(id) { transport_badges.push(tag); }
            let is_tmux = pane.title().contains("TMUX")
                || (self.link_views_all().iter().any(|v| v.bridge.bilterm_to_tmux.contains_key(&id)) && (id != 1 || pane.title().contains("TMUX")))
                || self.fleet.nodes.values().any(
                    |n| matches!(&n.kind, FleetNodeKind::SshTmux { pane_ids, .. } if pane_ids.contains(&id)),
                );
            if is_tmux { transport_badges.push("🔗 TMUX".to_string()); }

            rows.push(DrawerRow {
                activity: self.pane_badge_text(id).unwrap_or_default(),
                kind: DrawerRowKind::Pane(id),
                connector,
                gutter: if is_focused { glyphs.current_mark } else { "" },
                focus_rank_badge,
                spinner: self.drawer.spinner_for(pane),
                sparkline: self.drawer.sparkline_for(id, pane.vt().total_bytes_processed()),
                cmd_badge: pane_cmd_badge(pane),
                mode_badges,
                transport_badges,
                title: if self.is_window_selected(id) {
                    format!("[✓] {}", pane.title())
                } else {
                    pane.title().to_string()
                },
                is_focused_pane: is_focused,
                navigator: None,
            });
        }

        if qt_visible {
            let qt_pane = &self.quick_terminal.pane;
            rows.push(DrawerRow {
                activity: String::new(),
                kind: DrawerRowKind::QuickTerminal,
                connector: if self.fleet.nodes.is_empty() { last } else { branch }.to_string(),
                gutter: glyphs.current_mark,
                focus_rank_badge: "[Q]".to_string(),
                spinner: self.drawer.spinner_for(qt_pane),
                sparkline: self.drawer.sparkline_for(0, qt_pane.vt().total_bytes_processed()),
                cmd_badge: pane_cmd_badge(qt_pane),
                mode_badges: Vec::new(),
                transport_badges: Vec::new(),
                title: "QUAKE QUICK TERM".to_string(),
                is_focused_pane: true,
                navigator: None,
            });
        }

        let fleet_len = self.fleet.nodes.len();
        for (f_idx, (name, node)) in self.fleet.nodes.iter().enumerate() {
            let connector = if f_idx + 1 == fleet_len { last } else { branch }.to_string();
            let mut transport_badges = vec!["🌐 SSH".to_string()];
            if let Some((_, host)) = self.remote_daemon_peers().into_iter().find(|(n, _)| n == name) {
                transport_badges.push(format!("[R:{host}] daemon"));
            }
            if matches!(node.kind, FleetNodeKind::SshTmux { .. }) {
                transport_badges.push("🔗 TMUX".to_string());
            }
            rows.push(DrawerRow {
                activity: String::new(),
                kind: DrawerRowKind::FleetNode(name.clone()),
                connector,
                gutter: "",
                focus_rank_badge: format!("[@{name}]"),
                spinner: '🌐',
                sparkline: "▁▁▁▁▁▁".to_string(),
                cmd_badge: if node.connected { "✓ ON".to_string() } else { "✗ OFF".to_string() },
                mode_badges: Vec::new(),
                transport_badges,
                title: name.clone(),
                is_focused_pane: false,
                navigator: None,
            });
        }
        rows.extend(self.host_link_rows());
        let mut extra_sessions = self.list_sessions();
        for node in &self.daemon_state.session_tree.nodes {
            let is_explicit = node.parent.is_some()
                || !node.children.is_empty()
                || (node.name != "main" && node.name != self.config.history_session);
            if is_explicit && !extra_sessions.iter().any(|s| s == &node.name) {
                extra_sessions.push(node.name.clone());
            }
        }
        for bg_name in self.window_manage.background_sessions.keys() {
            if bg_name != &self.config.history_session
                && !extra_sessions.iter().any(|s| s == bg_name)
            {
                extra_sessions.push(bg_name.clone());
            }
        }
        for saved in extra_sessions {
            if saved != self.config.history_session {
                let parent_opt = self
                    .daemon_state
                    .session_tree
                    .node(&saved)
                    .and_then(|n| n.parent.clone());
                let mut mode_badges = vec!["[SAVED]".to_string()];
                if let Some(ref p) = parent_opt {
                    mode_badges.push(format!("[↳ {p}]"));
                }
                rows.push(DrawerRow {
                    activity: String::new(),
                    kind: DrawerRowKind::SessionHeader(saved.clone()),
                    connector: String::new(),
                    gutter: "",
                    focus_rank_badge: String::new(),
                    spinner: session_icon,
                    sparkline: String::new(),
                    cmd_badge: "SAVED".to_string(),
                    mode_badges,
                    transport_badges: Vec::new(),
                    title: saved,
                    is_focused_pane: false,
                    navigator: None,
                });
            }
        }
        rows
    }
}
