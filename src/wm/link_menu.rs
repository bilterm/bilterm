//! The link menu (`URL-01`, `LINK-02`): rows, state and the `Action::LinkMenu` executor. Right-click
//! on a URL or a path and `:link-menu` (alias `:url-menu`) both land here.
//!
//! A path menu lists only what [`allowed_verbs`] permits for the file's class. For a remote pane the
//! local file system is never looked at: the rows are Copy and Insert. An API caller without the
//! write gate cannot open or steer the menu, only close it or copy its target.

use crate::links::path::{PathRef, parse_path_token, resolve, split_position};
use crate::pane::CompositePane;
use crate::links::safety::FileClass;
use crate::ext_browser::OpenerPlatform;
use crate::links::apps::DesktopApp;
use crate::links::{LinkSpan, LinkTarget, OpenHow};
use crate::pane::{CopyOrigin, CopySelectionKind, PaneId};
use crate::wm::WindowManager;
use crate::wm::open_path::{allowed_verbs, home_dir, opener_can_take, refuse_control};
use crate::wm::url_open::{UrlOpenTarget, looks_like_url};


/// Why an API caller without the write gate is refused: the person's next Enter runs what the menu
/// shows.
pub(crate) const API_MENU_DISABLED: &str =
    "the link menu over the API is disabled (close and copy work); set [api] allow_config_write = true in config.toml";

/// Longest URL or path kept in the header line.
const HEADER_CAP: usize = 200;

/// Words `:link-menu` reads as operations; a path spelled like one is quoted.
pub(crate) const MENU_WORDS: [&str; 5] = ["next", "prev", "close", "copy", "pick"];

/// One row of the link menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkMenuItem {
    /// Open with this browser id (`None` = the system default).
    OpenUrl(Option<String>),
    /// Let the user choose what opens the URL.
    UrlWith,
    /// Open with this application (a row of the "Open with" list).
    App(DesktopApp),
    /// Copy the URL or the path to the clipboard.
    Copy,
    /// Run this verb on the path.
    Path(OpenHow),
}

/// The open link menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkMenuState {
    /// A local path is stored canonical, a remote one as written.
    pub target: LinkTarget,
    /// The URL or path, made safe to draw.
    pub header: String,
    /// Why rows are missing (drawn dim, not selectable).
    pub note: Option<String>,
    /// The pane the link was seen in (`0` = the quick terminal).
    pub pane: PaneId,
    /// Screen cell the menu hangs from (`None`: centred).
    pub anchor: Option<(u16, u16)>,
    pub items: Vec<LinkMenuItem>,
    pub selected: usize,
}

impl LinkMenuState {
    /// The text of row `item`.
    pub fn label(&self, item: &LinkMenuItem) -> String {
        let text = match item {
            LinkMenuItem::OpenUrl(None) => "Open",
            LinkMenuItem::OpenUrl(Some(id)) => return format!("Open in {}", crate::url_open::browser_label(id)),
            LinkMenuItem::Copy if matches!(self.target, LinkTarget::Url(_) | LinkTarget::Osc8 { .. }) => "Copy link",
            LinkMenuItem::Copy => "Copy path",
            LinkMenuItem::UrlWith | LinkMenuItem::Path(OpenHow::With) => "Open with…",
            LinkMenuItem::App(app) => return crate::vt::sanitize_display(&app.name, HEADER_CAP),
            LinkMenuItem::Path(how) => match how {
                OpenHow::Editor if self.is_remote_menu() => "Open in remote editor pane",
                OpenHow::Pager if self.is_remote_menu() => "Open in remote pager pane",
                OpenHow::Editor => "Open in editor pane",
                OpenHow::Pager => "Open in pager pane",
                OpenHow::App => "Open with default app",
                OpenHow::Reveal => "Show in file manager",
                OpenHow::NewPaneHere => "New pane here",
                // Only a directory has a "new pane" row.
                OpenHow::Insert if self.items.contains(&LinkMenuItem::Path(OpenHow::NewPaneHere)) => "cd here",
                OpenHow::Insert => "Insert path",
                OpenHow::Default | OpenHow::With => "Open",
                OpenHow::Copy => "Copy path",
            },
        };
        text.to_string()
    }

    fn is_remote_menu(&self) -> bool {
        self.note.as_deref().is_some_and(|n| n.starts_with("Remote "))
    }
}

