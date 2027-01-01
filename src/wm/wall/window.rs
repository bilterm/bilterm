//! The Wall window: state, geometry, hit testing and the [`WindowOp`]s.

use ratatui::layout::Rect;

use super::layout::{WallChip, WallLayout, layout, notice_buttons, notice_rect, wrap_input};
use super::{MAX_TEXT_BYTES, WallMessage, WallOp, WallScope, WallSend, clean_text};
use crate::wm::agents_list::ListDrag;
use crate::wm::panel_dock::DockPanel;
use crate::wm::{Modal, WindowManager, WindowResizeEdge};

const MIN_W: u16 = 46;
const MIN_H: u16 = 14;
const DEF_W: u16 = 88;
const DEF_H: u16 = 26;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WallFocus {
    #[default]
    Input,
    List,
    Search,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorMove {
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
}

/// Operations of the window itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WindowOp {
    Open,
    Close,
    Toggle,
    /// `Esc`: leave the confirmation or search, else close (a pinned or docked window is blurred).
    Dismiss,
    Blur,
    Pin(Option<bool>),
    Dock(Option<bool>),
    Scope(WallScope),
    CycleScope,
    Focus(WallFocus),
    CycleFocus,
    /// Text typed or pasted into the focused box (input or search).
    Insert(String),
    Backspace,
    DeleteForward,
    ClearText,
    Cursor(CursorMove),
    /// `Enter` in the input box.
    Submit,
    Select(usize),
    Step(i32),
    Page(i32),
    First,
    Last,
    Scroll(i32),
    DetailScroll(i32),
    Details,
    CopySelected,
    ReuseSelected,
    /// Asks before sending the selected message again.
    AskResend,
    Confirm(bool),
    CancelSelected,
    RetrySelected,
    DeleteSelected,
    DismissNotice,
    Move { dx: i16, dy: i16 },
    Resize { dw: i16, dh: i16 },
    SetRect { x: u16, y: u16, w: u16, h: u16 },
}

impl WindowOp {
    /// Changes what is sent, or what a person's next key would send.
    pub fn mutates(&self) -> bool {
        use WindowOp as W;
        matches!(
            self,
            W::Scope(_) | W::CycleScope | W::Insert(_) | W::Backspace | W::DeleteForward | W::ClearText | W::Submit
                | W::ReuseSelected | W::AskResend | W::Confirm(true) | W::CancelSelected | W::RetrySelected
                | W::DeleteSelected
        )
    }

    /// Typed text and key steps have no command of their own: they read as `:wall open`, never as
    /// something that would send.
    pub fn colon_form(&self) -> String {
        let verb = match self {
            Self::Close => "close",
            Self::Toggle => "toggle",
            Self::Dismiss | Self::DismissNotice => "dismiss",
            Self::Pin(Some(false)) => "unpin",
            Self::Pin(_) => "pin",
            Self::Dock(Some(false)) => "float",
            Self::Dock(_) => "dock",
            _ => "open",
        };
        format!(":wall {verb}")
    }
}

#[derive(Clone, Debug, Default)]
pub struct WallWindowState {
    pub active: bool,
    pub focused: bool,
    pub pinned: bool,
    pub docked: bool,
    pub rect: Option<Rect>,
    pub drag: Option<ListDrag>,
    pub focus: WallFocus,
    pub input: String,
    /// Byte offset into `input`.
    pub cursor: usize,
    pub scope: WallScope,
    pub search: String,
    /// Index into the shown list, newest first.
    pub selected: usize,
    pub scroll: usize,
    pub details: bool,
    pub detail_scroll: usize,
    /// Message waiting for "send again?".
    pub confirm: Option<u64>,
    /// `(agents, terminals)` the scope reaches now.
    pub recipients: (usize, usize),
    /// Why the last send from the window did not happen.
    pub error: Option<String>,
}

/// What is under the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WallHit {
    Outside,
    Title,
    Pin,
    Dock,
    Close,
    Border(WindowResizeEdge),
    Scope(WallScope),
    Input,
    Search,
    Row(usize),
    Details,
    Chip(WallChip),
    Body,
}

