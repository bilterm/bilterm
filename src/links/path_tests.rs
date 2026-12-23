use super::*;

fn p(raw: &str, line: Option<u32>, col: Option<u32>) -> PathRef {
    PathRef {
        raw: raw.into(),
        line,
        col,
    }
}

#[test]
fn parses_line_col_forms() {
    for (input, want) in [
        ("src/main.rs:42:7", p("src/main.rs", Some(42), Some(7))),
        ("src/main.rs:42:7:", p("src/main.rs", Some(42), Some(7))),
        ("src/a.rs:12:let", p("src/a.rs", Some(12), None)),
        ("src/a.cs(3,9)", p("src/a.cs", Some(3), Some(9))),
        ("(./build.log).", p("./build.log", None, None)),
        ("~/notes.md,", p("~/notes.md", None, None)),
        ("main.rs:42", p("main.rs", Some(42), None)),
    ] {
        assert_eq!(parse_path_token(input), Some(want), "{input}");
    }
    for no in [
        "README",
        "v1.2:3x",
        "https://a.b/c",
        "10.0.0.1:22",
        "a/b\x1b",
    ] {
        assert_eq!(parse_path_token(no), None, "{no:?}");
    }
}

#[test]
fn parses_edge_forms() {
    for (input, want) in [
        ("src/a.rs:let", p("src/a.rs", None, None)),
        ("src/a.rs:3x", p("src/a.rs", None, None)),
        ("(src/a.cs(3,9)):", p("src/a.cs", Some(3), Some(9))),
        ("src/a.rs:99999999999", p("src/a.rs", None, None)),
        ("../..", p("../..", None, None)),
    ] {
        assert_eq!(parse_path_token(input), Some(want), "{input}");
    }
    // A8 needs a line number and a letter in the extension.
    for no in ["main.rs", ".rs:4", "main.:4", "main.rs(3,9)", ":42", ""] {
        assert_eq!(parse_path_token(no), None, "{no:?}");
    }
}

#[test]
fn split_position_only_cuts_a_trailing_position() {
    for (input, want) in [
        ("a b.txt:3", p("a b.txt", Some(3), None)),
        ("a:b.txt:3:4", p("a:b.txt", Some(3), Some(4))),
        ("a.cs(3,9)", p("a.cs", Some(3), Some(9))),
        ("README", p("README", None, None)),
        ("a.rs:12:let", p("a.rs:12:let", None, None)),
        ("notes (1)", p("notes (1)", None, None)),
        (":42", p(":42", None, None)),
    ] {
        assert_eq!(split_position(input), want, "{input}");
    }
}

#[test]
fn finds_python_traceback_line_number() {
    let line = r#"  File "app/x.py", line 12, in <module>"#;
    let col = line.find("app").unwrap();
    assert_eq!(path_at(line, col).unwrap().2, p("app/x.py", Some(12), None));
}

#[test]
fn path_at_reports_the_path_extent() {
    let line = "é see (src/a.rs:12:let) now";
    let col = line.find("a.rs").unwrap();
    let (start, end, path) = path_at(line, col).unwrap();
    assert_eq!(&line[start..end], "src/a.rs:12");
    assert_eq!(path, p("src/a.rs", Some(12), None));
    assert_eq!(path_at(line, line.find(" now").unwrap()), None);
    assert_eq!(path_at(line, line.len()), None);
    // `, line N` applies to quoted tokens only.
    assert_eq!(
        path_at("app/x.py, line 12", 0).unwrap().2,
        p("app/x.py", None, None)
    );
}

#[test]
fn resolves_absolute_tilde_relative_and_diff_prefix() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("src")).unwrap();
    std::fs::write(d.path().join("src/a.rs"), "x").unwrap();
    let want = canonical(&d.path().join("src/a.rs")).unwrap();
    for raw in [
        "src/a.rs",
        "a/src/a.rs",
        "b/src/a.rs",
        "~/src/a.rs",
        want.to_str().unwrap(),
    ] {
        assert_eq!(
            resolve(raw, Some(d.path()), Some(d.path())).unwrap(),
            want,
            "{raw}"
        );
    }
    assert_eq!(resolve("src/a.rs", None, None), Err(ResolveError::NoCwd));
    assert_eq!(
        resolve("src/nope.rs", Some(d.path()), None),
        Err(ResolveError::NotFound)
    );
    assert_eq!(
        resolve("", Some(d.path()), None),
        Err(ResolveError::NotFound)
    );
    assert_eq!(
        resolve("~/src/a.rs", Some(d.path()), None),
        Err(ResolveError::NotFound)
    );
}

