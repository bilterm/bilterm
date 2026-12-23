use super::*;
use crate::ext_browser::OpenerPlatform::{Linux, MacOs, Windows};

fn file(mode: u32, head: &[u8]) -> FileMeta {
    FileMeta {
        kind: EntryKind::File,
        unix_mode: Some(mode),
        head: head.to_vec(),
    }
}

fn dir() -> FileMeta {
    FileMeta {
        kind: EntryKind::Dir,
        unix_mode: Some(0o755),
        head: vec![],
    }
}

fn launchable(c: &FileClass) -> bool {
    matches!(c, FileClass::Launchable { .. })
}

#[test]
fn every_listed_extension_is_launchable_on_every_platform() {
    for ext in
        "desktop sh bash zsh fish py pl rb php jar appimage run bin exe com bat cmd ps1 psm1 \
                vbs vbe js jse wsf wsh msi msp lnk url scr cpl hta reg app command tool workflow \
                terminal scpt pkg mpkg \
                pif msc scf chm pyw pyz pyzw pyc application appref-ms appinstaller \
                msix appx settingcontent-ms diagcab xll ahk library-ms search-ms \
                inetloc fileloc webloc mobileconfig dmg jnlp deb rpm flatpakref snap \
                kdelnk csh ksh"
            .split_whitespace()
    {
        for plat in [Linux, MacOs, Windows] {
            for name in [format!("x.{ext}"), format!("X.{}", ext.to_uppercase())] {
                let c = classify(Path::new(&name), &file(0o644, b"hi"), plat);
                assert!(launchable(&c), "{name} {plat:?} {c:?}");
            }
        }
    }
}

#[test]
fn exec_bit_is_launchable_on_unix_only() {
    let m = file(0o755, b"hi");
    let want = FileClass::Launchable {
        rule: LaunchRule::ExecBit,
        text: true,
    };
    assert_eq!(classify(Path::new("tool-x"), &m, Linux), want);
    assert_eq!(classify(Path::new("tool-x"), &m, MacOs), want);
    assert_eq!(classify(Path::new("tool-x"), &m, Windows), FileClass::Text);
    for mode in [0o100, 0o010, 0o001] {
        assert_eq!(
            classify(Path::new("tool-x"), &file(mode, b"hi"), Linux),
            want
        );
    }
}

#[test]
fn windows_trailing_dots_and_spaces_do_not_hide_an_extension() {
    for n in [
        "x.exe.",
        "x.bat ",
        "x.txt:evil.exe",
        "x.exe. . .",
        "x.exe::$DATA",
        "x.exe:notes.txt",
        "x.exe .:s",
        "x.txt:evil.exe. :$DATA",
    ] {
        let c = classify(Path::new(n), &file(0o644, b"a"), Windows);
        assert!(launchable(&c), "{n}");
    }
}

#[test]
fn windows_pathext_entries_are_launchable_too() {
    let extra = pathext_extensions(Some(".COM;.EXE;.FOO; ;.Bar"));
    assert_eq!(extra, vec!["com", "exe", "foo", "bar"]);
    let m = file(0o644, b"a");
    for n in ["x.foo", "x.FOO. ", "x.foo::$DATA", ".foo"] {
        assert!(
            matches!(
                classify_with(Path::new(n), &m, Windows, &extra),
                FileClass::Launchable {
                    rule: LaunchRule::PathExt(_),
                    ..
                }
            ),
            "{n}"
        );
    }
    // PATHEXT is a Windows rule only
    assert_eq!(
        classify_with(Path::new("x.foo"), &m, Linux, &extra),
        FileClass::Text
    );
    assert_eq!(pathext_extensions(None), Vec::<String>::new());
}

