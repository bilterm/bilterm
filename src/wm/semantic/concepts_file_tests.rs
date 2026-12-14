use super::*;
use crate::wm::semantic::{Facts, Outcome, resolve};
use std::time::Duration;

fn fact(id: u64, title: &str) -> Facts {
    Facts {
        id,
        title: title.to_string(),
        ..Facts::default()
    }
}

/// Plain write then chmod, so the test does not depend on the process umask.
fn write_0600(p: &Path, bytes: &[u8]) {
    std::fs::write(p, bytes).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
}

fn related(c: &Concepts, a: &str, b: &str) -> bool {
    c.related((a, a), (b, b))
}

#[test]
fn lenient_parse_skips_malformed_lines_and_keeps_good_ones() {
    let text = "deploy~ship~release # trailing comment\n\
                # a comment\n\
                \n\
                onlyone\n\
                two words~x\n\
                a~~b\n\
                \u{1b}[31m~x~y\n\
                solo~\n\
                kube~k8s\n";
    let (c, skipped) = Concepts::with_user_lenient(text);
    assert!(related(&c, "deploy", "release"));
    assert!(related(&c, "kube", "k8s"));
    assert!(related(&c, "build", "cargo"), "built-ins stay");
    assert!(skipped >= 4, "{skipped}");
    // strict mode still reports the first bad line
    assert_eq!(Concepts::with_user(text).unwrap_err().line, 4);
}

#[test]
fn lenient_parse_caps_lines_terms_and_term_length() {
    let many: String = (0..400).map(|i| format!("a{i}x~b{i}x\n")).collect();
    let (c, skipped) = Concepts::with_user_lenient(&many);
    assert_eq!(c.len(), Concepts::builtin().len() + MAX_GROUPS);
    assert_eq!(skipped, 400 - MAX_GROUPS);
    assert!(related(&c, "a0x", "b0x") && !related(&c, "a399x", "b399x"));

    let wide = (0..40)
        .map(|i| format!("w{i}x"))
        .collect::<Vec<_>>()
        .join("~");
    assert_eq!(Concepts::with_user_lenient(&wide).1, 1, "too many terms");
    let long = format!("{}~short", "z".repeat(200));
    assert_eq!(Concepts::with_user_lenient(&long).1, 1, "term too long");
}

#[test]
fn hostile_bytes_never_panic() {
    let junk = "\0\0~\0\n~~~\n#\n~\n\u{202e}x~y\n".repeat(500);
    let (_, skipped) = Concepts::with_user_lenient(&junk);
    assert!(skipped > 0);
    for s in [
        "",
        "\n\n\n",
        "~",
        "a~b~",
        &"~".repeat(10_000),
        &"é~".repeat(5000),
    ] {
        let _ = Concepts::with_user_lenient(s);
    }
}

#[test]
fn file_load_caps_size_and_is_lossy_on_bad_utf8() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("semantic").join("concepts.txt");
    let mut text = String::from("deploy~ship\n");
    while text.len() < 80 * 1024 {
        text.push_str("filler~words\n");
    }
    text.push_str("tail~end\n");
    save_at(&p, &text).unwrap_err_or_ok_oversize();
    // write directly: save_at refuses oversize, load must still cope with a hand-made file
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    write_0600(&p, text.as_bytes());
    let c = load_at(&p).unwrap();
    assert!(related(&c, "deploy", "ship"));
    assert!(!related(&c, "tail", "end"), "past the size cap");
    write_0600(&p, b"ok~fine\n\xff\xfe~bad\nalso~good\n");
    let c = load_at(&p).unwrap();
    assert!(related(&c, "ok", "fine") && related(&c, "also", "good"));
}

trait OversizeOk {
    fn unwrap_err_or_ok_oversize(self);
}
impl OversizeOk for std::io::Result<()> {
    fn unwrap_err_or_ok_oversize(self) {
        assert!(self.is_err(), "save_at must refuse a file over the cap");
    }
}

#[cfg(unix)]
#[test]
fn save_is_private_and_load_refuses_unsafe_files() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
    let d = tempfile::tempdir().unwrap();
    let base = d.path().join("cfg");
    let p = base.join("semantic").join("concepts.txt");
    save_at(&p, "a1x~b1x\n").unwrap();
    assert_eq!(std::fs::metadata(&p).unwrap().mode() & 0o777, 0o600);
    assert_eq!(
        std::fs::metadata(p.parent().unwrap()).unwrap().mode() & 0o777,
        0o700
    );
    assert!(load_at(&p).is_some());
    // group/world-writable file: refused
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o666)).unwrap();
    assert!(load_at(&p).is_none());
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
    // symlink: refused (O_NOFOLLOW)
    let link = p.parent().unwrap().join("link.txt");
    symlink(&p, &link).unwrap();
    assert!(load_at(&link).is_none());
    // a loose existing directory is never re-chmodded or written into
    let loose = d.path().join("loose");
    std::fs::create_dir(&loose).unwrap();
    std::fs::set_permissions(&loose, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(save_at(&loose.join("concepts.txt"), "a~b\n").is_err());
    assert!(!loose.join("concepts.txt").exists());
}

#[test]
fn cache_reloads_on_mtime_change_and_falls_back_when_missing() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("semantic").join("concepts.txt");
    let mut cache = ConceptsCache::default();
    assert!(
        !related(&cache.get(Some(&p)), "deploy", "ship"),
        "missing file = built-ins"
    );
    assert!(!related(&cache.get(None), "deploy", "ship"));
    save_at(&p, "deploy~ship\n").unwrap();
    let first = cache.get(Some(&p));
    assert!(related(&first, "deploy", "ship"));
    assert!(
        Arc::ptr_eq(&first, &cache.get(Some(&p))),
        "unchanged file is served from cache"
    );
    // same size, newer mtime: reloaded
    save_at(&p, "deploy~shop\n").unwrap();
    let f = std::fs::OpenOptions::new().write(true).open(&p).unwrap();
    f.set_modified(SystemTime::now() + Duration::from_secs(30))
        .unwrap();
    let second = cache.get(Some(&p));
    assert!(related(&second, "deploy", "shop") && !related(&second, "deploy", "ship"));
    std::fs::remove_file(&p).unwrap();
    assert!(!related(&cache.get(Some(&p)), "deploy", "shop"));
}

#[test]
fn user_synonyms_change_resolution() {
    let facts = [fact(1, "release candidate"), fact(2, "notes")];
    let base = resolve(&facts, "ship", &Concepts::builtin());
    assert!(matches!(base, Outcome::None), "{base:?}");
    let (c, _) = Concepts::with_user_lenient("deploy~ship~release\n");
    match resolve(&facts, "ship", &c) {
        Outcome::Unique(h) => assert_eq!(h.id, 1),
        o => panic!("{o:?}"),
    }
}