#[cfg(unix)]
#[test]
fn dangling_symlink_is_not_found() {
    let d = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(d.path().join("gone"), d.path().join("l")).unwrap();
    assert_eq!(
        resolve("l", Some(d.path()), None),
        Err(ResolveError::NotFound)
    );
}

/// Asserts what a click on the first `at` in `line` finds.
fn click(line: &str, at: &str, want: Option<PathRef>) {
    let col = line.find(at).unwrap();
    let got = path_at(line, col).map(|(_, _, path)| path);
    assert_eq!(got, want, "{at:?} in {line:?}");
}

#[test]
fn position_must_touch_the_path() {
    for (input, want) in [
        ("src/a.rs:let:5", p("src/a.rs", None, None)),
        ("src/a.rs:foo(1,2)", p("src/a.rs", None, None)),
        ("src/cfg.rs:key:8080", p("src/cfg.rs", None, None)),
        ("src/a.rs:99999999999:5", p("src/a.rs", None, None)),
        ("src/a.rs:src/b.rs:9", p("src/a.rs", None, None)),
        ("\"src/a.rs\":12", p("src/a.rs", Some(12), None)),
        ("(src/a.rs):12:3", p("src/a.rs", Some(12), Some(3))),
        ("(src/a.rs):", p("src/a.rs", None, None)),
    ] {
        assert_eq!(parse_path_token(input), Some(want), "{input}");
    }
    for no in ["main.rs:x:5", "main.rs:foo(1,2)", "a.rs:99999999999:5"] {
        assert_eq!(parse_path_token(no), None, "{no}");
    }
}

#[test]
fn three_dots_are_not_a_directory() {
    for no in ["./...", "src/...", "(src/...),", "src/....", "./...:5"] {
        assert_eq!(parse_path_token(no), None, "{no}");
    }
    for (input, want) in [("src/a...", "src/a"), ("(src/..)", "src/..")] {
        assert_eq!(parse_path_token(input), Some(p(want, None, None)));
    }
}

#[test]
fn parses_wider_link_forms() {
    for (input, want) in [
        ("c++/a.h:3", p("c++/a.h", Some(3), None)),
        ("@types/node", p("@types/node", None, None)),
        ("app/[id]/page.tsx:3", p("app/[id]/page.tsx", Some(3), None)),
        ("[id]/page.tsx", p("[id]/page.tsx", None, None)),
        ("app/[id]", p("app/[id]", None, None)),
        ("[src/a.rs]", p("src/a.rs", None, None)),
        ("docs/größe.md", p("docs/größe.md", None, None)),
        ("größe.rs:3", p("größe.rs", Some(3), None)),
        ("`src/a.rs:12`,", p("src/a.rs", Some(12), None)),
        ("src/x.cpp(12):", p("src/x.cpp", Some(12), None)),
        ("com.x.Foo.bar(Bar.java:12)", p("Bar.java", Some(12), None)),
        (
            "java.base/java.lang.Thread.run(Thread.java:833)",
            p("Thread.java", Some(833), None),
        ),
    ] {
        assert_eq!(parse_path_token(input), Some(want), "{input}");
    }
    for no in [
        "git@host.com:org/repo.git",
        "me@host.com:22",
        "share/ls(1)",
        "x.f(12):",
        "src/\u{202e}a.rs",
    ] {
        assert_eq!(parse_path_token(no), None, "{no:?}");
    }
    assert_eq!(split_position("x.cpp(12)"), p("x.cpp(12)", None, None));
    // Canvas hints use the narrow check.
    for no in ["c++/a.h", "@types/node", "app/[id]/x", "docs/größe.md"] {
        assert!(!is_path_token(no), "{no}");
    }
}