/// The pop-up notice's targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeHit {
    Outside,
    Dismiss,
    Open,
    Body,
}

fn clamp_box(r: Rect, ws: Rect) -> Rect {
    let w = r.width.max(MIN_W.min(ws.width)).min(ws.width);
    let h = r.height.max(MIN_H.min(ws.height)).min(ws.height);
    Rect::new(r.x.clamp(ws.x, ws.x + ws.width - w), r.y.clamp(ws.y, ws.y + ws.height - h), w, h)
}

fn prev_boundary(s: &str, at: usize) -> usize {
    s[..at].char_indices().next_back().map_or(0, |(i, _)| i)
}

fn next_boundary(s: &str, at: usize) -> usize {
    s[at..].chars().next().map_or(s.len(), |c| at + c.len_utf8())
}

fn move_cursor(s: &str, at: usize, how: CursorMove) -> usize {
    let line_start = |at: usize| s[..at].rfind('\n').map_or(0, |i| i + 1);
    let line_end = |at: usize| s[at..].find('\n').map_or(s.len(), |i| at + i);
    // The same character column on the line starting at `start`.
    let column = |start: usize| {
        let col = s[line_start(at)..at].chars().count();
        s[start..line_end(start)].char_indices().nth(col).map_or(line_end(start), |(i, _)| start + i)
    };
    match how {
        CursorMove::Left => prev_boundary(s, at),
        CursorMove::Right => next_boundary(s, at),
        CursorMove::Home => line_start(at),
        CursorMove::End => line_end(at),
        CursorMove::Up if line_start(at) == 0 => at,
        CursorMove::Up => column(line_start(line_start(at) - 1)),
        CursorMove::Down if line_end(at) == s.len() => at,
        CursorMove::Down => column(line_end(at) + 1),
    }
}

impl WindowManager {
    pub fn wall_window(&self) -> &WallWindowState {
        &self.wall.window
    }

    pub(crate) fn wall_window_mut(&mut self) -> &mut WallWindowState {
        &mut self.wall.window
    }

    /// Messages the window lists, newest first.
    pub fn wall_shown(&self) -> Vec<&WallMessage> {
        let q = self.wall.window.search.to_lowercase();
        self.wall_history()
            .iter()
            .rev()
            .filter(|m| q.is_empty() || m.text.to_lowercase().contains(&q) || m.sender.to_lowercase().contains(&q))
            .collect()
    }

    pub fn wall_selected(&self) -> Option<&WallMessage> {
        self.wall_shown().get(self.wall.window.selected).copied()
    }

    pub fn wall_window_rect(&self, ws: Rect) -> Option<Rect> {
        let w = &self.wall.window;
        if !w.active || ws.width == 0 || ws.height == 0 {
            return None;
        }
        if w.docked
            && let Some(slot) = self.panel_dock_slot(ws, DockPanel::Wall)
        {
            return Some(slot);
        }
        if let Some(custom) = w.rect {
            return Some(clamp_box(custom, ws));
        }
        let width = DEF_W.min(ws.width.saturating_sub(2));
        let height = DEF_H.min(ws.height.saturating_sub(2));
        let centred = Rect::new(ws.x + (ws.width - width) / 2, ws.y + (ws.height - height) / 2, width, height);
        Some(clamp_box(centred, ws))
    }

    pub fn wall_layout(&self, ws: Rect) -> Option<WallLayout> {
        let w = &self.wall.window;
        self.wall_window_rect(ws).map(|r| layout(r, w.details, w.confirm.is_some()))
    }