#[test]
fn mac_bundle_directories_and_plain_directories() {
    for ext in ["app", "workflow", "terminal", "pkg", "mpkg"] {
        for name in [format!("Evil.{ext}"), format!("Evil.{ext}/")] {
            assert!(
                matches!(
                    classify(Path::new(&name), &dir(), MacOs),
                    FileClass::Launchable {
                        rule: LaunchRule::MacBundle(_),
                        text: false
                    }
                ),
                "{name}"
            );
        }
    }
    assert!(launchable(&classify(
        Path::new("Evil.app. "),
        &dir(),
        Windows
    )));
    for plain in ["src", "app", "conf.d", "x.sh", "/", ".."] {
        assert_eq!(
            classify(Path::new(plain), &dir(), Linux),
            FileClass::Dir,
            "{plain}"
        );
    }
}

#[test]
fn sniffs_text_and_binary() {
    let class = |head: &[u8]| classify(Path::new("a"), &file(0o644, head), Linux);
    assert_eq!(
        classify(Path::new("a.log"), &file(0o644, "héllo".as_bytes()), Linux),
        FileClass::Text
    );
    assert_eq!(class(b"ab\0cd"), FileClass::Binary);
    assert_eq!(class(&[0xff; 64]), FileClass::Binary);
    assert_eq!(class(b""), FileClass::Text);
    // a multi-byte character cut at the 8 KiB boundary stays text
    let mut head = vec![b'a'; 8191];
    head.push(0xc3);
    assert_eq!(class(&head), FileClass::Text);
}

fn zip(first_entry: &str) -> Vec<u8> {
    let mut z = b"PK\x03\x04".to_vec();
    z.resize(26, 0);
    z.extend((first_entry.len() as u16).to_le_bytes());
    z.extend([0, 0]);
    z.extend(first_entry.as_bytes());
    z
}

#[test]
fn programs_are_recognised_by_content_under_any_name() {
    let heads = [
        b"\x7fELF\x02\x01\x01\0".to_vec(),
        b"MZ\x90\0\x03\0\0\0".to_vec(),
        vec![0xcf, 0xfa, 0xed, 0xfe, 7, 0, 0, 1],
        vec![0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 2],
        zip("META-INF/MANIFEST.MF"),
    ];
    for head in &heads {
        for name in ["report", "report.txt", "report.docx", "report.dat"] {
            for plat in [Linux, MacOs, Windows] {
                let c = classify(Path::new(name), &file(0o644, head), plat);
                assert!(
                    matches!(c, FileClass::Launchable { rule: LaunchRule::Content(_), .. }),
                    "{name} {plat:?} {c:?}"
                );
            }
        }
    }
    let class = |head: &[u8]| classify(Path::new("report.docx"), &file(0o644, head), Linux);
    assert_eq!(class(&zip("[Content_Types].xml")), FileClass::Binary);
    assert_eq!(class(&zip("")), FileClass::Binary);
    assert_eq!(class(b"MZ is how this sentence starts"), FileClass::Text);
}

#[test]
fn installable_mac_bundles_are_launchable_directories() {
    for name in ["x.prefPane", "x.saver", "x.action", "x.scptd", "x.service", "x.wdgt"] {
        assert!(launchable(&classify(Path::new(name), &dir(), MacOs)), "{name}");
    }
    assert_eq!(classify(Path::new("x.d"), &dir(), MacOs), FileClass::Dir);
}

#[test]
fn an_unknown_unix_mode_is_refused() {
    let meta = FileMeta { unix_mode: None, ..file(0o644, b"hi") };
    for plat in [Linux, MacOs] {
        assert!(launchable(&classify(Path::new("x"), &meta, plat)));
    }
    assert_eq!(classify(Path::new("x"), &meta, Windows), FileClass::Text);
}

#[test]
fn five_percent_invalid_characters_is_the_text_limit() {
    let class = |bad: usize| {
        let mut head = vec![b'a'; 100 - bad];
        head.extend(vec![0xff; bad]);
        classify(Path::new("x"), &file(0o644, &head), Linux)
    };
    assert_eq!(class(5), FileClass::Text);
    assert_eq!(class(6), FileClass::Binary);
}

