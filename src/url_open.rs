//! Opening clicked URLs in a browser (`URL-01`): validation, installed-browser detection and the
//! argv for each platform. Nothing here goes through a shell: every opener gets the URL as one
//! argv element, and a browser is only ever launched from this process's own detection table (a
//! browser *id* from a host or an API caller selects a row; it is never run as a program name).
//!
//! Detection is deliberately simple: well-known executables on `PATH` (Linux and other Unix),
//! well-known `.app` bundles (macOS), well-known install paths (Windows). The system default
//! opener ([`crate::ext_browser::opener_command`]) is always available as the first choice.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::ext_browser::{opener_command, spawn_detached, OpenerPlatform, MAX_EXTERNAL_URL_BYTES};

/// Schemes a click may open.
const OPEN_SCHEMES: [&str; 4] = ["http://", "https://", "file://", "mailto:"];

/// Most browsers reported or listed (bounds the thin-client `ClientInfo` field too).
pub const MAX_BROWSERS: usize = 16;
/// Longest browser id accepted from a peer.
pub const MAX_BROWSER_ID_BYTES: usize = 32;

/// Validates `input` for opening and returns the exact URL to open.
///
/// Accepts `http`, `https`, `file` and `mailto` URLs with a non-empty remainder. Refuses
/// whitespace, control, invisible or direction-changing characters, `"`, a leading `-` (option injection) and over-long input.
pub fn validate_open_url(input: &str) -> Result<String, String> {
    if input.chars().any(char::is_control) {
        return Err("URL contains a control character".to_string());
    }
    let url = input.trim();
    if url.is_empty() {
        return Err("empty URL".to_string());
    }
    if url.len() > MAX_EXTERNAL_URL_BYTES {
        return Err(format!("URL longer than {MAX_EXTERNAL_URL_BYTES} bytes"));
    }
    if url.starts_with('-') {
        return Err("URL must not start with '-'".to_string());
    }
    if url.chars().any(crate::links::is_hidden_char) {
        return Err("URL contains invisible or direction-changing characters".to_string());
    }
    if url.chars().any(|c| c.is_control() || c.is_whitespace() || c == '"') {
        return Err("URL contains a control character, space or quote".to_string());
    }
    let lower = url.to_ascii_lowercase();
    match OPEN_SCHEMES.iter().find_map(|p| lower.strip_prefix(p)) {
        Some(rest) if !rest.is_empty() => Ok(url.to_string()),
        Some(_) => Err("URL has no host or path".to_string()),
        None => Err("only http, https, file and mailto URLs can be opened".to_string()),
    }
}

/// `true` when `id` is a well-formed browser id (`[a-z0-9-]`, bounded).
pub fn is_valid_browser_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= MAX_BROWSER_ID_BYTES && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// How a detected browser is started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BrowserLaunch {
    /// Run this executable with the URL as its only argument.
    Program(PathBuf),
    /// macOS: `open -a <App> <url>`.
    MacApp(String),
}

/// An installed browser.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Browser {
    /// Stable short id (`firefox`, `chrome`, ...), used by `:open-url <id>` and the thin client.
    pub id: &'static str,
    pub label: &'static str,
    pub launch: BrowserLaunch,
}

/// `(id, label, executables tried in order)` for Linux and other Unix.
const UNIX_BROWSERS: &[(&str, &str, &[&str])] = &[
    ("firefox", "Firefox", &["firefox", "firefox-esr"]),
    ("chrome", "Google Chrome", &["google-chrome", "google-chrome-stable"]),
    ("chromium", "Chromium", &["chromium", "chromium-browser"]),
    ("brave", "Brave", &["brave-browser", "brave"]),
    ("edge", "Microsoft Edge", &["microsoft-edge", "microsoft-edge-stable"]),
    ("vivaldi", "Vivaldi", &["vivaldi", "vivaldi-stable"]),
    ("opera", "Opera", &["opera"]),
    ("librewolf", "LibreWolf", &["librewolf"]),
    ("epiphany", "GNOME Web", &["epiphany", "epiphany-browser"]),
    ("konqueror", "Konqueror", &["konqueror"]),
    ("qutebrowser", "qutebrowser", &["qutebrowser"]),
];