/// `Action::LinkMenu` operations (`:link-menu ...`, right-click on a link, menu keys and clicks).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkMenuOp {
    /// Open the menu for `target`, a URL or `path[:line[:col]]` (default: the selection, else the
    /// link under the copy cursor), hanging from screen cell `at` (mouse) or centred.
    Open { target: Option<String>, at: Option<(u16, u16)> },
    /// Open the menu for a path a hit test already split from its position. It is never split
    /// again: a name may itself end in `:<digits>`.
    OpenFound { path: PathRef, at: Option<(u16, u16)> },
    /// Open the menu for an `OSC 8` hyperlink, always displaying the real destination URI.
    OpenOsc8 { uri: String, text: String, at: Option<(u16, u16)> },
    Next,
    Prev,
    /// Run row `n` (`None` = the selected row).
    Pick(Option<usize>),
    Close,
    /// Run the Copy row of the open menu, else copy the target under the copy cursor.
    CopyTarget,
    /// Copy what the menu's Copy row would give for this target (a hint's `Shift`+label).
    CopyFound { target: LinkTarget },
}

impl LinkMenuOp {
    /// Whether an API caller needs `[api] allow_config_write` for this op.
    pub(crate) fn needs_write_gate(&self) -> bool {
        !matches!(self, Self::Close | Self::CopyTarget | Self::CopyFound { .. })
    }

    pub fn colon_form(&self) -> String {
        match self {
            Self::Open { target: None, .. } => ":link-menu".to_string(),
            Self::Open { target: Some(t), .. } => {
                let word = t.split_whitespace().next().unwrap_or_default();
                let quote = if MENU_WORDS.contains(&word) { "\"" } else { "" };
                format!(":link-menu {quote}{t}{quote}")
            }
            Self::OpenFound { path, .. } => {
                Self::Open { target: Some(target_text(&path.raw, path.line, path.col)), at: None }.colon_form()
            }
            Self::OpenOsc8 { uri, .. } => Self::Open { target: Some(uri.clone()), at: None }.colon_form(),
            Self::Next => ":link-menu next".to_string(),
            Self::Prev => ":link-menu prev".to_string(),
            Self::Pick(None) => ":link-menu pick".to_string(),
            Self::Pick(Some(n)) => format!(":link-menu pick {}", n + 1),
            Self::Close => ":link-menu close".to_string(),
            Self::CopyTarget => ":link-menu copy".to_string(),
            Self::CopyFound { target: LinkTarget::Url(url) } => format!(":link-menu copy {url}"),
            Self::CopyFound { target: LinkTarget::Osc8 { uri, .. } } => format!(":link-menu copy {uri}"),
            Self::CopyFound { target: LinkTarget::Path { raw, line, col } } => {
                format!(":link-menu copy {}", target_text(raw, *line, *col))
            }
        }
    }
}

/// A path and its position as one `:link-menu` argument.
pub(crate) fn target_text(path: &str, line: Option<u32>, col: Option<u32>) -> String {
    match (line, col) {
        (Some(l), Some(c)) => format!("{path}:{l}:{c}"),
        (Some(l), None) => format!("{path}:{l}"),
        (None, _) => path.to_string(),
    }
}

/// Why `class` has fewer rows than a text file (`None` for text and directories).
fn class_note(class: &FileClass) -> Option<String> {
    match class {
        FileClass::Text | FileClass::Dir => None,
        FileClass::Binary => Some("Binary file: no editor".to_string()),
        FileClass::Launchable { rule, text: true } => Some(format!("Launchable ({rule}): no app or reveal")),
        FileClass::Launchable { rule, .. } => Some(format!("Launchable ({rule}): copy or insert only")),
        FileClass::Special => Some("Special file: copy or insert only".to_string()),
    }
}

/// Whether an app or reveal row for `path` could work where `target` opens things. Other rows
/// always can.
fn offered(how: OpenHow, platform: OpenerPlatform, path: &str, target: &UrlOpenTarget) -> bool {
    if !matches!(how, OpenHow::App | OpenHow::With | OpenHow::Reveal) {
        return true;
    }
    match target {
        // A client is offered the browsers it has.
        UrlOpenTarget::Client { local_files, browsers, .. } => *local_files && (how != OpenHow::With || !browsers.is_empty()),
        // A chooser takes any name.
        UrlOpenTarget::Local if how == OpenHow::With => true,
        UrlOpenTarget::Local => opener_can_take(platform, path),
    }
}

