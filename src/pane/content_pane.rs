//! Content windows: panes whose content is not a shell (browser windows, BW1).
//!
//! A content pane has a VT model (so layout, chrome and snapshots work unchanged) but no PTY and no
//! child process, exactly like the headless panes used by tests. [`WindowKind`] is derived from the
//! pane, never stored separately: a terminal pane that shows today's in-pane browser overlay
//! (`:browser open`) stays [`WindowKind::Terminal`].

use super::{CompositePane, PaneId};

/// Longest window title (characters) taken from a web page.
const PAGE_TITLE_MAX: usize = 80;

/// What a window shows. Derived by [`CompositePane::window_kind`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WindowKind {
    Terminal,
    Editor,
    Browser,
}

impl WindowKind {
    /// Stable lowercase name used in `pane.list` / `window.list` (`"kind"`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Terminal => "terminal",
            Self::Editor => "editor",
            Self::Browser => "browser",
        }
    }

    /// Short ASCII tag shown in the drawer (`None` for terminals, which carry no tag).
    pub const fn drawer_tag(self) -> Option<&'static str> {
        match self {
            Self::Terminal => None,
            Self::Editor => None,
            Self::Browser => Some("WEB"),
        }
    }
}

impl CompositePane {
    /// A content pane without a PTY: no shell is spawned, keys never reach a child process.
    pub fn new_content(id: PaneId, title: impl Into<String>, rows: u16, cols: u16) -> Self {
        let mut pane = Self::new_headless(id, rows, cols);
        pane.set_title(title);
        pane.show_version_badge = false;
        pane
    }

    /// The window kind (derived; a browser overlay on a terminal pane is still a terminal).
    pub fn window_kind(&self) -> WindowKind {
        if self.browser_window {
            WindowKind::Browser
        } else if self.editor.is_some() {
            WindowKind::Editor
        } else {
            WindowKind::Terminal
        }
    }

    /// `true` for a window created as a browser window (`:browser window`).
    pub fn is_browser_window(&self) -> bool {
        self.browser_window
    }

    /// Turns this (PTY-less) pane into a browser window on `url`. The URL must already have passed
    /// the policy ([`super::BrowserCanvasState::check_url`]); a refused URL leaves no canvas and a
    /// status message. The page takes the keyboard (the floating prompt is hidden while it does).
    pub fn make_browser_window(&mut self, url: &str) {
        self.browser_window = true;
        self.show_version_badge = false;
        self.open_browser_canvas(url);
        if let Some(b) = self.browser_canvas.as_mut() {
            b.set_focus(true);
        }
        self.sync_browser_window_title();
    }

    /// `true` while the window content (editor buffer or browser page) owns the keyboard; the
    /// floating prompt is hidden then.
    pub fn content_focused(&self) -> bool {
        self.editor_focused() || (self.browser_window && self.browser_canvas.as_ref().is_some_and(|b| b.viewport_focused))
    }

    /// Sets the window title of a browser window from the page title and host (unless the user
    /// renamed the window). `true` when the title changed.
    pub fn sync_browser_window_title(&mut self) -> bool {
        if !self.browser_window || self.title_locked {
            return false;
        }
        let Some(b) = self.browser_canvas.as_ref() else { return false };
        let title = browser_window_title(b.page_title(), b.current_url());
        if title.is_empty() || title == self.title {
            return false;
        }
        self.title = title;
        true
    }

    pub fn open_browser(&mut self, url: &str) {
        self.open_browser_canvas(url);
    }

    pub fn close_browser(&mut self) {
        self.browser_canvas = None;
    }

    pub fn open_video(&mut self, source: &str) {
        let (cols, rows) = self.vt.size();
        let width_px = cols.saturating_mul(10).max(320);
        let height_px = rows.saturating_mul(18).max(240);
        self.video_canvas = Some(super::video_canvas::VideoCanvasState::new(
            source, width_px, height_px,
        ));
    }

    pub fn close_video(&mut self) {
        self.video_canvas = None;
    }

    pub fn tick_media_canvases(&mut self, now_ms: u64) -> bool {
        let mut changed = false;
        if let Some(v) = self.video_canvas_mut()
            && v.tick(now_ms)
        {
            changed = true;
        }
        if let Some(b) = self.browser_canvas_mut()
            && b.poll_screencast_frame()
        {
            changed = true;
        }
        changed
    }
}

/// `"<page title> - <host>"`, sanitised (no control characters, at most [`PAGE_TITLE_MAX`]
/// characters); just the host (or URL) when the page has no title yet.
pub fn browser_window_title(page_title: &str, url: &str) -> String {
    let clean = |s: &str| -> String {
        let one_line: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
        one_line.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    let page = clean(page_title);
    let host = clean(url_host(url));
    let full = match (page.is_empty(), host.is_empty()) {
        (false, false) if page != host => format!("{page} - {host}"),
        (false, _) => page,
        (true, false) => host,
        (true, true) => clean(url),
    };
    full.chars().take(PAGE_TITLE_MAX).collect()
}

/// Host part of `url` (`https://user@example.com:8080/x` -> `example.com:8080`); the whole string
/// when it has no `scheme://`.
fn url_host(url: &str) -> &str {
    let Some((_, rest)) = url.split_once("://") else { return url };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    authority.rsplit_once('@').map_or(authority, |(_, h)| h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_pane_has_no_pty_and_is_a_terminal_until_marked() {
        let p = CompositePane::new_content(4, "Web", 24, 80);
        assert!(p.child_pid().is_none(), "no child process");
        assert_eq!(p.window_kind(), WindowKind::Terminal);
        assert_eq!(p.title(), "Web");
    }

    #[test]
    fn browser_window_kind_title_and_focus() {
        let mut p = CompositePane::new_content(4, "Web", 24, 80);
        p.make_browser_window("about:blank");
        assert_eq!(p.window_kind(), WindowKind::Browser);
        assert!(p.browser_canvas().is_some());
        assert!(p.content_focused(), "the page takes the keyboard");
        assert!(!p.is_prompt_visible(), "prompt hidden while the page has focus");
        p.browser_canvas_mut().unwrap().set_focus(false);
        assert!(p.is_prompt_visible(), "Ctrl+] hands the keyboard back to the prompt");
    }

    #[test]
    fn overlay_on_terminal_pane_stays_terminal() {
        let mut p = CompositePane::new_headless(1, 24, 80);
        p.open_browser("about:blank");
        assert_eq!(p.window_kind(), WindowKind::Terminal);
        p.browser_canvas_mut().unwrap().set_focus(true);
        assert!(p.is_prompt_visible(), "overlay behaviour unchanged: the prompt still shows");
    }

    #[test]
    fn titles_are_sanitised_and_capped() {
        assert_eq!(browser_window_title("Example", "https://example.com/a"), "Example - example.com");
        assert_eq!(browser_window_title("", "https://u:p@host.test:81/x?q"), "host.test:81");
        assert_eq!(browser_window_title("a\x1b]0;evil\x07b", "about:blank"), "a ]0;evil b - about:blank");
        assert_eq!(browser_window_title("", ""), "");
        assert_eq!(browser_window_title(&"x".repeat(200), "https://h").chars().count(), PAGE_TITLE_MAX);
    }

    #[test]
    fn renamed_browser_window_keeps_its_name() {
        let mut p = CompositePane::new_content(2, "Web", 24, 80);
        p.make_browser_window("about:blank");
        p.set_custom_title("Docs");
        assert!(!p.sync_browser_window_title());
        assert_eq!(p.title(), "Docs");
    }
}
