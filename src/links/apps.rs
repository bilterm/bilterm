//! Applications for "Open with" on Linux: which installed programs say they open a file or a URL.
//!
//! Reads the freedesktop files every file manager reads: `applications/**/*.desktop` for the
//! programs and `mime/globs2` for a file's type. `Exec` is split into an argv here and is never
//! given to a shell. Reads the file system, so never call it while rendering.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Most applications offered for one target.
pub const MAX_APPS: usize = 15;
/// Most `.desktop` files looked at.
const MAX_ENTRIES: usize = 4000;
/// Largest `.desktop` file read, and largest `globs2`.
const MAX_ENTRY_BYTES: u64 = 256 * 1024;
const MAX_GLOBS_BYTES: u64 = 4 * 1024 * 1024;
/// Depth of `applications/` sub-directories (`kde4/x.desktop` is the entry `kde4-x`).
const MAX_DEPTH: usize = 4;

/// An installed application that can be given a file or a URL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopApp {
    /// The desktop file id, without `.desktop`.
    pub id: String,
    pub name: String,
    /// `Exec` split into words; field codes (`%f`, `%u`) are still in place.
    exec: Vec<String>,
    mime: Vec<String>,
}

impl DesktopApp {
    /// The program to start.
    pub fn program(&self) -> &str {
        &self.exec[0]
    }

    fn has_code(&self, codes: &[&str]) -> bool {
        self.exec[1..].iter().any(|word| codes.iter().any(|c| word.contains(c)))
    }

    fn takes(&self, is_url: bool) -> bool {
        self.has_code(&["%u", "%U"]) || !is_url && self.has_code(&["%f", "%F"])
    }

    /// The arguments that open `target`, an absolute path or a URL. It fills exactly one word, so
    /// nothing in it can become another argument.
    pub fn args(&self, target: &str) -> Vec<String> {
        self.exec[1..].iter().filter_map(|word| expand(word, &self.name, target)).collect()
    }
}

/// `word` with its field codes filled in (`None` when nothing but a dropped code was in it).
fn expand(word: &str, name: &str, target: &str) -> Option<String> {
    let mut out = String::new();
    let mut dropped = false;
    let mut chars = word.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('%') => out.push('%'),
            Some('f' | 'F' | 'u' | 'U') => out.push_str(target),
            Some('c') => out.push_str(name),
            _ => dropped = true,
        }
    }
    (!dropped || !out.is_empty()).then_some(out)
}

/// The XDG data directories, most important first. `get` reads the environment.
pub fn data_dirs(get: impl Fn(&str) -> Option<String>) -> Vec<PathBuf> {
    let set = |key: &str| get(key).filter(|v| !v.is_empty());
    let home = set("XDG_DATA_HOME").map(PathBuf::from).or_else(|| set("HOME").map(|h| Path::new(&h).join(".local/share")));
    let system = set("XDG_DATA_DIRS").unwrap_or_else(|| "/usr/local/share:/usr/share".to_string());
    home.into_iter().chain(system.split(':').map(PathBuf::from)).filter(|d| d.is_absolute()).collect()
}

/// Undoes the escapes of a desktop file string (`\s`, `\n`, `\t`, `\r`, `\\`).
fn unescape(value: &str) -> String {
    let mut out = String::new();
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        match (c, c == '\\') {
            (_, true) => match chars.next() {
                Some('s') => out.push(' '),
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some('\\') => out.push('\\'),
                Some(other) => out.extend(['\\', other]),
                None => out.push('\\'),
            },
            (c, false) => out.push(c),
        }
    }
    out
}

/// Splits an `Exec` value into words. Only double quotes group, and inside them a backslash
/// escapes the next character. `None` for an open quote or an empty command.
fn split_exec(value: &str) -> Option<Vec<String>> {
    let (mut words, mut word, mut quoted, mut started) = (Vec::new(), String::new(), false, false);
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => (quoted, started) = (!quoted, true),
            '\\' if quoted => word.push(chars.next()?),
            c if c.is_whitespace() && !quoted => {
                if std::mem::take(&mut started) {
                    words.push(std::mem::take(&mut word));
                }
            }
            c => {
                word.push(c);
                started = true;
            }
        }
    }
    if quoted {
        return None;
    }
    if started {
        words.push(word);
    }
    words.first().is_some_and(|w| !w.is_empty() && !w.contains(['%', '='])).then_some(words)
}