/// Selects the whole of `span` in `pane`, as a mouse selection. Returns the viewport's top line.
pub(crate) fn select_span(pane: &mut CompositePane, span: &LinkSpan) -> usize {
    let top_abs = pane.vt_mut().viewport_top_abs();
    let copy = pane.copy_mode_mut();
    copy.begin_selection(span.start.0, span.start.1, CopySelectionKind::Char, top_abs);
    (copy.cursor_row, copy.cursor_col) = span.end;
    copy.active = true;
    copy.visual_lock = false;
    copy.origin = CopyOrigin::Mouse;
    top_abs
}

/// A link to show the menu for.
enum Found {
    /// As typed or selected: a URL, or `path[:line[:col]]`.
    Text(String),
    /// A path the hit test has already split from its position.
    Path(PathRef),
    /// An explicit `OSC 8` hyperlink with its real destination URI and visible text.
    Osc8 { uri: String, text: String },
}

/// What a menu is about, before it has a place on screen.
struct Rows {
    target: LinkTarget,
    note: Option<String>,
    items: Vec<LinkMenuItem>,
}

impl WindowManager {
    /// The open link menu, if any.
    pub fn link_menu(&self) -> Option<&LinkMenuState> {
        self.url_open.menu.as_ref()
    }

    /// Executor for `Action::LinkMenu`. Never quits.
    pub fn apply_link_menu(&mut self, op: LinkMenuOp) -> bool {
        match op {
            // Injected keys and clicks reach this without the RPC gate.
            _ if op.needs_write_gate() && self.api_path_blind() => {
                self.record_automation_error(API_MENU_DISABLED.to_string());
                self.link_status(API_MENU_DISABLED);
            }
            LinkMenuOp::Open { target, at } => self.open_link_menu(target.map(Found::Text), at),
            LinkMenuOp::OpenFound { path, at } => self.open_link_menu(Some(Found::Path(path)), at),
            LinkMenuOp::OpenOsc8 { uri, text, at } => self.open_link_menu(Some(Found::Osc8 { uri, text }), at),
            LinkMenuOp::Next | LinkMenuOp::Prev => {
                if let Some(m) = self.url_open.menu.as_mut() {
                    let n = m.items.len().max(1);
                    m.selected = if op == LinkMenuOp::Next { (m.selected + 1) % n } else { (m.selected + n - 1) % n };
                }
            }
            LinkMenuOp::Close => {
                self.close_link_menu();
            }
            LinkMenuOp::Pick(idx) => return self.pick_link_row(idx),
            LinkMenuOp::CopyFound { target } => {
                let source = self.link_source_pane_id();
                let found = match target {
                    LinkTarget::Url(url) => Found::Text(url),
                    LinkTarget::Path { raw, line, col } => Found::Path(PathRef { raw, line, col }),
                    LinkTarget::Osc8 { uri, text } => Found::Osc8 { uri, text },
                };
                match self.link_rows(source, found) {
                    Ok(rows) => self.copy_link(source, &rows.target),
                    Err(e) => self.link_status(&e),
                }
            }
            LinkMenuOp::CopyTarget => {
                // Never routed through `Pick`: that is write-gated for API callers and can open.
                if let Some(menu) = self.close_link_menu() {
                    self.copy_link(menu.pane, &menu.target);
                    return false;
                }
                let source = self.link_source_pane_id();
                match self.link_target_here(source).and_then(|t| self.link_rows(source, t).ok()) {
                    Some(rows) => self.copy_link(source, &rows.target),
                    None => self.link_status("URL menu: no URL here"),
                }
            }
        }
        false
    }

    /// Closes the menu, if it is open, and takes its highlight off again.
    pub(crate) fn close_link_menu(&mut self) -> Option<LinkMenuState> {
        if let Some((id, top, before)) = self.url_open.menu_highlight.take()
            && let Some(pane) = self.source_pane_mut(id)
        {
            let unmoved = pane.vt_mut().viewport_top_abs() == top;
            let copy = pane.copy_mode_mut();
            if before.active && unmoved {
                *copy = before;
            } else if copy.origin == CopyOrigin::Mouse {
                copy.clear_selection();
            }
        }
        self.url_open.menu.take()
    }

    /// Highlights the link the menu was just opened on, for as long as the menu is open. Nothing
    /// is copied, and the pane's own selection comes back afterwards.
    pub(crate) fn highlight_menu_link(&mut self, span: &LinkSpan) {
        let Some(id) = self.url_open.menu.as_ref().map(|m| m.pane) else { return };
        let Some(pane) = self.source_pane_mut(id) else { return };
        let before = pane.copy_mode().clone();
        let top = select_span(pane, span);
        self.url_open.menu_highlight = Some((id, top, before));
    }