/// `(id, label, application bundle name)` for macOS.
const MAC_BROWSERS: &[(&str, &str, &str)] = &[
    ("safari", "Safari", "Safari"),
    ("firefox", "Firefox", "Firefox"),
    ("chrome", "Google Chrome", "Google Chrome"),
    ("chromium", "Chromium", "Chromium"),
    ("brave", "Brave", "Brave Browser"),
    ("edge", "Microsoft Edge", "Microsoft Edge"),
    ("arc", "Arc", "Arc"),
    ("vivaldi", "Vivaldi", "Vivaldi"),
    ("opera", "Opera", "Opera"),
    ("orion", "Orion", "Orion"),
];

/// `(id, label, path below an install root)` for Windows.
const WINDOWS_BROWSERS: &[(&str, &str, &str)] = &[
    ("edge", "Microsoft Edge", r"Microsoft\Edge\Application\msedge.exe"),
    ("firefox", "Firefox", r"Mozilla Firefox\firefox.exe"),
    ("chrome", "Google Chrome", r"Google\Chrome\Application\chrome.exe"),
    ("brave", "Brave", r"BraveSoftware\Brave-Browser\Application\brave.exe"),
    ("vivaldi", "Vivaldi", r"Vivaldi\Application\vivaldi.exe"),
    ("opera", "Opera", r"Opera\opera.exe"),
];

/// Filesystem and environment queries used by detection (a seam: tests pass a fake).
pub trait BrowserProbe {
    fn env(&self, key: &str) -> Option<String>;
    fn is_file(&self, path: &Path) -> bool;
}

/// The real filesystem and environment.
pub struct SystemProbe;

impl BrowserProbe for SystemProbe {
    fn env(&self, key: &str) -> Option<String> {
        std::env::var(key).ok().filter(|v| !v.is_empty())
    }
    fn is_file(&self, path: &Path) -> bool {
        crate::fs_guard::metadata(path)
            .ready()
            .is_some_and(|m| m.is_file() || (m.is_dir() && path.extension().is_some_and(|e| e == "app")))
    }
}

fn which(probe: &dyn BrowserProbe, name: &str) -> Option<PathBuf> {
    let path = probe.env("PATH")?;
    std::env::split_paths(&path).map(|d| d.join(name)).find(|p| p.is_absolute() && probe.is_file(p))
}

/// Installed browsers on `platform`, in table order (pure given `probe`).
pub fn detect_browsers_with(platform: OpenerPlatform, probe: &dyn BrowserProbe) -> Vec<Browser> {
    let mut out = Vec::new();
    match platform {
        OpenerPlatform::Linux => {
            for &(id, label, names) in UNIX_BROWSERS {
                if let Some(p) = names.iter().find_map(|n| which(probe, n)) {
                    out.push(Browser { id, label, launch: BrowserLaunch::Program(p) });
                }
            }
        }
        OpenerPlatform::MacOs => {
            let home = probe.env("HOME").map(|h| PathBuf::from(h).join("Applications"));
            let roots: Vec<PathBuf> = [Some(PathBuf::from("/Applications")), home].into_iter().flatten().collect();
            for &(id, label, app) in MAC_BROWSERS {
                if roots.iter().any(|r| probe.is_file(&r.join(format!("{app}.app")))) {
                    out.push(Browser { id, label, launch: BrowserLaunch::MacApp(app.to_string()) });
                }
            }
        }
        OpenerPlatform::Windows => {
            let mut roots: Vec<PathBuf> = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
                .iter()
                .filter_map(|k| probe.env(k).map(PathBuf::from))
                .collect();
            if let Some(local) = probe.env("LOCALAPPDATA") {
                roots.push(PathBuf::from(local).join("Programs"));
            }
            for &(id, label, rel) in WINDOWS_BROWSERS {
                if let Some(p) = roots.iter().map(|r| r.join(rel)).find(|p| probe.is_file(p)) {
                    out.push(Browser { id, label, launch: BrowserLaunch::Program(p) });
                }
            }
        }
    }
    out.truncate(MAX_BROWSERS);
    out
}

