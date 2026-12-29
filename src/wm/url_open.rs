//! Clickable URLs, WM side (`URL-01`): the open decision and the queue of opens bound for a thin
//! client. The right-click menu is in `link_menu.rs`.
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

/// Test seam replacing the system opener for `:open-path` app and reveal: program and argv.
pub type PathLauncher = Box<dyn FnMut(&str, &[String]) -> Result<(), String> + Send>;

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

/// Private per-WM state.
#[derive(Default)]
pub struct UrlOpenState {
    pub(super) target: UrlOpenTarget,
    pub(super) launcher: Option<PathLauncher>,
    client_queue: Vec<UrlOpenRequest>,
    opener: Option<UrlOpener>,
    pub(super) menu: Option<super::link_menu::LinkMenuState>,
    /// The open menu's URL was offered by a remote pane.
    pub(super) menu_remote: bool,
    /// The pane whose link the open menu highlights, where its viewport was, and its selection
    /// before that.
    pub(super) menu_highlight: Option<(crate::pane::PaneId, usize, crate::pane::CopyModeState)>,
    /// Where "Open with" looks for applications (`None`: the XDG data directories).
    pub(super) app_dirs: Option<Vec<std::path::PathBuf>>,
}

/// Most opens queued for a client within one applied event (a burst is a bug, not a user).
const MAX_CLIENT_QUEUE: usize = 4;

/// What an API caller without `[api] allow_config_write` is told when it asks for an open.
pub(crate) const API_OPEN_DISABLED: &str = "opening the system browser over the API is disabled; set [api] allow_config_write = true in config.toml";

/// Whether a colon argument is a URL rather than a browser id or a keyword.
pub(crate) fn looks_like_url(t: &str) -> bool {
    t.contains("://") || t.to_ascii_lowercase().starts_with("mailto:")
}

/// Parses `:open-url [BROWSER] [URL]` (`None` for any other head).
pub fn parse_url_colon(head: &str, args: &[&str]) -> Option<Result<Action, String>> {
    const OPEN_USAGE: &str = "Usage: :open-url [default|<browser-id>] [url]";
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

    /// Replaces the system opener for paths (tests: never start a real program).
    pub fn set_path_launcher(&mut self, launcher: Option<PathLauncher>) {
        self.url_open.launcher = launcher;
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
    pub(super) fn url_open_browser_ids(&self) -> Vec<String> {
        match &self.url_open.target {
            UrlOpenTarget::Local => crate::url_open::installed_browser_ids(),
            UrlOpenTarget::Client { browsers, .. } => browsers.clone(),
        }
    }

    /// Routes one validated request; returns the status text.
    pub(super) fn dispatch_url_open(&mut self, req: UrlOpenRequest) -> Result<String, String> {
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
    pub(crate) fn link_source_is_remote(&self) -> bool {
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
            // Checked here too: injected keys and clicks reach this without the RPC gate, and the
            // refusal must come before anything that looks at a file.
            _ if self.api_path_blind() => Err(API_OPEN_DISABLED.to_string()),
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
}

#[cfg(test)]
#[path = "url_open_tests.rs"]
mod tests;
