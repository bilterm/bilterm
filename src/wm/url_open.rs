//! Clickable URLs, WM side (`URL-01`): the open decision, the right-click browser menu and the
//! queue of opens bound for a thin client.
//!
//! Every open lowers to `Action::OpenUrl` (click, menu pick, `:open-url`, RPC/MCP `wm.command`)
//! and lands in [`WindowManager::execute_open_url`]. Where the browser starts depends on
//! [`UrlOpenTarget`]: `Local` launches on this machine (or reports in headless runs, or calls an
//! injected [`UrlOpener`] in tests); `Client` (set by the composed-screen host while it applies a
//! thin client's input) queues the request so the host sends it to that client, which opens it on
//! the machine where the user is sitting. Terminal output never reaches this path by itself: an
//! open needs a click, a key, a colon command or an API call.

use crate::action::Action;
use crate::wm::WindowManager;

/// One request to open `url`, optionally in a named browser (an id from the opener's own table).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UrlOpenRequest {
    pub url: String,
    pub browser: Option<String>,
}

/// Test seam replacing the real launcher for `Local` opens. Returns the status text.
pub type UrlOpener = Box<dyn FnMut(&UrlOpenRequest) -> Result<String, String> + Send>;

/// Where an open requested right now must happen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum UrlOpenTarget {
    /// This process's machine (in-process UI, GUI, local RPC).
    #[default]
    Local,
    /// The thin client whose input is being applied; `browsers` are the ids it detected,
    /// `can_open` is false for an older client that cannot open URLs and `local_files` is true
    /// only for a client on this machine, the one case where a `file://` URL may be opened.
    Client { browsers: Vec<String>, can_open: bool, local_files: bool },
}

/// One row of the URL menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UrlMenuItem {
    /// Open with this browser id (`None` = the system default).
    Open(Option<String>),
    /// Copy the URL to the clipboard.
    Copy,
}

impl UrlMenuItem {
    pub fn label(&self) -> String {
        match self {
            Self::Open(None) => "Open in default browser".to_string(),
            Self::Open(Some(id)) => format!("Open in {}", crate::url_open::browser_label(id)),
            Self::Copy => "Copy URL".to_string(),
        }
    }
}

/// The open URL menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UrlMenuState {
    pub url: String,
    /// Screen cell the menu hangs from (`None`: centred).
    pub anchor: Option<(u16, u16)>,
    pub items: Vec<UrlMenuItem>,
    pub selected: usize,
}

/// `Action::UrlMenu` operations (`:url-menu ...`, right-click on a URL, menu keys and clicks).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UrlMenuOp {
    /// Open the menu for `url` (default: the selected URL or the URL under the copy cursor),
    /// hanging from screen cell `at` (mouse) or centred (keyboard / colon).
    Open { url: Option<String>, at: Option<(u16, u16)> },
    Next,
    Prev,
    /// Run row `n` (`None` = the selected row).
    Pick(Option<usize>),
    Close,
}

impl UrlMenuOp {
    pub fn colon_form(&self) -> String {
        match self {
            Self::Open { url: None, .. } => ":url-menu".to_string(),
            Self::Open { url: Some(u), .. } => format!(":url-menu {u}"),
            Self::Next => ":url-menu next".to_string(),
            Self::Prev => ":url-menu prev".to_string(),
            Self::Pick(None) => ":url-menu pick".to_string(),
            Self::Pick(Some(n)) => format!(":url-menu pick {}", n + 1),
            Self::Close => ":url-menu close".to_string(),
        }
    }
}

/// Private per-WM state.
#[derive(Default)]
pub struct UrlOpenState {
    target: UrlOpenTarget,
    client_queue: Vec<UrlOpenRequest>,
    opener: Option<UrlOpener>,
    menu: Option<UrlMenuState>,
    /// The open menu's URL was offered by a remote pane.
    menu_remote: bool,
}

/// Most opens queued for a client within one applied event (a burst is a bug, not a user).
const MAX_CLIENT_QUEUE: usize = 4;

