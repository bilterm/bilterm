use std::path::{Path, PathBuf};

use super::*;

#[test]
fn file_host_rule() {
    for ok in ["file:///etc/hosts", "file://localhost/etc/hosts", "FILE://LocalHost/etc/hosts", "file://myhost/etc/hosts", "file://MyHost/etc/hosts"] {
        assert_eq!(parse_file_url(ok, "myhost").unwrap(), PathBuf::from("/etc/hosts"), "{ok}");
    }
    for bad in [
        "file://otherhost/etc/hosts",
        "file://myhost.evil/x",
        "file://u@localhost/x",
        "file:///a%00b",
        "file:///a%0ab",
        "file:///a%zz",
        "file:///a%2",
        "file://",
        "file://localhost",
        "file:/etc/hosts",
        "https://a.b/c",
    ] {
        assert!(parse_file_url(bad, "myhost").is_err(), "{bad}");
    }
    assert!(parse_file_url("file://otherhost/x", "").is_err(), "an unknown local name matches nothing");
    assert_eq!(parse_file_url("file:///tmp/a%20b.txt#L3", "h").unwrap(), PathBuf::from("/tmp/a b.txt"));
    assert_eq!(parse_file_url("file:///tmp/a%23b?x=1", "h").unwrap(), PathBuf::from("/tmp/a#b"));
}

#[cfg(unix)]
#[test]
fn encoding_round_trips_and_passes_url_validation() {
    let path = Path::new("/tmp/a b\"#?%é.txt");
    let url = file_url_for(path);
    assert_eq!(crate::url_open::validate_open_url(&url).unwrap(), url);
    assert_eq!(parse_file_url(&url, "h").unwrap(), path);
}

#[cfg(unix)]
#[test]
fn gate_judges_the_resolved_file_and_returns_its_url() {
    let d = tempfile::tempdir().unwrap();
    let root = crate::links::path::canonical(d.path()).unwrap();
    std::fs::write(root.join("n.txt"), "hi").unwrap();
    std::fs::write(root.join("x.desktop"), "[Desktop Entry]\n").unwrap();
    std::os::unix::fs::symlink(root.join("x.desktop"), root.join("innocent.txt")).unwrap();
    std::os::unix::fs::symlink(root.join("n.txt"), root.join("alias")).unwrap();
    let url = |name: &str| format!("file://{}/{name}", root.display());
    assert_eq!(gate_file_url(&url("alias")).unwrap(), file_url_for(&root.join("n.txt")));
    assert_eq!(gate_file_url(&url("")).unwrap(), file_url_for(&root), "directories are allowed");
    assert!(gate_file_url(&url("innocent.txt")).unwrap_err().contains(".desktop"));
    assert!(gate_file_url(&url("missing")).is_err(), "what cannot be inspected is refused");
    assert!(gate_file_url("file:///dev/null").is_err(), "special files are refused");
}

#[cfg(unix)]
#[test]
fn system_opener_entry_points_refuse_launchable_file_urls() {
    let d = tempfile::tempdir().unwrap();
    let desktop = d.path().join("x.desktop");
    std::fs::write(&desktop, "[Desktop Entry]\nExec=id\n").unwrap();
    let url = format!("file://{}", desktop.display());
    let err = crate::url_open::open_url(&url, None).unwrap_err();
    assert!(err.contains("extension .desktop"), "{err}");
    let err = crate::ext_browser::launch_detached(&url).unwrap_err().to_string();
    assert!(err.contains("extension .desktop"), "{err}");
}