#[cfg(windows)]
#[test]
fn this_machines_pathext_is_read() {
    assert!(current_pathext().contains(&"exe".to_string()));
}

#[test]
fn only_the_last_extension_counts_and_dotfiles_have_one() {
    let class = |n: &str| classify(Path::new(n), &file(0o644, b"hi"), Linux);
    for n in ["a.txt.desktop", "a..sh", "dir.txt/x.sh", ".desktop", ".Bat"] {
        assert!(launchable(&class(n)), "{n}");
    }
    for n in ["a.sh.txt", "dir.sh/notes", "sh", "run", "bin", "a.", "..."] {
        assert_eq!(class(n), FileClass::Text, "{n}");
    }
}

#[test]
fn unicode_case_variants_do_not_hide_an_extension() {
    // U+017F and U+212A fold to `s` and `k`, as on case-insensitive file systems.
    for n in ["x.\u{17f}h", "x.ln\u{212a}", "x.DE\u{17f}\u{212a}TOP"] {
        let c = classify(Path::new(n), &file(0o644, b"hi"), MacOs);
        assert!(launchable(&c), "{n}");
    }
}

#[test]
fn encoded_scripts_stay_launchable() {
    let utf16: Vec<u8> = "\u{feff}calc.exe"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    for (head, text) in [(&utf16[..], false), (b"\xef\xbb\xbfcalc.exe", true)] {
        assert_eq!(
            classify(Path::new("x.ps1"), &file(0o644, head), Windows),
            FileClass::Launchable {
                rule: LaunchRule::Extension("ps1"),
                text
            }
        );
        let c = classify(Path::new("x"), &file(0o755, head), Linux);
        assert!(launchable(&c));
    }
}

#[test]
fn windows_device_names_are_special() {
    let class = |n: &str, plat| classify(Path::new(n), &file(0o644, b"hi"), plat);
    for n in [
        "CON",
        "con.txt",
        "NUL .txt",
        "aux:x",
        "COM1.log",
        "lpt\u{b9}",
        "CONIN$",
    ] {
        assert_eq!(class(n, Windows), FileClass::Special, "{n}");
        assert_eq!(class(n, Linux), FileClass::Text, "{n}");
    }
    for n in ["console.txt", "com.txt", "COM10", "null"] {
        assert_eq!(class(n, Windows), FileClass::Text, "{n}");
    }
}

#[test]
fn special_wins_over_every_other_rule() {
    let m = FileMeta {
        kind: EntryKind::Special,
        unix_mode: Some(0o777),
        head: vec![],
    };
    assert_eq!(classify(Path::new("x.sh"), &m, Linux), FileClass::Special);
}

#[test]
fn rules_name_themselves() {
    for (rule, want) in [
        (LaunchRule::ExecBit, "executable bit"),
        (LaunchRule::Extension("desktop"), "extension .desktop"),
        (
            LaunchRule::PathExt("foo".into()),
            "extension .foo (PATHEXT)",
        ),
        (LaunchRule::MacBundle("app"), "application bundle .app"),
        (LaunchRule::Content("ELF program"), "ELF program content"),
    ] {
        assert_eq!(rule.to_string(), want);
    }
}