/// Parses `:open-url [BROWSER] [URL]` and `:url-menu ...` (`None` for any other head).
pub fn parse_url_colon(head: &str, args: &[&str]) -> Option<Result<Action, String>> {
    const OPEN_USAGE: &str = "Usage: :open-url [default|<browser-id>] [url]";
    const MENU_USAGE: &str = "Usage: :url-menu [url | next | prev | pick [N] | close]";
    let looks_like_url = |t: &str| t.contains("://") || t.to_ascii_lowercase().starts_with("mailto:");
    match head {
        "open-url" | "openurl" => {
            let (mut url, mut browser) = (None, None);
            for t in args {
                if looks_like_url(t) && url.is_none() {
                    url = Some((*t).to_string());
                } else if browser.is_none() && url.is_none() && (*t == "default" || crate::url_open::is_valid_browser_id(t)) {
                    browser = Some((*t != "default").then(|| (*t).to_string()));
                } else {
                    return Some(Err(OPEN_USAGE.to_string()));
                }
            }
            Some(Ok(Action::OpenUrl { url, browser: browser.flatten() }))
        }
        "url-menu" | "urlmenu" => Some(match args {
            [] => Ok(UrlMenuOp::Open { url: None, at: None }),
            ["next"] => Ok(UrlMenuOp::Next),
            ["prev"] => Ok(UrlMenuOp::Prev),
            ["close"] => Ok(UrlMenuOp::Close),
            ["pick"] => Ok(UrlMenuOp::Pick(None)),
            ["pick", n] => n.parse::<usize>().ok().filter(|n| *n >= 1).map(|n| UrlMenuOp::Pick(Some(n - 1))).ok_or_else(|| MENU_USAGE.to_string()),
            [u] if looks_like_url(u) => Ok(UrlMenuOp::Open { url: Some((*u).to_string()), at: None }),
            _ => Err(MENU_USAGE.to_string()),
        }
        .map(Action::UrlMenu)),
        _ => None,
    }
}

impl WindowManager {
    /// Sets where opens happen until reset (the composed-screen host brackets client input).
    pub fn set_url_open_target(&mut self, target: UrlOpenTarget) {
        self.url_open.target = target;
    }

    /// Opens queued for the thin client whose input was just applied.
    pub fn take_client_url_opens(&mut self) -> Vec<UrlOpenRequest> {
        std::mem::take(&mut self.url_open.client_queue)
    }

    /// Replaces the local launcher (tests: never start a real browser).
    pub fn set_url_opener(&mut self, opener: Option<UrlOpener>) {
        self.url_open.opener = opener;
    }

    /// The open URL menu, if any.
    pub fn url_menu(&self) -> Option<&UrlMenuState> {
        self.url_open.menu.as_ref()
    }

    /// The URL the keyboard commands act on: the selected text when it is a URL, else the URL
    /// under the copy-mode cursor of the active pane.
    pub fn url_at_selection_or_cursor(&mut self) -> Option<String> {
        let pane = self.active_pane_mut();
        if pane.copy_mode().has_selection() {
            let text = pane.copy_mode().extract_selected_text(&pane.vt().snapshot());
            if let Ok(u) = crate::url_open::validate_open_url(&text) {
                return Some(u);
            }
        }
        let (r, c) = (pane.copy_mode().cursor_row, pane.copy_mode().cursor_col);
        pane.vt().url_span_at(r, c).map(|s| s.url)
    }

    /// Browser ids offered for the current target.
    fn url_open_browser_ids(&self) -> Vec<String> {
        match &self.url_open.target {
            UrlOpenTarget::Local => crate::url_open::installed_browser_ids(),
            UrlOpenTarget::Client { browsers, .. } => browsers.clone(),
        }
    }

    /// Routes one validated request; returns the status text.
    fn dispatch_url_open(&mut self, req: UrlOpenRequest) -> Result<String, String> {
        match &self.url_open.target {
            UrlOpenTarget::Client { can_open: false, .. } => {
                Err("this thin client cannot open URLs (update bilterm on the client); copy the URL instead".to_string())
            }
            UrlOpenTarget::Client { browsers, .. } => {
                if let Some(b) = &req.browser
                    && !browsers.contains(b)
                {
                    return Err(format!("browser '{b}' is not installed on the client"));
                }
                if self.url_open.client_queue.len() >= MAX_CLIENT_QUEUE {
                    return Err("too many URL opens at once".to_string());
                }
                let msg = format!("opening {} on the client", req.url);
                self.url_open.client_queue.push(req);
                Ok(msg)
            }
            UrlOpenTarget::Local => {
                if let Some(opener) = self.url_open.opener.as_mut() {
                    opener(&req)
                } else if self.is_headless() {
                    Ok(format!("would open {} (headless)", req.url))
                } else {
                    crate::url_open::open_url(&req.url, req.browser.as_deref())
                }
            }
        }
    }

    /// Whether the pane a link was just picked in shows another machine. The quick terminal floats
    /// over the active pane, so while it is open either one may be the source.
    fn link_source_is_remote(&self) -> bool {
        let quick = &self.quick_terminal;
        self.pane_origin(self.active_pane_id()).is_remote()
            || quick.visible && (quick.pane.remote_target().is_some() || quick.pane.remote_input_tap())
    }

