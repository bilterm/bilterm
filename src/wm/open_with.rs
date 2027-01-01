//! "Open with…" on a file or a URL (`:open-path <path> with`, the link menu row).
//!
//! On Linux the link menu turns into a list of the applications that open the target; macOS and
//! Windows show their own chooser. A thin client on this machine is offered its browsers. The file
//! is classified again at every step, so a launchable file never gets this far.

use super::program_lookup::find_program;
use super::{Opened, checked, shown};
use crate::ext_browser::OpenerPlatform;
use crate::links::apps::{self, DesktopApp};
use crate::links::{LinkTarget, OpenHow};
use crate::pane::PaneId;
use crate::wm::WindowManager;
use crate::wm::link_menu::{LinkMenuItem, LinkMenuState};
use crate::wm::url_open::{UrlOpenRequest, UrlOpenTarget};
use std::path::{Path, PathBuf};

/// The name the Windows chooser goes by for a [`crate::wm::url_open::PathLauncher`].
pub(crate) const WINDOWS_CHOOSER: &str = "SHOpenWithDialog";

/// Asks for an application, then hands it the target, which is quoted for the inner shell.
const MAC_CHOOSER: [&str; 4] = [
    "on run argv",
    "set chosen to choose application with prompt \"Open with\" as alias",
    "do shell script \"/usr/bin/open -a \" & quoted form of POSIX path of chosen & \" \" & quoted form of item 1 of argv",
    "end run",
];

/// The system chooser for `target` (`None`: this platform has none that suits it).
fn chooser_command(platform: OpenerPlatform, target: &str, is_url: bool) -> Option<(String, Vec<String>)> {
    match platform {
        OpenerPlatform::Linux => None,
        OpenerPlatform::MacOs => {
            let script = MAC_CHOOSER.iter().flat_map(|line| ["-e".to_string(), (*line).to_string()]);
            Some(("/usr/bin/osascript".to_string(), script.chain([target.to_string()]).collect()))
        }
        // The Windows dialog takes files only.
        OpenerPlatform::Windows => (!is_url).then(|| (WINDOWS_CHOOSER.to_string(), vec![target.to_string()])),
    }
}

/// Whether "Open with…" has something to show for a URL. A client is already offered its browsers.
pub(crate) fn offered_for_url(target: &UrlOpenTarget) -> bool {
    *target == UrlOpenTarget::Local && OpenerPlatform::current() != OpenerPlatform::Windows
}

fn no_browser() -> Result<(), String> {
    match std::env::var_os("BILTERM_NO_BROWSER") {
        Some(_) => Err("BILTERM_NO_BROWSER is set".to_string()),
        None => Ok(()),
    }
}

/// The text of `target` as an application gets it. A file is classified again.
fn checked_target(target: &LinkTarget) -> Result<String, String> {
    match target {
        LinkTarget::Url(url) | LinkTarget::Osc8 { uri: url, .. } => crate::url_open::validate_open_url(url),
        LinkTarget::Path { raw, .. } => {
            checked(Path::new(raw), OpenHow::With)?.into_os_string().into_string().map_err(|_| "path is not valid UTF-8".to_string())
        }
    }
}

impl WindowManager {
    /// Replaces the directories applications are looked up in (tests).
    pub fn set_app_dirs(&mut self, dirs: Option<Vec<PathBuf>>) {
        self.url_open.app_dirs = dirs;
    }

    /// Lets the user choose what opens `target`, seen in local pane `source`. `anchor` is where a
    /// list hangs from.
    pub(crate) fn open_with(&mut self, source: PaneId, target: LinkTarget, anchor: Option<(u16, u16)>) -> Result<Opened, String> {
        no_browser()?;
        let text = checked_target(&target)?;
        let is_url = matches!(target, LinkTarget::Url(_) | LinkTarget::Osc8 { .. });
        let items: Vec<LinkMenuItem> = match &self.url_open.target {
            UrlOpenTarget::Client { local_files: false, .. } if !is_url => return Err("only a local client may open files".to_string()),
            UrlOpenTarget::Client { browsers, .. } => browsers.iter().map(|b| LinkMenuItem::OpenUrl(Some(b.clone()))).collect(),
            UrlOpenTarget::Local => {
                if let Some((program, args)) = chooser_command(OpenerPlatform::current(), &text, is_url) {
                    return self.launch_outside(&program, &args, format!("choose an application for {}", shown(&text)), &text);
                }
                self.apps_that_open(&target, &text)?.into_iter().map(LinkMenuItem::App).collect()
            }
        };
        if items.is_empty() {
            return Err(format!("no installed application says it opens {}", shown(&text)));
        }
        let header = format!("Open with: {}", shown(&text));
        self.close_link_menu();
        self.url_open.menu_remote = false;
        self.url_open.menu = Some(LinkMenuState { target, header, note: None, pane: source, anchor, items, selected: 0 });
        Ok(Opened::new(format!("choose an application for {}", shown(&text)), &text))
    }

