use crate::action::Action;
use crate::colon_command::parse_colon_command;
use crate::links::OpenHow;
use crate::wm::WindowManager;

const OPENING: [OpenHow; 6] = [OpenHow::Default, OpenHow::Editor, OpenHow::Pager, OpenHow::App, OpenHow::Reveal, OpenHow::NewPaneHere];

fn op(path: &str, how: OpenHow) -> Action { Action::OpenPath { path: path.into(), line: None, col: None, how } }

#[test]
fn parses_open_path_and_round_trips() {
    assert_eq!(parse_colon_command(":open-path src/a.rs:4:2 pager"),
        Some(Ok(Action::OpenPath { path: "src/a.rs".into(), line: Some(4), col: Some(2), how: OpenHow::Pager })));
    assert_eq!(parse_colon_command(":open-path my notes.md"), Some(Ok(op("my notes.md", OpenHow::Default))));
    for how in OPENING.into_iter().chain([OpenHow::Copy, OpenHow::Insert]) {
        for path in ["/w/a.rs", "/w/two  spaces.md", "copy"] {
            let a = op(path, how);
            assert_eq!(parse_colon_command(&a.colon_form_or_summary()), Some(Ok(a.clone())));
        }
    }
    assert!(matches!(parse_colon_command(":open-path"), Some(Err(_))));
    assert!(matches!(parse_colon_command(":open-path copy"), Some(Err(_))));
}

#[test]
fn copy_and_insert_quote_but_never_submit() {
    let mut wm = WindowManager::new_headless(24, 80);
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("a b.txt"), "x").unwrap();
    wm.active_pane_mut().set_tracked_cwd(Some(d.path().to_path_buf()));
    wm.apply(op("a b.txt", OpenHow::Insert)).unwrap();
    let text = wm.active_pane().prompt().text();
    assert!(text.contains("a b.txt'"), "{text}");
    assert!(!text.contains('\n'));
    wm.apply_automation(op("a b.txt", OpenHow::Copy), None).unwrap();
    assert!(wm.take_command_data().unwrap().contains("\"ok\":true"));
}

#[test]
fn insert_on_a_directory_is_a_cd() {
    let mut wm = WindowManager::new_headless(24, 80);
    let d = tempfile::tempdir().unwrap();
    wm.apply_automation(op(d.path().to_str().unwrap(), OpenHow::Insert), None).unwrap();
    let text = wm.active_pane().prompt().text();
    assert!(text.starts_with("cd ") && text.ends_with(' '), "{text:?}");
}

#[test]
fn bad_paths_reach_api_callers_as_errors() {
    let mut wm = WindowManager::new_headless(24, 80);
    let e = wm.apply_automation(op("/w/a\nrm -rf x", OpenHow::Insert), None).unwrap_err();
    assert!(e.contains("control"), "{e}");
    let e = wm.apply_automation(op("/no/such/file", OpenHow::Copy), None).unwrap_err();
    assert!(e.contains("no such"), "{e}");
    wm.active_pane_mut().set_tracked_cwd(None);
    if wm.active_pane().known_cwd().is_none() {
        let e = wm.apply_automation(op("Cargo.toml", OpenHow::Copy), None).unwrap_err();
        assert!(e.contains("working directory"), "{e}");
    }
    assert!(wm.active_pane().prompt().text().is_empty());
}

#[cfg(unix)]
#[test]
fn a_resolved_name_with_a_newline_is_not_inserted() {
    let mut wm = WindowManager::new_headless(24, 80);
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("a\nb"), "x").unwrap();
    std::os::unix::fs::symlink(d.path().join("a\nb"), d.path().join("link")).unwrap();
    let link = d.path().join("link");
    let e = wm.apply_automation(op(link.to_str().unwrap(), OpenHow::Insert), None).unwrap_err();
    assert!(e.contains("control"), "{e}");
    assert!(wm.active_pane().prompt().text().is_empty());
}

#[test]
fn remote_pane_allows_only_copy_and_insert_without_touching_the_local_file() {
    let mut wm = WindowManager::new_headless(24, 80);
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("a.txt");
    std::fs::write(&f, "x").unwrap();
    wm.active_pane_mut().set_remote_target(Some("u@box".into()));
    let before = wm.pane_count();
    for how in OPENING {
        let e = wm.apply_automation(op(f.to_str().unwrap(), how), None).unwrap_err();
        assert!(e.contains("remote"), "{how:?}: {e}");
    }
    assert_eq!(wm.pane_count(), before);
    // Copy works for a path that does not exist locally: proof it is not stat'ed
    wm.apply_automation(op("/no/such/remote/file", OpenHow::Copy), None).unwrap();
    wm.apply_automation(op("~/my file", OpenHow::Insert), None).unwrap();
    assert_eq!(wm.active_pane().prompt().text(), "~/'my file'");
}

#[test]
fn api_callers_may_only_copy_and_insert_without_the_write_gate() {
    let mut wm = WindowManager::new_headless(24, 80);
    for how in OPENING {
        assert!(wm.config_write_denied(&op("/w/a", how)).is_some(), "{how:?}");
    }
    for how in [OpenHow::Copy, OpenHow::Insert] {
        assert!(wm.config_write_denied(&op("/w/a", how)).is_none());
    }
    wm.config_mut().api.allow_config_write = true;
    assert!(wm.config_write_denied(&op("/w/a", OpenHow::App)).is_none());
}
