//! Decides whether a file may reach the system opener. [`classify`] is pure;
//! only [`inspect`] touches the file system.

use std::path::{Path, PathBuf};

use crate::ext_browser::OpenerPlatform;

/// Bytes read from a file to tell text from binary.
pub const SNIFF_BYTES: usize = 8 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Dir,
    /// Device, fifo, socket or anything else that is not plain data.
    Special,
}

/// What [`classify`] needs to know about a file, from [`inspect`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileMeta {
    pub kind: EntryKind,
    pub unix_mode: Option<u32>,
    /// The first [`SNIFF_BYTES`] of a regular file.
    pub head: Vec<u8>,
}

/// Why a file is launchable; `Display` is the text a refusal shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LaunchRule {
    ExecBit,
    Extension(&'static str),
    /// Listed in the user's `PATHEXT`, not in the built-in table.
    PathExt(String),
    MacBundle(&'static str),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileClass {
    Dir,
    Text,
    Binary,
    /// Never given to the system opener; `text` files may still be edited.
    Launchable {
        rule: LaunchRule,
        text: bool,
    },
    Special,
}

impl std::fmt::Display for LaunchRule {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ExecBit => write!(f, "executable bit"),
            Self::Extension(ext) => write!(f, "extension .{ext}"),
            Self::PathExt(ext) => write!(f, "extension .{ext} (PATHEXT)"),
            Self::MacBundle(ext) => write!(f, "application bundle .{ext}"),
        }
    }
}

/// Extensions some platform runs on open. Applied on every platform: a file may
/// be synced or mounted elsewhere, and refusing one too many costs little.
const LAUNCHABLE_EXTENSIONS: &[&str] = &[
    "desktop", "sh", "bash", "zsh", "fish", "py", "pl", "rb", "php", "jar", "appimage", "run",
    "bin", "exe", "com", "bat", "cmd", "ps1", "psm1", "vbs", "vbe", "js", "jse", "wsf", "wsh",
    "msi", "msp", "lnk", "url", "scr", "cpl", "hta", "reg", "app", "command", "tool", "workflow",
    "terminal", "scpt", "pkg", "mpkg",
];

/// Directories that macOS opens as a program, an installer or a workflow.
const BUNDLE_EXTENSIONS: &[&str] = &["app", "workflow", "terminal", "pkg", "mpkg"];

/// [`classify_with`] without `PATHEXT`. Callers outside tests use
/// `classify_with(.., &current_pathext())`.
pub fn classify(path: &Path, meta: &FileMeta, platform: OpenerPlatform) -> FileClass {
    classify_with(path, meta, platform, &[])
}

/// Classifies the canonical `path` that [`inspect`] returned with `meta`.
/// `pathext` (see [`current_pathext`]) counts on Windows only.
pub fn classify_with(
    path: &Path,
    meta: &FileMeta,
    platform: OpenerPlatform,
    pathext: &[String],
) -> FileClass {
    let windows = platform == OpenerPlatform::Windows;
    let name = folded_name(path);
    let extensions = extensions(&name, windows);
    let listed = |table: &[&'static str]| {
        table
            .iter()
            .copied()
            .find(|known| extensions.contains(known))
    };
    match meta.kind {
        EntryKind::Special => return FileClass::Special,
        EntryKind::Dir => {
            return match listed(BUNDLE_EXTENSIONS) {
                Some(ext) => FileClass::Launchable {
                    rule: LaunchRule::MacBundle(ext),
                    text: false,
                },
                None => FileClass::Dir,
            };
        }
        EntryKind::File if windows && is_device_name(&name) => return FileClass::Special,
        EntryKind::File => {}
    }
    let text = is_text(&meta.head);
    let rule = if let Some(ext) = listed(LAUNCHABLE_EXTENSIONS) {
        Some(LaunchRule::Extension(ext))
    } else if windows {
        pathext
            .iter()
            .find(|ext| extensions.contains(&ext.as_str()))
            .map(|ext| LaunchRule::PathExt(ext.clone()))
    } else {
        meta.unix_mode
            .is_some_and(|mode| mode & 0o111 != 0)
            .then_some(LaunchRule::ExecBit)
    };
    match rule {
        Some(rule) => FileClass::Launchable { rule, text },
        None if text => FileClass::Text,
        None => FileClass::Binary,
    }
}

/// The extensions in a raw `PATHEXT` value, without dots and in lower case.
pub fn pathext_extensions(raw: Option<&str>) -> Vec<String> {
    raw.unwrap_or_default()
        .split(';')
        .map(|entry| fold(entry.trim().trim_start_matches('.')))
        .filter(|ext| !ext.is_empty())
        .collect()
}