    fn apps_that_open(&self, target: &LinkTarget, text: &str) -> Result<Vec<DesktopApp>, String> {
        let dirs = self.url_open.app_dirs.clone().unwrap_or_else(|| apps::data_dirs(|k| std::env::var(k).ok()));
        let (types, is_url) = match target {
            LinkTarget::Url(url) | LinkTarget::Osc8 { uri: url, .. } => (apps::url_types(url), true),
            LinkTarget::Path { .. } => {
                let (path, meta) = crate::links::safety::inspect(Path::new(text)).map_err(|e| format!("cannot inspect {}: {e}", shown(text)))?;
                let class = crate::links::safety::classify(&path, &meta, OpenerPlatform::current());
                (apps::file_types(&path, class == crate::links::safety::FileClass::Text, &dirs), false)
            }
        };
        let path = std::env::var_os("PATH");
        Ok(apps::apps_for(&types, is_url, &dirs, |p| find_program(p, path.as_deref()).is_ok_and(|p| p.is_file())))
    }

    /// Opens `target` with the application picked from the list. Never quits.
    pub(crate) fn open_with_app(&mut self, target: &LinkTarget, app: &DesktopApp) -> bool {
        let result = self.run_app(target, app);
        self.report_open_path(result, target_str(target))
    }

    fn run_app(&mut self, target: &LinkTarget, app: &DesktopApp) -> Result<Opened, String> {
        no_browser()?;
        if self.url_open.target != UrlOpenTarget::Local {
            return Err("this list was made for another screen, open the menu again".to_string());
        }
        let text = checked_target(target)?;
        let program = find_program(app.program(), std::env::var_os("PATH").as_deref())?;
        let program = program.to_str().ok_or("program path is not valid UTF-8")?;
        self.launch_outside(program, &app.args(&text), format!("opened {} with {}", shown(&text), shown(&app.name)), &text)
    }

    /// Sends the file `target` to `browser` on the thin client. Never quits.
    pub(crate) fn open_file_in_client_browser(&mut self, target: &LinkTarget, browser: &str) -> bool {
        let result = self.run_client_browser(target, browser);
        self.report_open_path(result, target_str(target))
    }

    fn run_client_browser(&mut self, target: &LinkTarget, browser: &str) -> Result<Opened, String> {
        no_browser()?;
        if !matches!(self.url_open.target, UrlOpenTarget::Client { local_files: true, .. }) {
            return Err("only a local client may open files".to_string());
        }
        let text = checked_target(target)?;
        let url = crate::links::fileurl::gate_file_url(&crate::links::fileurl::file_url_for(Path::new(&text)))?;
        let message = self.dispatch_url_open(UrlOpenRequest { url, browser: Some(browser.to_string()) })?;
        Ok(Opened::new(message, &text))
    }

    /// Starts `program` on this machine, or tells the test launcher, or only says so when headless.
    pub(super) fn launch_outside(&mut self, program: &str, args: &[String], done: String, path: &str) -> Result<Opened, String> {
        if let Some(launch) = self.url_open.launcher.as_mut() {
            launch(program, args)?;
        } else if self.is_headless() {
            return Ok(Opened::new(format!("would have {done} (headless)"), path));
        } else if program == WINDOWS_CHOOSER {
            show_windows_chooser(args.first().map_or("", String::as_str))?;
        } else {
            crate::ext_browser::spawn_detached(program, args).map_err(|e| format!("could not launch {program}: {e}"))?;
        }
        Ok(Opened::new(done, path))
    }
}

fn target_str(target: &LinkTarget) -> &str {
    match target {
        LinkTarget::Url(text) | LinkTarget::Path { raw: text, .. } | LinkTarget::Osc8 { uri: text, .. } => text,
    }
}

/// Shows the Windows "How do you want to open this file?" dialog. It blocks until it is answered,
/// so it gets its own thread.
#[cfg(windows)]
fn show_windows_chooser(path: &str) -> Result<(), String> {
    use std::ffi::c_void;
    #[repr(C)]
    struct OpenAsInfo {
        file: *const u16,
        class: *const u16,
        flags: u32,
    }
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHOpenWithDialog(parent: *mut c_void, info: *const OpenAsInfo) -> i32;
    }
    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoInitializeEx(reserved: *mut c_void, model: u32) -> i32;
        fn CoUninitialize();
    }
    const COINIT_APARTMENTTHREADED: u32 = 0x2;
    const OAIF_ALLOW_REGISTRATION: u32 = 0x1;
    const OAIF_EXEC: u32 = 0x4;
    let wide: Vec<u16> = path.replace('/', "\\").encode_utf16().chain([0]).collect();
    let run = move || {
        let info = OpenAsInfo { file: wide.as_ptr(), class: std::ptr::null(), flags: OAIF_ALLOW_REGISTRATION | OAIF_EXEC };
        // SAFETY: `info` and the NUL-terminated `wide` it points to live until the calls return,
        // and COM is released only when this thread initialised it.
        unsafe {
            let com = CoInitializeEx(std::ptr::null_mut(), COINIT_APARTMENTTHREADED);
            let _ = SHOpenWithDialog(std::ptr::null_mut(), &info);
            if com >= 0 {
                CoUninitialize();
            }
        }
    };
    std::thread::Builder::new().name("open-with".to_string()).spawn(run).map(|_| ()).map_err(|e| format!("could not show the chooser: {e}"))
}

#[cfg(not(windows))]
fn show_windows_chooser(_path: &str) -> Result<(), String> {
    Err("the Windows chooser is not available here".to_string())
}

#[cfg(test)]
#[path = "open_with_tests.rs"]
mod tests;