#[test]
fn inspect_reads_a_bounded_head_and_no_directory() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("big"), vec![b'a'; SNIFF_BYTES * 3]).unwrap();
    let (_, m) = inspect(&d.path().join("big")).unwrap();
    assert_eq!((m.kind, m.head.len()), (EntryKind::File, SNIFF_BYTES));
    let (_, m) = inspect(d.path()).unwrap();
    assert_eq!((m.kind, m.head.len()), (EntryKind::Dir, 0));
    assert!(inspect(&d.path().join("missing")).is_err());
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{PermissionsExt, symlink};

    /// Fails instead of hanging when `f` blocks.
    fn within<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(f()));
        rx.recv_timeout(std::time::Duration::from_secs(10))
            .expect("blocked or panicked")
    }

    fn mkfifo(path: &Path) {
        let c = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    }

    #[test]
    fn symlink_to_launchable_is_classified_by_target_and_fifo_is_special_without_blocking() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("real.desktop"), "[Desktop Entry]\n").unwrap();
        symlink(d.path().join("real.desktop"), d.path().join("notes.txt")).unwrap();
        let (target, meta) = inspect(&d.path().join("notes.txt")).unwrap();
        assert!(target.ends_with("real.desktop"));
        assert!(launchable(&classify(&target, &meta, Linux)));
        let fifo = d.path().join("f");
        mkfifo(&fifo);
        // must return: a fifo is never opened
        let (t, m) = within(move || inspect(&fifo)).unwrap();
        assert_eq!(classify(&t, &m, Linux), FileClass::Special);
    }

    #[test]
    fn symlink_chains_end_at_the_target_and_loops_fail() {
        let d = tempfile::tempdir().unwrap();
        let at = |n: &str| d.path().join(n);
        std::fs::write(at("tool"), "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(at("tool"), PermissionsExt::from_mode(0o755)).unwrap();
        symlink("tool", at("b.log")).unwrap();
        symlink("b.log", at("a.txt")).unwrap();
        let (t, m) = inspect(&at("a.txt")).unwrap();
        assert!(t.ends_with("tool"));
        assert!(launchable(&classify(&t, &m, Linux)));
        std::fs::create_dir(at("Evil.app")).unwrap();
        symlink("Evil.app", at("docs")).unwrap();
        let (t, m) = inspect(&at("docs")).unwrap();
        assert!(launchable(&classify(&t, &m, MacOs)));
        mkfifo(&at("pipe"));
        symlink("pipe", at("p.txt")).unwrap();
        let link = at("p.txt");
        let (_, m) = within(move || inspect(&link)).unwrap();
        assert_eq!(m.kind, EntryKind::Special);
        symlink("y", at("x")).unwrap();
        symlink("x", at("y")).unwrap();
        assert!(inspect(&at("x")).is_err());
    }

    /// The file changed between the check and the open.
    #[test]
    fn open_after_a_swap_neither_blocks_nor_follows() {
        let d = tempfile::tempdir().unwrap();
        let fifo = d.path().join("f");
        mkfifo(&fifo);
        let m = within(move || read_regular(&fifo)).unwrap();
        assert_eq!((m.kind, m.head.len()), (EntryKind::Special, 0));
        let m = within(|| read_regular(Path::new("/dev/zero"))).unwrap();
        assert_eq!((m.kind, m.head.len()), (EntryKind::Special, 0));
        std::fs::write(d.path().join("real"), "x").unwrap();
        symlink("real", d.path().join("link")).unwrap();
        assert!(read_regular(&d.path().join("link")).is_err());
        assert_eq!(read_regular(d.path()).unwrap().kind, EntryKind::Dir);
    }

    #[test]
    fn devices_and_sockets_are_special() {
        let d = tempfile::tempdir().unwrap();
        let sock = d.path().join("s.txt");
        let _listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        for p in [sock, "/dev/null".into(), "/dev/zero".into()] {
            let (_, m) = within(move || inspect(&p)).unwrap();
            assert_eq!(m.kind, EntryKind::Special);
        }
    }

    #[test]
    fn an_unreadable_file_is_an_error_not_a_class() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("secret.txt");
        std::fs::write(&f, "x").unwrap();
        std::fs::set_permissions(&f, PermissionsExt::from_mode(0o000)).unwrap();
        if std::fs::File::open(&f).is_ok() {
            eprintln!("SKIP: running as root");
            return;
        }
        let err = inspect(&f).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
    }

    #[test]
    fn non_utf8_names_keep_their_extension() {
        let name = std::ffi::OsStr::from_bytes(b"\xff\xfe.DeskTop");
        let c = classify(Path::new(name), &file(0o644, b"hi"), Linux);
        assert!(launchable(&c));
    }
}