/// Browsers installed on this machine (detected once per process).
pub fn installed_browsers() -> &'static [Browser] {
    static CACHE: OnceLock<Vec<Browser>> = OnceLock::new();
    CACHE.get_or_init(|| detect_browsers_with(OpenerPlatform::current(), &SystemProbe))
}

/// `(id, label)` of each installed browser, for menus and the thin-client `ClientInfo`.
pub fn installed_browser_ids() -> Vec<String> {
    installed_browsers().iter().map(|b| b.id.to_string()).collect()
}

/// Display label for browser `id` (the id itself when unknown here, e.g. a thin client's browser).
pub fn browser_label(id: &str) -> String {
    let known = UNIX_BROWSERS.iter().map(|b| (b.0, b.1)).chain(MAC_BROWSERS.iter().map(|b| (b.0, b.1)));
    known.chain(WINDOWS_BROWSERS.iter().map(|b| (b.0, b.1))).find(|(i, _)| *i == id).map_or_else(|| id.to_string(), |(_, l)| l.to_string())
}

/// Program and argv that open `url` with `browser` (`None` = the system default). Pure.
pub fn open_command(platform: OpenerPlatform, browser: Option<&Browser>, url: &str) -> (String, Vec<String>) {
    match browser.map(|b| &b.launch) {
        None => {
            let (p, a) = opener_command(platform, url);
            (p.to_string(), a)
        }
        Some(BrowserLaunch::Program(p)) => (p.to_string_lossy().into_owned(), vec![url.to_string()]),
        Some(BrowserLaunch::MacApp(app)) => ("open".to_string(), vec!["-a".to_string(), app.clone(), url.to_string()]),
    }
}