    pub fn wall_window_hit(&self, ws: Rect, col: u16, row: u16) -> WallHit {
        let Some(outer) = self.wall_window_rect(ws) else { return WallHit::Outside };
        let at = ratatui::layout::Position::new(col, row);
        if !outer.contains(at) {
            return WallHit::Outside;
        }
        let (left, right) = (col == outer.x, col + 1 == outer.right());
        let edge = |e| WallHit::Border(e);
        if row == outer.y {
            let from_right = outer.right() - col;
            return match from_right {
                _ if left => edge(WindowResizeEdge::TopLeft),
                _ if right => edge(WindowResizeEdge::TopRight),
                2..=4 => WallHit::Close,
                6..=8 => WallHit::Dock,
                10..=12 => WallHit::Pin,
                _ => WallHit::Title,
            };
        }
        if row + 1 == outer.bottom() {
            return edge(match (left, right) {
                (true, _) => WindowResizeEdge::BottomLeft,
                (_, true) => WindowResizeEdge::BottomRight,
                _ => WindowResizeEdge::Bottom,
            });
        }
        if left {
            return edge(WindowResizeEdge::Left);
        }
        if right {
            return edge(WindowResizeEdge::Right);
        }
        let l = layout(outer, self.wall.window.details, self.wall.window.confirm.is_some());
        if let Some((scope, _)) = l.scopes.iter().find(|(_, r)| r.contains(at)) {
            return WallHit::Scope(*scope);
        }
        if let Some((chip, _)) = l.chips.iter().find(|(_, r)| r.contains(at)) {
            return WallHit::Chip(*chip);
        }
        if l.input.contains(at) {
            WallHit::Input
        } else if l.search.contains(at) {
            WallHit::Search
        } else if l.list.contains(at) {
            let index = self.wall.window.scroll + usize::from(row - l.list.y);
            if index < self.wall_shown().len() { WallHit::Row(index) } else { WallHit::Body }
        } else if l.details.is_some_and(|d| d.contains(at)) {
            WallHit::Details
        } else {
            WallHit::Body
        }
    }

    /// The message the pop-up notice is about.
    pub fn wall_notice(&self) -> Option<&WallMessage> {
        let id = self.wall.notice?;
        self.wall_history().iter().find(|m| m.id == id)
    }

    pub fn wall_notice_rect(&self, ws: Rect) -> Option<Rect> {
        self.wall_notice().map(|_| notice_rect(ws))
    }

    pub fn wall_notice_hit(&self, ws: Rect, col: u16, row: u16) -> NoticeHit {
        let Some(r) = self.wall_notice_rect(ws) else { return NoticeHit::Outside };
        let at = ratatui::layout::Position::new(col, row);
        let (dismiss, open) = notice_buttons(r);
        if dismiss.contains(at) {
            NoticeHit::Dismiss
        } else if open.contains(at) {
            NoticeHit::Open
        } else if r.contains(at) {
            NoticeHit::Body
        } else {
            NoticeHit::Outside
        }
    }

    pub(crate) fn wall_refresh_recipients(&mut self) {
        self.wall.window.recipients = self.wall_recipients(self.wall.window.scope);
    }

    /// Keeps the selection inside the list and on screen.
    fn wall_clamp(&mut self) {
        let len = self.wall_shown().len();
        let rows = self.wall_layout(self.dock_base_area()).map_or(1, |l| usize::from(l.list.height.max(1)));
        let w = &mut self.wall.window;
        w.selected = w.selected.min(len.saturating_sub(1));
        w.scroll = w.scroll.min(w.selected).max((w.selected + 1).saturating_sub(rows)).min(len.saturating_sub(rows));
    }

    fn wall_select(&mut self, index: usize) {
        if index != self.wall.window.selected {
            self.wall.window.detail_scroll = 0;
        }
        self.wall.window.selected = index;
        self.wall_clamp();
    }

    fn wall_step(&mut self, by: i64) {
        let to = (self.wall.window.selected as i64).saturating_add(by).max(0);
        self.wall_select(to as usize);
    }

    fn wall_open_window(&mut self) {
        self.wall_load();
        let api_barred = self.is_api_origin() && !self.config.api.allow_config_write;
        self.wall.window.active = true;
        // A window opened by a caller that may not send does not take the person's typing.
        if !api_barred {
            self.wall.window.focused = true;
            self.modal = Modal::None;
        }
        self.wall.notice = None;
        self.wall_refresh_recipients();
        self.wall_clamp();
    }

    fn wall_close_window(&mut self) {
        let w = &mut self.wall.window;
        (w.active, w.focused, w.drag, w.confirm) = (false, false, None, None);
    }