#[test]
fn click_on_another_path_in_the_token_is_not_the_first_path() {
    let first = p("/usr/bin", None, None);
    click("/usr/bin:/usr/local/bin", "bin", Some(first));
    click("/usr/bin:/usr/local/bin", "local", None);
    let first = p("src/a.rs", Some(12), None);
    click("src/a.rs:12:src/b.rs:9", "a.rs", Some(first.clone()));
    click("src/a.rs:12:src/b.rs:9", "b.rs", None);
    click("src/a.rs:12:src/b.rs:9", "9", None);
    click("src/a.rs:12:lib.rs:9", "lib", None);
    click("src/a.rs:12:f(src/b.rs)", "b.rs", None);
    click("src/a.rs:12:let", "let", Some(first));
    let java = "java.base/java.lang.Thread.run(Thread.java:8)";
    click(java, "lang", None);
    click(
        "x.Foo.bar(Bar.java:8)",
        "Foo",
        Some(p("Bar.java", Some(8), None)),
    );
}

#[test]
fn traceback_takes_the_whole_quoted_path() {
    let line = r#"  File "/my dir/sub dir/x.py", line 12, in f"#;
    for at in ["my", " dir", "sub", "x.py", "\","] {
        click(line, at, Some(p("/my dir/sub dir/x.py", Some(12), None)));
    }
    let (start, end, _) = path_at(line, line.find("sub").unwrap()).unwrap();
    assert_eq!(&line[start..end], "/my dir/sub dir/x.py");
    let bare = r#"File "main.py", line 3"#;
    click(bare, "main", Some(p("main.py", Some(3), None)));
    click(bare, "File", None);
    click(r#"File "<stdin>", line 1"#, "stdin", None);
    click(r#"File "<frozen a/b c>", line 1"#, "a/b", None);
}

#[test]
fn resolve_keeps_stripped_prefixes_inside_their_base() {
    let d = tempfile::tempdir().unwrap();
    let (cwd, home) = (d.path().join("cwd"), d.path().join("home"));
    std::fs::create_dir_all(&cwd).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("secret"), "x").unwrap();
    let abs = canonical(&home.join("secret")).unwrap();
    let abs = abs.to_str().unwrap();
    for raw in [
        format!("a/{abs}"),
        format!("b//{abs}"),
        format!("~/{abs}"),
        "a/~/secret".into(),
        "a/".into(),
        "a//".into(),
    ] {
        assert_eq!(
            resolve(&raw, Some(&cwd), Some(&home)),
            Err(ResolveError::NotFound),
            "{raw}"
        );
    }
}

#[test]
fn diff_prefix_is_kept_when_that_entry_exists() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("x.rs"), "x").unwrap();
    std::fs::create_dir(d.path().join("a")).unwrap();
    std::fs::write(d.path().join("b"), "a file").unwrap();
    for raw in ["a/x.rs", "b/x.rs"] {
        assert_eq!(
            resolve(raw, Some(d.path()), None),
            Err(ResolveError::NotFound),
            "{raw}"
        );
    }
}

#[test]
fn windows_paths_count_on_windows_only() {
    let parse = |s: &str, windows| locate(s, windows).map(|(_, _, path)| path);
    for (input, want) in [
        (r"C:\src\a.rs:12:3", p(r"C:\src\a.rs", Some(12), Some(3))),
        ("C:/src/a.rs", p("C:/src/a.rs", None, None)),
        (r"src\x.cpp(12):", p(r"src\x.cpp", Some(12), None)),
        (r"..\a.rs", p(r"..\a.rs", None, None)),
    ] {
        assert_eq!(parse(input, true), Some(want), "{input}");
        assert_eq!(parse(input, false), None, "{input}");
    }
    for no in [r"\\host\share", "//host/share", r"/\host\x", r"\d+\w", "C:"] {
        assert_eq!(parse(no, true), None, "{no}");
    }
}

#[test]
fn network_paths_start_with_two_separators() {
    for yes in [
        "//host/x",
        r"\\host\x",
        r"/\host\x",
        r"\/host/x",
        r"\\?\C:\x",
    ] {
        assert!(is_network_path(yes), "{yes}");
    }
    for no in ["/etc//x", r"C:\\x", "a//x", "/", ""] {
        assert!(!is_network_path(no), "{no}");
    }
}

#[cfg(windows)]
#[test]
fn resolve_refuses_network_paths_and_embedded_drives() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("x");
    std::fs::write(&file, "x").unwrap();
    let file = file.to_str().unwrap();
    for raw in [
        "//localhost/c$".to_string(),
        r"\\localhost\c$".into(),
        format!(r"\\?\{file}"),
        format!("~/{file}"),
        format!("a/{file}"),
    ] {
        assert_eq!(
            resolve(&raw, Some(d.path()), Some(d.path())),
            Err(ResolveError::NotFound),
            "{raw}"
        );
    }
}
