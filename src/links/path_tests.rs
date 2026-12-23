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