    fn wall_edit(&mut self, op: &WindowOp) {
        let searching = self.wall.window.focus == WallFocus::Search;
        let w = &mut self.wall.window;
        w.error = None;
        if searching {
            match op {
                WindowOp::Insert(text) => w.search.extend(clean_text(text).chars().filter(|c| *c != '\n')),
                WindowOp::Backspace => {
                    w.search.pop();
                }
                WindowOp::ClearText => w.search.clear(),
                _ => {}
            }
            (w.selected, w.scroll) = (0, 0);
            return;
        }
        match op {
            WindowOp::Insert(text) => {
                let text = clean_text(text);
                if w.input.len() + text.len() > MAX_TEXT_BYTES {
                    w.error = Some(format!("at most {MAX_TEXT_BYTES} bytes; not added"));
                } else {
                    w.input.insert_str(w.cursor, &text);
                    w.cursor += text.len();
                }
            }
            WindowOp::Backspace if w.cursor > 0 => {
                w.cursor = prev_boundary(&w.input, w.cursor);
                w.input.remove(w.cursor);
            }
            WindowOp::DeleteForward if w.cursor < w.input.len() => {
                w.input.remove(w.cursor);
            }
            WindowOp::ClearText => (w.input, w.cursor) = (String::new(), 0),
            _ => {}
        }
    }

    fn wall_set_input(&mut self, text: String) {
        let w = &mut self.wall.window;
        w.cursor = text.len();
        w.input = text;
        w.focus = WallFocus::Input;
    }