    fn link_status(&mut self, message: &str) {
        self.active_pane_mut().set_status_message(Some(message.to_string()));
    }

    /// Whether what pane `source` shows lives on another machine.
    fn link_pane_is_remote(&self, source: PaneId) -> bool {
        self.pane_origin(source).is_remote() || self.link_source_is_remote()
    }

    /// Whether paths seen in `source` are only text here: no look at the local file system.
    fn link_path_is_opaque(&self, source: PaneId) -> bool {
        self.link_pane_is_remote(source) || self.api_path_blind()
    }

    /// The one existence rule for links seen in `pane` (id `source`), for the menu and for hints:
    /// where paths are only text, every path counts and the file system is not looked at.
    pub(crate) fn link_exists_rule(&self, source: PaneId, pane: &CompositePane) -> impl Fn(&PathRef) -> bool + use<> {
        let opaque = self.link_path_is_opaque(source);
        let cwd = if opaque { None } else { pane.known_cwd() };
        let home = home_dir();
        move |p: &PathRef| opaque || resolve(&p.raw, cwd.as_deref(), home.as_deref()).is_ok()
    }

    fn open_link_menu(&mut self, found: Option<Found>, at: Option<(u16, u16)>) {
        let source = self.link_source_pane_id();
        let Some(found) = found.or_else(|| self.link_target_here(source)) else {
            return self.link_status("URL menu: no URL here");
        };
        let header_override = match &found {
            Found::Osc8 { uri, .. } => Some(uri.clone()),
            _ => None,
        };
        let Rows { target, note, items } = match self.link_rows(source, found) {
            Ok(rows) => rows,
            Err(e) => return self.link_status(&e),
        };
        let shown = match (&header_override, &target) {
            (Some(uri), _) => uri.as_str(),
            (None, LinkTarget::Url(s) | LinkTarget::Path { raw: s, .. } | LinkTarget::Osc8 { uri: s, .. }) => s.as_str(),
        };
        let header = crate::vt::sanitize_display(shown, HEADER_CAP);
        self.close_link_menu();
        self.url_open.menu_remote = self.link_path_is_opaque(source);
        self.url_open.menu = Some(LinkMenuState { target, header, note, pane: source, anchor: at, items, selected: 0 });
    }

    /// The rows for `target`, a URL or a path seen in pane `source`.
    fn link_rows(&self, source: PaneId, found: Found) -> Result<Rows, String> {
        let target = match found {
            Found::Path(path) => return self.path_rows(source, path),
            Found::Osc8 { uri, text } => return self.osc8_rows(source, uri, text),
            Found::Text(text) if !looks_like_url(&text) => return self.path_rows(source, split_position(&text)),
            Found::Text(url) => url,
        };
        let url = crate::url_open::validate_open_url(&target).map_err(|_| "URL menu: not an openable URL".to_string())?;
        Ok(self.url_rows(source, url))
    }

    fn url_rows(&self, source: PaneId, url: String) -> Rows {
        if crate::links::fileurl::is_file_url(&url) {
            return self.file_url_rows(source, url);
        }
        let mut items = vec![LinkMenuItem::OpenUrl(None)];
        if !url.to_ascii_lowercase().starts_with("mailto:") {
            items.extend(self.url_open_browser_ids().into_iter().take(crate::url_open::MAX_BROWSERS).map(|b| LinkMenuItem::OpenUrl(Some(b))));
        }
        if super::open_path::open_with::offered_for_url(&self.url_open.target) {
            items.push(LinkMenuItem::UrlWith);
        }
        items.push(LinkMenuItem::Copy);
        Rows { target: LinkTarget::Url(url), note: None, items }
    }

