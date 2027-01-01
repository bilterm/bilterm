use super::*;

fn entry(body: &str) -> Option<DesktopApp> {
    parse_entry("x", &format!("# c\n[Desktop Entry]\nType=Application\nName=X\n{body}\n[Desktop Action new]\nExec=evil %f\n"))
}

/// A data directory with `files` (path below it, content).
fn data(files: &[(&str, &str)]) -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    for (name, text) in files {
        let p = d.path().join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    d
}

fn app(name: &str, exec: &str, mime: &str) -> String {
    format!("[Desktop Entry]\nType=Application\nName={name}\nExec={exec}\nMimeType={mime}\n")
}

fn names(apps: &[DesktopApp]) -> Vec<&str> {
    apps.iter().map(|a| a.name.as_str()).collect()
}

#[test]
fn a_target_is_always_one_argument() {
    let hostile = "/w/a b\"; rm -rf ~ $(id) %f.txt";
    for (exec, want) in [
        ("edit %f", vec![hostile.to_string()]),
        ("edit --new %U --", vec!["--new".into(), hostile.into(), "--".into()]),
        ("edit --file=%f", vec![format!("--file={hostile}")]),
        ("edit %i --t %c 100%% %u %k", vec!["--t".into(), "X".into(), "100%".into(), hostile.into()]),
    ] {
        let app = entry(&format!("Exec={exec}")).unwrap();
        assert_eq!(app.program(), "edit");
        assert_eq!(app.args(hostile), want, "{exec}");
    }
}

#[test]
fn exec_quoting_follows_the_specification() {
    let app = entry(r#"Exec="/opt/my app/run" "a \\"b\\" \\$c" "" %f"#).unwrap();
    assert_eq!(app.program(), "/opt/my app/run");
    assert_eq!(app.args("/w/x"), [r#"a "b" $c"#, "", "/w/x"]);
}

#[test]
fn entries_that_cannot_open_a_file_are_left_out() {
    for bad in [
        "Exec=edit", "Exec=\"edit %f", "Exec=", "Exec=%f", "Exec=edit %f\nTerminal=true", "Exec=edit %f\nNoDisplay=true",
        "Exec=edit %f\nHidden=true", "Exec=edit %f\nType=Link", "Exec=edit %f\nName=", "Name=Only",
    ] {
        assert_eq!(entry(bad), None, "{bad}");
    }
}

#[test]
fn types_come_from_the_file_name_and_text_falls_back_to_plain() {
    let globs = "# c\n50:application/gzip:*.gz\n50:application/x-tar-gz:*.tar.gz\n50:text/x-c++src:*.C:cs\n50:text/x-csrc:*.c\n50:text/x-makefile:makefile\n60:text/x-rust:*.rs\n50:application/x-other:*.rs\n";
    let d = data(&[("mime/globs2", globs)]);
    let dirs = [d.path().to_path_buf()];
    let of = |name: &str, text| file_types(Path::new("/w").join(name).as_path(), text, &dirs);
    assert_eq!(of("a.tar.gz", false), ["application/x-tar-gz"], "the longest pattern wins");
    assert_eq!(of("A.RS", true), ["text/x-rust", "text/plain"], "the heavier pattern wins");
    assert_eq!(of("x.C", true), ["text/x-c++src", "text/plain"]);
    assert_eq!(of("Makefile", true), ["text/x-makefile", "text/plain"]);
    assert_eq!(of("unknown.zz", true), ["text/plain"]);
    assert!(of("unknown.zz", false).is_empty());
    assert_eq!(url_types("HTTPS://x"), ["x-scheme-handler/https"]);
}

#[test]
fn matching_apps_are_ordered_and_a_user_entry_hides_a_system_one() {
    let user = data(&[
        ("applications/gone.desktop", "[Desktop Entry]\nHidden=true\n"),
        ("applications/edit.desktop", &app("My Edit", "edit %f", "text/plain;")),
    ]);
    let system = data(&[
        ("applications/gone.desktop", &app("Gone", "gone %f", "text/plain")),
        ("applications/edit.desktop", &app("Edit", "edit %f", "text/plain")),
        ("applications/kde/rust.desktop", &app("Rusty", "rusty %U", "text/x-rust;x-scheme-handler/https")),
        ("applications/a.desktop", &app("absent", "absent %f", "text/plain")),
        ("applications/b.desktop", &app("ark", "ark %f", "application/gzip;x-scheme-handler/https")),
    ]);
    let dirs = [user.path().to_path_buf(), system.path().to_path_buf()];
    let types = ["text/x-rust".to_string(), "text/plain".to_string()];
    let apps = apps_for(&types, false, &dirs, |p| p != "absent");
    assert_eq!(names(&apps), ["Rusty", "My Edit"]);
    assert_eq!(apps[0].id, "kde-rust");
    // A program that takes only files is not offered for a URL.
    assert_eq!(names(&apps_for(&url_types("https://x"), true, &dirs, |_| true)), ["Rusty"]);
}

#[test]
fn the_list_is_bounded() {
    let many: Vec<(String, String)> = (0..MAX_APPS + 5).map(|i| (format!("applications/a{i:02}.desktop"), app(&format!("A{i:02}"), "e %f", "text/plain"))).collect();
    let d = data(&many.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect::<Vec<_>>());
    assert_eq!(apps_for(&["text/plain".into()], false, &[d.path().to_path_buf()], |_| true).len(), MAX_APPS);
}

#[test]
fn data_dirs_follow_the_environment() {
    let env = |pairs: &'static [(&str, &str)]| move |k: &str| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| (*v).to_string());
    if cfg!(unix) {
        assert_eq!(data_dirs(env(&[("HOME", "/h")])), [Path::new("/h/.local/share"), Path::new("/usr/local/share"), Path::new("/usr/share")]);
        assert_eq!(data_dirs(env(&[("XDG_DATA_HOME", "/d"), ("XDG_DATA_DIRS", "/a:rel::/b")])), [Path::new("/d"), Path::new("/a"), Path::new("/b")]);
    }
}