    /// Every open on this side passes here. A `file://` URL from a remote pane is refused (the
    /// path means something else on this machine); otherwise it is classified and replaced by the
    /// URL of exactly the file that was checked. Other schemes pass through.
    pub(crate) fn gate_open_target(&self, url: &str) -> Result<String, String> {
        if !crate::links::fileurl::is_file_url(url) {
            return Ok(url.to_string());
        }
        if self.link_source_is_remote() {
            return Err("refusing to open a file:// URL from a remote pane".to_string());
        }
        if matches!(self.url_open.target, UrlOpenTarget::Client { local_files: false, .. }) {
            return Err("only a local client may open files".to_string());
        }
        crate::links::fileurl::gate_file_url(url)
    }

    /// Executor for `Action::OpenUrl` (`:open-url`). Never quits.
    pub fn execute_open_url(&mut self, url: Option<&str>, browser: Option<&str>) -> bool {
        let candidate = url.map(str::to_string).or_else(|| self.url_at_selection_or_cursor());
        let result = match candidate {
            None => Err("no URL here (select one, or give it: :open-url <url>)".to_string()),
            Some(raw) => match crate::url_open::validate_open_url(&raw) {
                Err(e) => Err(e),
                Ok(_) if browser.is_some_and(|b| !crate::url_open::is_valid_browser_id(b)) => Err("invalid browser id".to_string()),
                Ok(valid) => self.gate_open_target(&valid).and_then(|url| self.dispatch_url_open(UrlOpenRequest { url, browser: browser.map(str::to_string) })),
            },
        };
        let (ok, msg) = match result {
            Ok(m) => (true, format!("Open URL: {m}")),
            Err(e) => (false, format!("Open URL: {e}")),
        };
        if !ok {
            self.record_automation_error(msg.clone());
        }
        let data = format!("{{\"ok\":{ok},\"message\":{}}}", crate::api::JsonValue::String(msg.clone()).to_json_string());
        self.set_command_data(data);
        self.active_pane_mut().set_status_message(Some(msg));
        false
    }

    /// Executor for `Action::UrlMenu`. Never quits.
    pub fn apply_url_menu(&mut self, op: UrlMenuOp) -> bool {
        match op {
            UrlMenuOp::Open { url, at } => {
                let Some(url) = url.or_else(|| self.url_at_selection_or_cursor()) else {
                    self.active_pane_mut().set_status_message(Some("URL menu: no URL here".to_string()));
                    return false;
                };
                let Ok(url) = crate::url_open::validate_open_url(&url) else {
                    self.active_pane_mut().set_status_message(Some("URL menu: not an openable URL".to_string()));
                    return false;
                };
                let mut items = vec![UrlMenuItem::Open(None)];
                if !url.to_ascii_lowercase().starts_with("mailto:") {
                    items.extend(self.url_open_browser_ids().into_iter().take(crate::url_open::MAX_BROWSERS).map(|b| UrlMenuItem::Open(Some(b))));
                }
                items.push(UrlMenuItem::Copy);
                self.url_open.menu_remote = self.link_source_is_remote();
                self.url_open.menu = Some(UrlMenuState { url, anchor: at, items, selected: 0 });
            }
            UrlMenuOp::Next | UrlMenuOp::Prev => {
                if let Some(m) = self.url_open.menu.as_mut() {
                    let n = m.items.len().max(1);
                    m.selected = if op == UrlMenuOp::Next { (m.selected + 1) % n } else { (m.selected + n - 1) % n };
                }
            }
            UrlMenuOp::Close => self.url_open.menu = None,
            UrlMenuOp::Pick(idx) => {
                let Some(menu) = self.url_open.menu.take() else { return false };
                match menu.items.get(idx.unwrap_or(menu.selected)) {
                    Some(UrlMenuItem::Open(_)) if self.url_open.menu_remote && crate::links::fileurl::is_file_url(&menu.url) => {
                        self.active_pane_mut().set_status_message(Some("Open URL: refusing to open a file:// URL from a remote pane".to_string()));
                    }
                    Some(UrlMenuItem::Open(b)) => return self.execute_open_url(Some(&menu.url), b.as_deref()),
                    Some(UrlMenuItem::Copy) => {
                        let pane = self.active_pane_mut();
                        pane.record_yank(&menu.url);
                        pane.set_status_message(Some(format!("Copied URL: {}", menu.url)));
                        self.sync_clipboard_records();
                    }
                    None => {}
                }
            }
        }
        false
    }
}

#[cfg(test)]
#[path = "url_open_tests.rs"]
mod tests;