    /// Rows for an `OSC 8` hyperlink, always validated against the real destination URI.
    fn osc8_rows(&self, source: PaneId, uri: String, text: String) -> Result<Rows, String> {
        if uri.chars().any(char::is_control) {
            return Err("URL menu: URL contains a control character".to_string());
        }
        if uri.chars().any(crate::links::is_hidden_char) {
            return Err("URL menu: URL contains invisible or direction-changing characters".to_string());
        }
        let spoofed = !crate::links::osc8_text_matches_uri(&text, &uri);
        let mut rows = match crate::url_open::validate_open_url(&uri) {
            Ok(valid) => self.url_rows(source, valid),
            Err(why) => {
                let reason = if why.starts_with("only http") {
                    "Unsupported scheme: copy only".to_string()
                } else {
                    format!("{why}: copy only")
                };
                Rows { target: LinkTarget::Url(uri), note: Some(reason), items: vec![LinkMenuItem::Copy] }
            }
        };
        if spoofed {
            rows.note = Some(match rows.note.take() {
                Some(n) => format!("{n} (text differs from URI)"),
                None => "Link text differs from URI".to_string(),
            });
        }
        Ok(rows)
    }

    /// A `file://` URL gets the rows of its path; one that names no usable path can only be copied.
    fn file_url_rows(&self, source: PaneId, url: String) -> Rows {
        let host = crate::links::fileurl::local_hostname();
        let rows = crate::links::fileurl::parse_file_url(&url, &host)
            .and_then(|p| p.into_os_string().into_string().map_err(|_| "path is not valid UTF-8".to_string()))
            .and_then(|raw| self.path_rows(source, PathRef { raw, line: None, col: None }));
        rows.unwrap_or_else(|why| Rows { target: LinkTarget::Url(url), note: Some(why), items: vec![LinkMenuItem::Copy] })
    }

    /// The rows for a path. A remote pane's path is never looked up on this machine.
    fn path_rows(&self, source: PaneId, found: PathRef) -> Result<Rows, String> {
        let PathRef { raw, line, col } = found;
        if raw.is_empty() {
            return Err("Link menu: not a usable path".to_string());
        }
        refuse_control(&raw).map_err(|e| format!("Link menu: {e}"))?;
        if self.link_path_is_opaque(source) {
            // Without the write gate an API caller only copies these rows, so the note is remote-only.
            if !self.link_pane_is_remote(source) || self.api_path_blind() {
                return Ok(Rows {
                    target: LinkTarget::Path { raw, line, col },
                    note: self.link_pane_is_remote(source).then(|| "Remote pane: copy or insert only".to_string()),
                    items: vec![LinkMenuItem::Copy, LinkMenuItem::Path(OpenHow::Insert)],
                });
            }
            let items = if self.can_open_remote_pane(source) {
                vec![
                    LinkMenuItem::Path(OpenHow::Editor),
                    LinkMenuItem::Path(OpenHow::Pager),
                    LinkMenuItem::Copy,
                    LinkMenuItem::Path(OpenHow::Insert),
                ]
            } else {
                vec![LinkMenuItem::Copy, LinkMenuItem::Path(OpenHow::Insert)]
            };
            return Ok(Rows {
                target: LinkTarget::Path { raw, line, col },
                note: Some(self.remote_path_note(source)),
                items,
            });
        }
        let (full, _, class) = self.inspect_pane_path(source, &raw).map_err(|e| format!("Link menu: {e}"))?;
        let full = full.into_os_string().into_string().map_err(|_| "Link menu: path is not valid UTF-8".to_string())?;
        // The resolved name is what gets copied, and it may differ from what was asked.
        refuse_control(&full).map_err(|e| format!("Link menu: {e}"))?;
        let items = allowed_verbs(&class)
            .iter()
            .filter(|&&how| offered(how, OpenerPlatform::current(), &full, &self.url_open.target))
            .map(|&how| if how == OpenHow::Copy { LinkMenuItem::Copy } else { LinkMenuItem::Path(how) })
            .collect();
        Ok(Rows { target: LinkTarget::Path { raw: full, line, col }, note: class_note(&class), items })
    }

    /// The selection when it is a URL or a path, else the link under the copy cursor, in pane
    /// `source`.
    fn link_target_here(&self, source: PaneId) -> Option<Found> {
        let pane = self.source_pane(source)?;
        let remote = self.link_path_is_opaque(source);
        let exists = self.link_exists_rule(source, pane);
        if pane.copy_mode().has_selection() {
            let text = pane.copy_mode().extract_selected_text(&pane.vt().snapshot());
            if let Ok(url) = crate::url_open::validate_open_url(&text) {
                return Some(Found::Text(url));
            }
            let text = text.trim();
            let is_path = match remote {
                true => parse_path_token(text).is_some(),
                false => !text.is_empty() && !text.contains('\n') && exists(&split_position(text)),
            };
            if is_path {
                return Some(Found::Text(text.to_string()));
            }
        }
        let (row, col) = (pane.copy_mode().cursor_row, pane.copy_mode().cursor_col);
        Some(match pane.vt().link_span_at(row, col, &exists)?.target {
            LinkTarget::Url(url) => Found::Text(url),
            LinkTarget::Path { raw, line, col } => Found::Path(PathRef { raw, line, col }),
            LinkTarget::Osc8 { uri, text } => Found::Osc8 { uri, text },
        })
    }