/// The application `text` describes; `None` when it is hidden, runs in a terminal or takes no file.
fn parse_entry(id: &str, text: &str) -> Option<DesktopApp> {
    let mut lines = text.lines().map(str::trim).skip_while(|l| *l != "[Desktop Entry]");
    lines.next()?;
    let (mut name, mut exec, mut mime, mut is_app) = (None, None, Vec::new(), false);
    for line in lines.take_while(|l| !l.starts_with('[')) {
        let Some((key, value)) = line.split_once('=') else { continue };
        let value = value.trim();
        match key.trim() {
            "Type" => is_app = value == "Application",
            "Name" => name = Some(unescape(value)),
            "Exec" => exec = split_exec(&unescape(value)),
            "MimeType" => mime = value.split(';').map(|m| m.trim().to_ascii_lowercase()).filter(|m| !m.is_empty()).collect(),
            "Hidden" | "NoDisplay" | "Terminal" if value == "true" => return None,
            _ => {}
        }
    }
    let app = DesktopApp { id: id.to_string(), name: name.filter(|n| !n.is_empty())?, exec: exec?, mime };
    (is_app && app.takes(false)).then_some(app)
}

fn read_capped(path: &Path, cap: u64) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    (meta.is_file() && meta.len() <= cap).then(|| std::fs::read(path).ok()).flatten().map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// Every `.desktop` file below `dir`, as `(id, path)`.
fn entry_files(dir: &Path, prefix: &str, depth: usize, out: &mut Vec<(String, PathBuf)>) {
    let Ok(read) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = read.flatten().take(MAX_ENTRIES).collect();
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let Ok(name) = entry.file_name().into_string() else { continue };
        if out.len() >= MAX_ENTRIES {
            return;
        }
        if let Some(stem) = name.strip_suffix(".desktop") {
            out.push((format!("{prefix}{stem}"), entry.path()));
        } else if depth < MAX_DEPTH && entry.file_type().is_ok_and(|t| t.is_dir()) {
            entry_files(&entry.path(), &format!("{prefix}{name}-"), depth + 1, out);
        }
    }
}

/// The type of a file called `name`, from the `globs2` tables in `dirs`.
fn mime_by_name(name: &str, dirs: &[PathBuf]) -> Option<String> {
    let lower = name.to_ascii_lowercase();
    let mut best: Option<((u32, usize), String)> = None;
    for text in dirs.iter().filter_map(|d| read_capped(&d.join("mime/globs2"), MAX_GLOBS_BYTES)) {
        for line in text.lines().filter(|l| !l.starts_with('#')) {
            let mut fields = line.split(':');
            let (Some(weight), Some(mime), Some(glob)) = (fields.next(), fields.next(), fields.next()) else { continue };
            let name = if fields.next().is_some_and(|f| f.split(',').any(|f| f == "cs")) { name } else { &lower };
            let hit = match glob.strip_prefix('*') {
                Some(tail) => !tail.contains(['*', '?', '[']) && name.ends_with(tail),
                None => name == glob,
            };
            let rank = (weight.parse().unwrap_or(0), glob.len());
            if hit && best.as_ref().is_none_or(|(r, _)| rank > *r) {
                best = Some((rank, mime.to_ascii_lowercase()));
            }
        }
    }
    best.map(|(_, mime)| mime)
}

/// The types an application may name to be offered for a file, best match first. A text file of
/// any type can be opened by a program for plain text.
pub fn file_types(path: &Path, is_text: bool, dirs: &[PathBuf]) -> Vec<String> {
    let mut types: Vec<String> = path.file_name().and_then(|n| n.to_str()).and_then(|n| mime_by_name(n, dirs)).into_iter().collect();
    if is_text && types.first().is_none_or(|t| t != "text/plain") {
        types.push("text/plain".to_string());
    }
    types
}

/// The type a program names when it opens URLs like `url`.
pub fn url_types(url: &str) -> Vec<String> {
    url.split_once(':').map(|(scheme, _)| format!("x-scheme-handler/{}", scheme.to_ascii_lowercase())).into_iter().collect()
}

/// The applications in `dirs` that open one of `types`: in the order of `types`, then by name.
/// An entry hides every later one with its id. `installed` says whether a program exists.
pub fn apps_for(types: &[String], is_url: bool, dirs: &[PathBuf], installed: impl Fn(&str) -> bool) -> Vec<DesktopApp> {
    let mut seen = HashSet::new();
    let mut found: Vec<(usize, DesktopApp)> = Vec::new();
    for dir in dirs {
        let mut files = Vec::new();
        entry_files(&dir.join("applications"), "", 0, &mut files);
        for (id, path) in files {
            if !seen.insert(id.clone()) {
                continue;
            }
            let Some(app) = read_capped(&path, MAX_ENTRY_BYTES).and_then(|text| parse_entry(&id, &text)) else { continue };
            let Some(rank) = types.iter().position(|t| app.mime.contains(t)) else { continue };
            if app.takes(is_url) && installed(app.program()) {
                found.push((rank, app));
            }
        }
    }
    found.sort_by_cached_key(|(rank, app)| (*rank, app.name.to_lowercase(), app.id.clone()));
    found.into_iter().map(|(_, app)| app).take(MAX_APPS).collect()
}

#[cfg(test)]
#[path = "apps_tests.rs"]
mod tests;
