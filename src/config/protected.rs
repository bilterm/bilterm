//! Bilterm's own config file, which no API caller may write through a path-taking route.

use std::path::{Component, Path, PathBuf};
use std::sync::RwLock;

/// The refusal for an API write aimed at the config file.
pub const CONFIG_WRITE_REFUSED: &str = "bilterm's config file cannot be written over the API";

/// A `-c/--config` file, protected in addition to the default path.
static EXPLICIT: RwLock<Option<PathBuf>> = RwLock::new(None);

/// Records the `-c/--config` file this process loaded.
pub fn note_config_path(path: &Path) {
    if let Ok(mut explicit) = EXPLICIT.write() {
        *explicit = Some(path.to_path_buf());
    }
}

/// `true` when writing `target` would write a config file, under this or any other name.
pub fn is_config_file(target: &Path) -> bool {
    let explicit = EXPLICIT.read().ok().and_then(|p| p.clone());
    [super::BiltermConfig::default_path(), explicit].iter().flatten().any(|config| same_file(target, config))
}

/// Absolute form of `path` with symlinks and `..` resolved along everything that exists.
fn resolve(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()).components() {
        if part == Component::ParentDir {
            out.pop();
            continue;
        }
        out.push(part);
        if let Ok(real) = std::fs::canonicalize(&out) {
            out = real;
        }
    }
    out
}

fn same_file(a: &Path, b: &Path) -> bool {
    let (a, b) = (resolve(a), resolve(b));
    if a == b {
        return true;
    }
    // Default macOS and Windows filesystems ignore case.
    if cfg!(any(windows, target_os = "macos"))
        && a.parent() == b.parent()
        && a.file_name().zip(b.file_name()).is_some_and(|(x, y)| x.eq_ignore_ascii_case(y))
    {
        return true;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let (Ok(x), Ok(y)) = (std::fs::metadata(&a), std::fs::metadata(&b)) {
            return x.dev() == y.dev() && x.ino() == y.ino();
        }
    }
    false
}