    /// Applies one window operation; the gate has been checked.
    pub(crate) fn wall_window_apply(&mut self, op: WindowOp) {
        use WindowOp as W;
        self.wall_load();
        let selected = self.wall_selected().map(|m| m.id);
        match op {
            W::Open => self.wall_open_window(),
            W::Close => self.wall_close_window(),
            W::Toggle => {
                if self.wall.window.active && self.wall.window.focused {
                    self.wall_close_window();
                } else {
                    self.wall_open_window();
                }
            }
            W::Dismiss => {
                let w = &mut self.wall.window;
                if w.confirm.take().is_some() {
                } else if w.focus == WallFocus::Search {
                    (w.search, w.focus, w.selected, w.scroll) = (String::new(), WallFocus::List, 0, 0);
                } else if w.pinned || w.docked {
                    w.focused = false;
                } else {
                    self.wall_close_window();
                }
            }
            W::Blur => self.wall.window.focused = false,
            W::Pin(v) => self.wall.window.pinned = v.unwrap_or(!self.wall.window.pinned),
            W::Dock(v) => {
                let docked = v.unwrap_or(!self.wall.window.docked);
                if docked {
                    self.wall.window.pinned = true;
                    self.wall.window.active = true;
                }
                self.set_panel_docked(DockPanel::Wall, docked);
                self.wall_refresh_recipients();
            }
            W::Scope(s) => {
                self.wall.window.scope = s;
                self.wall.window.error = None;
                self.wall_refresh_recipients();
            }
            W::CycleScope => self.wall_window_apply(W::Scope(self.wall.window.scope.next())),
            W::Focus(f) => (self.wall.window.focus, self.wall.window.confirm) = (f, None),
            W::CycleFocus => {
                self.wall.window.focus = match self.wall.window.focus {
                    WallFocus::Input => WallFocus::List,
                    WallFocus::List => WallFocus::Search,
                    WallFocus::Search => WallFocus::Input,
                }
            }
            W::Insert(_) | W::Backspace | W::DeleteForward | W::ClearText => {
                self.wall_edit(&op);
                self.wall_clamp();
            }
            W::Cursor(how) => {
                let w = &mut self.wall.window;
                w.cursor = move_cursor(&w.input, w.cursor, how);
            }
            W::Submit => {
                let w = &self.wall.window;
                let send = WallSend::new(w.scope, &w.input);
                if w.input.trim().is_empty() {
                    return;
                }
                match self.wall_apply(WallOp::Send(send)) {
                    Ok(()) => {
                        let w = &mut self.wall.window;
                        (w.input, w.cursor, w.error) = (String::new(), 0, None);
                        (w.search, w.selected, w.scroll) = (String::new(), 0, 0);
                    }
                    Err(e) => self.wall.window.error = Some(e),
                }
            }
            W::Select(i) => {
                self.wall.window.focus = WallFocus::List;
                self.wall_select(i);
            }
            W::Step(n) => self.wall_step(i64::from(n)),
            W::Page(n) => {
                let rows = self.wall_layout(self.dock_base_area()).map_or(1, |l| l.list.height.max(1));
                self.wall_step(i64::from(n) * i64::from(rows));
            }
            W::First => self.wall_select(0),
            W::Last => self.wall_select(usize::MAX),
            // The wheel moves the selection, so what is acted on stays on screen.
            W::Scroll(n) => self.wall_step(i64::from(n)),
            W::DetailScroll(n) => {
                let w = &mut self.wall.window;
                let max = self.wall.history.iter().find(|m| Some(m.id) == selected).map_or(0, |m| m.deliveries.len() + m.text.lines().count());
                w.detail_scroll = w.detail_scroll.saturating_add_signed(n as isize).min(max);
            }
            W::Details => {
                self.wall.window.details = !self.wall.window.details;
                self.wall.window.detail_scroll = 0;
                self.wall_clamp();
            }
            W::CopySelected => {
                if let Some(text) = self.wall_selected().map(|m| m.text.clone()) {
                    self.clipboard_window_apply(crate::wm::clipboard_window::ClipboardWindowOp::CopyText(text));
                }
            }
            W::ReuseSelected => {
                if let Some(m) = self.wall_selected() {
                    let (text, scope) = (m.text.clone(), m.scope);
                    self.wall_set_input(text);
                    self.wall.window.scope = scope;
                    self.wall_refresh_recipients();
                }
            }
            W::AskResend => self.wall.window.confirm = selected,
            W::Confirm(yes) => {
                if let Some(id) = self.wall.window.confirm.take()
                    && yes
                {
                    match self.wall_apply(WallOp::Resend(id)) {
                        Ok(()) => (self.wall.window.selected, self.wall.window.scroll) = (0, 0),
                        Err(e) => self.wall.window.error = Some(e),
                    }
                }
            }
            W::CancelSelected | W::RetrySelected | W::DeleteSelected => {
                if let Some(id) = selected {
                    let op = match op {
                        W::CancelSelected => WallOp::Cancel(id),
                        W::RetrySelected => WallOp::Retry(id),
                        _ => WallOp::Delete(id),
                    };
                    self.wall.window.error = self.wall_apply(op).err();
                    self.wall_clamp();
                }
            }
            W::DismissNotice => self.wall.notice = None,
            W::Move { dx, dy } => {
                if let Some(r) = self.wall_window_rect(self.dock_base_area()) {
                    let x = r.x.saturating_add_signed(dx);
                    let y = r.y.saturating_add_signed(dy);
                    self.wall_window_apply(W::SetRect { x, y, w: r.width, h: r.height });
                }
            }
            W::Resize { dw, dh } => {
                if let Some(r) = self.wall_window_rect(self.dock_base_area()) {
                    let w = r.width.saturating_add_signed(dw);
                    let h = r.height.saturating_add_signed(dh);
                    self.wall_window_apply(W::SetRect { x: r.x, y: r.y, w, h });
                }
            }
            W::SetRect { x, y, w, h } => {
                let ws = self.dock_base_area();
                self.wall.window.rect = Some(clamp_box(Rect::new(x, y, w, h), ws));
                if self.wall.window.docked {
                    self.wall_window_apply(W::Dock(Some(false)));
                }
                self.wall_clamp();
            }
        }
    }

    /// The cursor position in the input box: visual line and column at `width`.
    pub fn wall_input_wrap(&self, width: u16) -> (Vec<(usize, usize)>, (usize, usize)) {
        wrap_input(&self.wall.window.input, self.wall.window.cursor, usize::from(width))
    }
}

#[cfg(test)]
#[path = "window_tests.rs"]
mod tests;
