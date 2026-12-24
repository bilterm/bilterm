//! The link menu (`URL-01`): rows, state and the `Action::LinkMenu` executor. Right-click on a
//! URL and `:link-menu` (alias `:url-menu`) both land here.

use crate::wm::WindowManager;

/// One row of the link menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkMenuItem {
    /// Open with this browser id (`None` = the system default).
    OpenUrl(Option<String>),
    /// Copy the URL to the clipboard.
    Copy,
}

impl LinkMenuItem {
    pub fn label(&self) -> String {
        match self {
            Self::OpenUrl(None) => "Open in default browser".to_string(),
            Self::OpenUrl(Some(id)) => format!("Open in {}", crate::url_open::browser_label(id)),
            Self::Copy => "Copy URL".to_string(),
        }
    }
}

/// The open link menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkMenuState {
    pub url: String,
    /// Screen cell the menu hangs from (`None`: centred).
    pub anchor: Option<(u16, u16)>,
    pub items: Vec<LinkMenuItem>,
    pub selected: usize,
}

/// `Action::LinkMenu` operations (`:link-menu ...`, right-click on a URL, menu keys and clicks).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkMenuOp {
    /// Open the menu for `url` (default: the selected URL or the URL under the copy cursor),
    /// hanging from screen cell `at` (mouse) or centred (keyboard / colon).
    Open { url: Option<String>, at: Option<(u16, u16)> },
    Next,
    Prev,
    /// Run row `n` (`None` = the selected row).
    Pick(Option<usize>),
    Close,
    /// Run the Copy row of the open menu, else copy the target under the copy cursor.
    CopyTarget,
}

impl LinkMenuOp {
    pub fn colon_form(&self) -> String {
        match self {
            Self::Open { url: None, .. } => ":link-menu".to_string(),
            Self::Open { url: Some(u), .. } => format!(":link-menu {u}"),
            Self::Next => ":link-menu next".to_string(),
            Self::Prev => ":link-menu prev".to_string(),
            Self::Pick(None) => ":link-menu pick".to_string(),
            Self::Pick(Some(n)) => format!(":link-menu pick {}", n + 1),
            Self::Close => ":link-menu close".to_string(),
            Self::CopyTarget => ":link-menu copy".to_string(),
        }
    }
}

impl WindowManager {
    /// The open link menu, if any.
    pub fn link_menu(&self) -> Option<&LinkMenuState> {
        self.url_open.menu.as_ref()
    }

    /// Executor for `Action::LinkMenu`. Never quits.
    pub fn apply_link_menu(&mut self, op: LinkMenuOp) -> bool {
        match op {
            LinkMenuOp::Open { url, at } => {
                let Some(url) = url.or_else(|| self.url_at_selection_or_cursor()) else {
                    self.active_pane_mut().set_status_message(Some("URL menu: no URL here".to_string()));
                    return false;
                };
                let Ok(url) = crate::url_open::validate_open_url(&url) else {
                    self.active_pane_mut().set_status_message(Some("URL menu: not an openable URL".to_string()));
                    return false;
                };
                let mut items = vec![LinkMenuItem::OpenUrl(None)];
                if !url.to_ascii_lowercase().starts_with("mailto:") {
                    items.extend(self.url_open_browser_ids().into_iter().take(crate::url_open::MAX_BROWSERS).map(|b| LinkMenuItem::OpenUrl(Some(b))));
                }
                items.push(LinkMenuItem::Copy);
                self.url_open.menu_remote = self.link_source_is_remote();
                self.url_open.menu = Some(LinkMenuState { url, anchor: at, items, selected: 0 });
            }
            LinkMenuOp::Next | LinkMenuOp::Prev => {
                if let Some(m) = self.url_open.menu.as_mut() {
                    let n = m.items.len().max(1);
                    m.selected = if op == LinkMenuOp::Next { (m.selected + 1) % n } else { (m.selected + n - 1) % n };
                }
            }
            LinkMenuOp::Close => self.url_open.menu = None,
            LinkMenuOp::Pick(idx) => {
                let Some(menu) = self.url_open.menu.take() else { return false };
                match menu.items.get(idx.unwrap_or(menu.selected)) {
                    Some(LinkMenuItem::OpenUrl(_)) if self.url_open.menu_remote && crate::links::fileurl::is_file_url(&menu.url) => {
                        self.active_pane_mut().set_status_message(Some("Open URL: refusing to open a file:// URL from a remote pane".to_string()));
                    }
                    Some(LinkMenuItem::OpenUrl(b)) => return self.execute_open_url(Some(&menu.url), b.as_deref()),
                    Some(LinkMenuItem::Copy) => self.copy_link(&menu.url),
                    None => {}
                }
            }
            LinkMenuOp::CopyTarget => {
                // Never routed through `Pick`: that is write-gated for API callers and can open.
                if let Some(menu) = self.url_open.menu.take() {
                    self.copy_link(&menu.url);
                    return false;
                }
                match self.url_at_selection_or_cursor().and_then(|u| crate::url_open::validate_open_url(&u).ok()) {
                    Some(url) => self.copy_link(&url),
                    None => self.active_pane_mut().set_status_message(Some("URL menu: no URL here".to_string())),
                }
            }
        }
        false
    }

    fn copy_link(&mut self, url: &str) {
        let pane = self.active_pane_mut();
        pane.record_yank(url);
        pane.set_status_message(Some(format!("Copied URL: {url}")));
        self.sync_clipboard_records();
    }
}