    /// Runs row `idx` of the open menu and closes it.
    fn pick_link_row(&mut self, idx: Option<usize>) -> bool {
        let Some(menu) = self.close_link_menu() else { return false };
        let Some(item) = menu.items.get(idx.unwrap_or(menu.selected)) else { return false };
        match (item, &menu.target) {
            (LinkMenuItem::Copy, target) => self.copy_link(menu.pane, target),
            (LinkMenuItem::OpenUrl(_), LinkTarget::Url(url)) if self.url_open.menu_remote && crate::links::fileurl::is_file_url(url) => {
                self.link_status("Open URL: refusing to open a file:// URL from a remote pane");
            }
            (LinkMenuItem::OpenUrl(browser), LinkTarget::Url(url)) => return self.execute_open_url(Some(url), browser.as_deref()),
            (LinkMenuItem::UrlWith, target @ LinkTarget::Url(url)) => {
                let result = self.open_with(menu.pane, target.clone(), menu.anchor);
                return self.report_open_path(result, url);
            }
            // A menu opened on a remote pane stays remote, whatever the pane is now.
            (LinkMenuItem::Path(how), LinkTarget::Path { raw, line, col }) if self.url_open.menu_remote => {
                return match *how {
                    OpenHow::Insert => self.insert_remote_path(menu.pane, raw),
                    OpenHow::Editor | OpenHow::Pager => self.open_remote_path_from(menu.pane, raw, *line, *col, *how),
                    _ => false,
                };
            }
            (LinkMenuItem::App(app), target) if !self.url_open.menu_remote || matches!(target, LinkTarget::Url(_)) => {
                return self.open_with_app(target, app);
            }
            // A thin client's list for a file.
            (LinkMenuItem::OpenUrl(Some(browser)), target @ LinkTarget::Path { .. }) if !self.url_open.menu_remote => {
                return self.open_file_in_client_browser(target, browser);
            }
            // The list hangs where the menu did.
            (LinkMenuItem::Path(OpenHow::With), target @ LinkTarget::Path { raw, .. }) => {
                let result = self.open_with(menu.pane, target.clone(), menu.anchor);
                return self.report_open_path(result, raw);
            }
            (LinkMenuItem::Path(how), LinkTarget::Path { raw, line, col }) => {
                return self.open_path_from(menu.pane, raw, *line, *col, *how);
            }
            _ => {}
        }
        false
    }

    fn copy_link(&mut self, source: PaneId, target: &LinkTarget) {
        let (kind, text) = match target {
            LinkTarget::Url(url) | LinkTarget::Osc8 { uri: url, .. } => ("URL", url),
            LinkTarget::Path { raw, .. } => ("path", raw),
        };
        // The pane the link was seen in; the active one when that is gone or is the quick terminal.
        let pane = match self.panes().contains_key(&source) {
            true => self.pane_mut(source).expect("checked"),
            false => self.active_pane_mut(),
        };
        pane.record_yank(text);
        pane.set_status_message(Some(format!("Copied {kind}: {text}")));
        self.sync_clipboard_records();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_and_reveal_are_left_out_where_the_opener_would_misread_the_name() {
        let client = |local_files| UrlOpenTarget::Client { browsers: Vec::new(), can_open: true, local_files };
        for how in [OpenHow::App, OpenHow::Reveal] {
            for bad in ["C:/w/x.exe,a.txt", "C:/w/a=b.txt"] {
                assert!(!offered(how, OpenerPlatform::Windows, bad, &UrlOpenTarget::Local), "{bad}");
                assert!(offered(how, OpenerPlatform::Linux, bad, &UrlOpenTarget::Local), "{bad}");
                assert!(offered(how, OpenerPlatform::Windows, bad, &client(true)), "{bad}");
            }
            assert!(!offered(how, OpenerPlatform::Linux, "/w/a", &client(false)));
        }
        assert!(offered(OpenHow::Editor, OpenerPlatform::Windows, "C:/w/a,b", &UrlOpenTarget::Local));
    }
}
