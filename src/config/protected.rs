//! Bilterm's own config file and scripts folder, which no API caller may write through a
//! path-taking route.

use std::path::{Component, Path, PathBuf};
use std::sync::RwLock;

/// The refusal for an API write aimed at the config file.
pub const CONFIG_WRITE_REFUSED: &str = "bilterm's config file cannot be written over the API";

/// The refusal for an API write aimed into the scripts folder: a file placed there would run
/// without the mark `:script save` gives a script edited over the API.
pub const SCRIPTS_WRITE_REFUSED: &str = "bilterm's scripts folder cannot be written over the API";

/// Where scripts are saved (`~/.config/bilterm/scripts`).
pub fn scripts_dir() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        PathBuf::from(xdg).join("bilterm").join("scripts")
    } else if let Ok(home) = std::env::var("HOME")
        && !home.is_empty()
    {
        PathBuf::from(home).join(".config").join("bilterm").join("scripts")
    } else {
        PathBuf::from(".config/bilterm/scripts")
    }
}

/// Why an API caller may not write the path `target` it chose.
pub fn api_write_refusal(target: &Path) -> Option<&'static str> {
    if is_config_file(target) {
        Some(CONFIG_WRITE_REFUSED)
    } else if is_within(target, &scripts_dir()) {
        Some(SCRIPTS_WRITE_REFUSED)
    } else {
        None
    }
}

/// `true` when `target` lies under `dir`, under this or any other name.
fn is_within(target: &Path, dir: &Path) -> bool {
    let (target, dir) = (resolve(target), resolve(dir));
    let fold = |p: &Path| match cfg!(any(windows, target_os = "macos")) {
        true => PathBuf::from(p.to_string_lossy().to_lowercase()),
        false => p.to_path_buf(),
    };
    fold(&target).starts_with(fold(&dir)) || target.ancestors().any(|a| same_inode(a, &dir))
}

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
    same_file_on(a, b, cfg!(any(windows, target_os = "macos")))
}

/// `ignore_case`: the default macOS and Windows filesystems ignore case, in folder names too.
fn same_file_on(a: &Path, b: &Path, ignore_case: bool) -> bool {
    let (a, b) = (resolve(a), resolve(b));
    if a == b || same_inode(&a, &b) {
        return true;
    }
    // A target that does not exist yet has no inode: compare its name and its folder.
    ignore_case
        && a.file_name().zip(b.file_name()).is_some_and(|(x, y)| x.eq_ignore_ascii_case(y))
        && a.parent().zip(b.parent()).is_some_and(|(x, y)| {
            x == y || same_inode(x, y) || x.to_string_lossy().to_lowercase() == y.to_string_lossy().to_lowercase()
        })
}

/// `true` when both paths exist and are one file or folder (Unix: same device and inode).
fn same_inode(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let (Ok(x), Ok(y)) = (std::fs::metadata(a), std::fs::metadata(b)) {
            return x.dev() == y.dev() && x.ino() == y.ino();
        }
    }
    #[cfg(not(unix))]
    let _ = (a, b);
    false
}

#[cfg(test)]
mod tests {
    use super::same_file_on;

    /// On a filesystem that ignores case, `Conf/CONFIG.toml` is `conf/config.toml`, also while the
    /// file does not exist yet. The rule is tested with the case flag forced: this host keeps case.
    #[test]
    fn a_case_variant_of_the_folder_is_the_same_file_where_case_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("conf")).unwrap();
        let config = dir.path().join("conf").join("config.toml");
        let variant = dir.path().join("Conf").join("CONFIG.toml");
        assert!(same_file_on(&variant, &config, true));
        assert!(!same_file_on(&variant, &config, false), "a filesystem that keeps case has two files here");
        assert!(!same_file_on(&dir.path().join("conf").join("other.toml"), &config, true));
        assert!(!same_file_on(&dir.path().join("elsewhere").join("config.toml"), &config, true));
    }
}