/// This machine's `PATHEXT` extensions; empty except on Windows.
pub fn current_pathext() -> Vec<String> {
    if !cfg!(windows) {
        return Vec::new();
    }
    let raw = std::env::var_os("PATHEXT");
    pathext_extensions(raw.as_deref().map(|v| v.to_string_lossy()).as_deref())
}

/// Follows symlinks and reads what [`classify_with`] needs. Use the returned path,
/// not `path`, from here on. An error (unreadable, missing, symlink loop) means the
/// file is not known to be safe: refuse to open it.
pub fn inspect(path: &Path) -> std::io::Result<(PathBuf, FileMeta)> {
    let target = super::path::canonical(path)?;
    let meta = std::fs::metadata(&target)?;
    // Opening a device can have side effects, and a fifo can block: look first.
    let device = cfg!(windows) && is_device_name(&folded_name(&target));
    let meta = if meta.is_file() && !device {
        read_regular(&target)?
    } else {
        FileMeta {
            kind: if device {
                EntryKind::Special
            } else {
                entry_kind(&meta)
            },
            unix_mode: unix_mode(&meta),
            head: Vec::new(),
        }
    };
    Ok((target, meta))
}

/// Opens `path` and describes what was opened, which may no longer be the regular
/// file that [`inspect`] saw. Never blocks on a fifo and never follows a symlink.
fn read_regular(path: &Path) -> std::io::Result<FileMeta> {
    use std::io::Read;
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW | libc::O_NOCTTY);
    }
    let file = options.open(path)?;
    let meta = file.metadata()?;
    let kind = entry_kind(&meta);
    let mut head = Vec::new();
    if kind == EntryKind::File {
        file.take(SNIFF_BYTES as u64).read_to_end(&mut head)?;
    }
    Ok(FileMeta {
        kind,
        unix_mode: unix_mode(&meta),
        head,
    })
}

fn entry_kind(meta: &std::fs::Metadata) -> EntryKind {
    if meta.is_dir() {
        EntryKind::Dir
    } else if meta.is_file() {
        EntryKind::File
    } else {
        EntryKind::Special
    }
}

#[cfg(unix)]
fn unix_mode(meta: &std::fs::Metadata) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt;
    Some(meta.permissions().mode())
}

#[cfg(not(unix))]
fn unix_mode(_: &std::fs::Metadata) -> Option<u32> {
    None
}

/// Case folding that also maps `\u{17f}` to `s` and `\u{212a}` to `k`.
fn fold(s: &str) -> String {
    s.to_uppercase().to_lowercase()
}

fn folded_name(path: &Path) -> String {
    fold(&path.file_name().unwrap_or_default().to_string_lossy())
}

/// The extensions a folded file name opens under. Unlike `Path::extension`, a
/// dotfile such as `.bat` has one. On Windows trailing dots and spaces are dropped,
/// and the file and each `:stream` name count separately.
fn extensions(name: &str, windows: bool) -> Vec<&str> {
    let parts: Vec<&str> = if windows {
        name.split(':')
            .map(|part| part.trim_end_matches(['.', ' ']))
            .collect()
    } else {
        vec![name]
    };
    parts
        .into_iter()
        .filter_map(|part| part.rsplit_once('.').map(|(_, ext)| ext))
        .collect()
}

/// Whether Windows resolves a folded name to a device (`nul`, `con.txt`, `com1`).
fn is_device_name(name: &str) -> bool {
    let stem = name.split(['.', ':']).next().unwrap_or(name);
    let stem = stem.trim_end_matches(' ');
    if matches!(stem, "con" | "prn" | "aux" | "nul" | "conin$" | "conout$") {
        return true;
    }
    let port = stem
        .strip_prefix("com")
        .or_else(|| stem.strip_prefix("lpt"));
    let mut number = port.unwrap_or_default().chars();
    matches!(
        (number.next(), number.next()),
        (Some('0'..='9' | '\u{b9}' | '\u{b2}' | '\u{b3}'), None)
    )
}

/// No NUL, and at most 5% of the characters are invalid UTF-8.
fn is_text(head: &[u8]) -> bool {
    if head.contains(&0) {
        return false;
    }
    let (mut total, mut invalid) = (0usize, 0usize);
    for c in String::from_utf8_lossy(head).chars() {
        total += 1;
        invalid += usize::from(c == char::REPLACEMENT_CHARACTER);
    }
    invalid * 20 <= total
}

#[cfg(test)]
#[path = "safety_tests.rs"]
mod tests;
