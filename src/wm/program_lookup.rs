//! Finds the program of an editor or pager pane before it is started.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// The absolute path of `program`. The pane starts in the directory of the opened file, against
/// which the PTY layer would resolve a relative name or `PATH` entry: a file in that directory
/// could then run instead. So a name with a separator must be absolute, and only the absolute
/// entries of `path` (the `PATH` value) are searched.
pub(super) fn find_program(program: &str, path: Option<&OsStr>) -> Result<PathBuf, String> {
    let named = Path::new(program);
    if program.contains(std::path::is_separator) {
        return match named.is_absolute() {
            true => Ok(named.to_path_buf()),
            false => Err("give the program as a name or an absolute path".to_string()),
        };
    }
    let names = file_names(program);
    path.into_iter()
        .flat_map(std::env::split_paths)
        .filter(|dir| dir.is_absolute())
        .flat_map(|dir| names.iter().map(move |n| dir.join(n)).collect::<Vec<_>>())
        .find(|p| p.is_absolute() && runnable(p))
        .ok_or_else(|| format!("{program} not found in PATH"))
}

/// The file names `program` may have: as written, and on Windows with a `PATHEXT` extension.
fn file_names(program: &str) -> Vec<String> {
    let extensions = crate::links::safety::current_pathext();
    if extensions.is_empty() || Path::new(program).extension().is_some() {
        return vec![program.to_string()];
    }
    extensions.iter().map(|e| format!("{program}.{e}")).collect()
}

#[cfg(unix)]
fn runnable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    crate::fs_guard::metadata(path).ready().is_some_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn runnable(path: &Path) -> bool {
    crate::fs_guard::is_file(path)
}

#[cfg(all(test, unix))]
mod tests {
    use super::find_program;
    use std::ffi::OsString;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    fn executable(dir: &Path, name: &str) {
        let p = dir.join(name);
        std::fs::write(&p, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn relative_and_empty_entries_are_skipped_and_an_absolute_one_is_found() {
        // A relative entry that does hold the program, as seen from the test's own directory.
        let here = std::env::current_dir().unwrap();
        let d = tempfile::tempdir_in(&here).unwrap();
        executable(d.path(), "zz-pager");
        let relative = d.path().strip_prefix(&here).unwrap().to_path_buf();
        let path = OsString::from(format!(":{}:.", relative.display()));
        let e = find_program("zz-pager", Some(&path)).unwrap_err();
        assert!(e.contains("zz-pager"), "{e}");
        let path = OsString::from(format!(":{}:{}", relative.display(), d.path().display()));
        assert_eq!(find_program("zz-pager", Some(&path)).unwrap(), d.path().join("zz-pager"));
        assert!(find_program("zz-pager", None).is_err());
    }

    #[test]
    fn a_name_with_a_separator_must_be_absolute_and_a_plain_file_is_not_a_program() {
        assert!(find_program("./less", None).is_err());
        assert!(find_program("bin/less", None).is_err());
        assert_eq!(find_program("/x/less", None).unwrap(), Path::new("/x/less"));
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("data"), "x").unwrap();
        assert!(find_program("data", Some(d.path().as_os_str())).is_err());
    }
}