/// Validates `url` and opens it with installed browser `browser` (id), or the system default.
/// Returns a short description of what was launched. `BILTERM_NO_BROWSER` disables launching.
/// A `file://` URL must pass [`crate::links::fileurl::gate_file_url`].
pub fn open_url(url: &str, browser: Option<&str>) -> Result<String, String> {
    let url = crate::links::fileurl::gate_if_file(&validate_open_url(url)?)?;
    let chosen = match browser {
        None => None,
        Some(id) => Some(installed_browsers().iter().find(|b| b.id == id).ok_or_else(|| format!("browser '{id}' is not installed"))?),
    };
    let (program, args) = open_command(OpenerPlatform::current(), chosen, &url);
    spawn_detached(&program, &args).map_err(|e| format!("could not launch {program}: {e}"))?;
    Ok(match chosen {
        Some(b) => format!("opened {url} in {}", b.label),
        None => format!("opened {url} in the default browser"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};

    struct Fake {
        env: BTreeMap<&'static str, &'static str>,
        files: BTreeSet<PathBuf>,
    }

    impl BrowserProbe for Fake {
        fn env(&self, key: &str) -> Option<String> {
            self.env.get(key).map(|s| s.to_string())
        }
        fn is_file(&self, path: &Path) -> bool {
            self.files.contains(path)
        }
    }

    #[test]
    fn validates_schemes_and_refuses_injection() {
        for ok in ["https://a.b/c?x=1&y=2", "http://h", "file:///tmp/x", "mailto:me@x.org", "HTTPS://A.B"] {
            assert!(validate_open_url(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "-https://a.b",
            "javascript:alert(1)",
            "data:text/html,x",
            "ftp://a.b",
            "https://",
            "mailto:",
            "https://a.b/\x1b]52",
            "https://a b",
            "https://a.b/\"x",
            "https://a.b/\u{85}",
        ] {
            assert!(validate_open_url(bad).is_err(), "{bad:?}");
        }
        assert!(validate_open_url(&format!("https://{}", "a".repeat(MAX_EXTERNAL_URL_BYTES))).is_err());
    }

    #[test]
    fn browser_ids_are_bounded_tokens() {
        assert!(is_valid_browser_id("firefox"));
        assert!(is_valid_browser_id("edge-2"));
        for bad in ["", "Firefox", "/usr/bin/x", "a b", "x;rm", &"a".repeat(33)] {
            assert!(!is_valid_browser_id(bad), "{bad}");
        }
    }

    #[test]
    fn detects_linux_browsers_on_path_only() {
        let probe = Fake {
            env: BTreeMap::from([("PATH", "/usr/bin:/snap/bin:relative")]),
            files: BTreeSet::from([PathBuf::from("/usr/bin/firefox"), PathBuf::from("/snap/bin/chromium"), PathBuf::from("relative/brave")]),
        };
        let found = detect_browsers_with(OpenerPlatform::Linux, &probe);
        let ids: Vec<_> = found.iter().map(|b| b.id).collect();
        assert_eq!(ids, ["firefox", "chromium"], "relative PATH entries are ignored");
        assert_eq!(found[0].launch, BrowserLaunch::Program(PathBuf::from("/usr/bin/firefox")));
    }

    #[test]
    fn detects_mac_apps_and_windows_paths() {
        let mac = Fake {
            env: BTreeMap::from([("HOME", "/Users/u")]),
            files: BTreeSet::from([PathBuf::from("/Applications/Safari.app"), PathBuf::from("/Users/u/Applications/Firefox.app")]),
        };
        let ids: Vec<_> = detect_browsers_with(OpenerPlatform::MacOs, &mac).iter().map(|b| b.id).collect();
        assert_eq!(ids, ["safari", "firefox"]);

        let win = Fake {
            env: BTreeMap::from([("ProgramFiles", r"C:\PF"), ("LOCALAPPDATA", r"C:\L")]),
            files: BTreeSet::from([PathBuf::from(r"C:\PF").join(r"Microsoft\Edge\Application\msedge.exe"), PathBuf::from(r"C:\L").join("Programs").join(r"Opera\opera.exe")]),
        };
        let ids: Vec<_> = detect_browsers_with(OpenerPlatform::Windows, &win).iter().map(|b| b.id).collect();
        assert_eq!(ids, ["edge", "opera"]);
    }

    #[test]
    fn open_command_passes_url_as_one_argv_element() {
        let url = "https://a.b/c?x=1&y=$(id)";
        let (p, a) = open_command(OpenerPlatform::Linux, None, url);
        assert_eq!((p.as_str(), a.as_slice()), ("xdg-open", [url.to_string()].as_slice()));
        let ff = Browser { id: "firefox", label: "Firefox", launch: BrowserLaunch::Program(PathBuf::from("/usr/bin/firefox")) };
        assert_eq!(open_command(OpenerPlatform::Linux, Some(&ff), url), ("/usr/bin/firefox".to_string(), vec![url.to_string()]));
        let safari = Browser { id: "safari", label: "Safari", launch: BrowserLaunch::MacApp("Safari".into()) };
        assert_eq!(
            open_command(OpenerPlatform::MacOs, Some(&safari), url),
            ("open".to_string(), vec!["-a".to_string(), "Safari".to_string(), url.to_string()])
        );
        let (p, a) = open_command(OpenerPlatform::Windows, None, url);
        assert_eq!(p, "rundll32");
        assert_eq!(a.last().map(String::as_str), Some(url));
    }

    #[test]
    fn labels_known_ids() {
        assert_eq!(browser_label("chrome"), "Google Chrome");
        assert_eq!(browser_label("mystery"), "mystery");
    }
}
