use std::path::{Path, PathBuf};

use super::program_pane_config;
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

#[test]
fn unknown_cwd_is_not_guessed_from_the_bilterm_process() {
    let mut wm = WindowManager::new_headless(24, 80);
    assert_eq!(wm.active_pane().known_cwd(), None);
    let e = wm.apply_automation(op("Cargo.toml", OpenHow::Copy), None).unwrap_err();
    assert!(e.contains("working directory"), "{e}");
}

/// A headless manager with fixed editor and pager, and a temp dir for files.
fn opening() -> (WindowManager, tempfile::TempDir) {
    let mut wm = WindowManager::new_headless(50, 200);
    wm.config_mut().links.editor = "vim".into();
    wm.config_mut().links.pager = "less".into();
    (wm, tempfile::tempdir().unwrap())
}

fn file(d: &Path, name: &str, body: &[u8]) -> PathBuf {
    let p = d.join(name);
    std::fs::write(&p, body).unwrap();
    crate::links::path::canonical(&p).unwrap()
}

fn open(wm: &mut WindowManager, path: &Path, line: Option<u32>, how: OpenHow) -> Result<String, String> {
    wm.apply_automation(Action::OpenPath { path: path.display().to_string(), line, col: None, how }, None)?;
    Ok(wm.take_command_data().unwrap())
}

#[test]
fn editor_and_pager_open_program_panes_with_argv_and_parent_cwd() {
    let (mut wm, d) = opening();
    let full = file(d.path(), "a.rs", b"x\n");
    for (how, prog) in [(OpenHow::Editor, "vim"), (OpenHow::Pager, "less")] {
        let before = wm.pane_count();
        wm.apply(Action::OpenPath { path: full.display().to_string(), line: Some(3), col: None, how }).unwrap();
        assert_eq!(wm.pane_count(), before + 1);
        let data = wm.take_command_data().unwrap();
        assert!(data.contains(&format!("\"argv\":[\"{prog}\",\"+3\"")), "{data}");
    }
}

#[test]
fn program_pane_config_is_argv_without_a_shell() {
    let c = program_pane_config(vec!["vim".into(), "+3".into(), "/w/a b;rm".into()], PathBuf::from("/w"), 24, 80);
    assert_eq!((c.program.as_str(), c.args.as_slice()), ("vim", ["+3".to_string(), "/w/a b;rm".to_string()].as_slice()));
    assert_eq!(c.cwd.as_deref(), Some(Path::new("/w")));
}

#[test]
fn builtin_editor_opens_the_file_at_the_line() {
    let (mut wm, d) = opening();
    wm.config_mut().links.editor = "builtin".into();
    let full = file(d.path(), "a.txt", b"one\ntwo\nthree\n");
    assert!(wm.editor_pane_ids().is_empty());
    open(&mut wm, &full, Some(3), OpenHow::Editor).unwrap();
    let ids = wm.editor_pane_ids();
    assert_eq!(ids.len(), 1);
    let ed = wm.pane(ids[0]).unwrap().editor().unwrap();
    assert_eq!(ed.buf.cursor.line, 2);
    assert_eq!(ed.path.as_deref(), Some(full.as_path()));
}

#[test]
fn builtin_editor_keeps_api_callers_inside_the_workspace() {
    let (mut wm, d) = opening();
    wm.config_mut().links.editor = "builtin".into();
    wm.config_mut().api.allow_config_write = true;
    let outside = file(d.path(), "a.txt", b"x\n");
    let root = tempfile::tempdir().unwrap();
    wm.active_pane_mut().set_tracked_cwd(Some(root.path().to_path_buf()));
    let e = wm.apply_automation(op(outside.to_str().unwrap(), OpenHow::Editor), Some(root.path())).unwrap_err();
    assert!(e.contains("API callers"), "{e}");
    assert!(wm.editor_pane_ids().is_empty());
}

#[test]
fn default_verb_is_editor_for_text_pager_for_binary_new_pane_for_dir() {
    let (mut wm, d) = opening();
    let text = file(d.path(), "a.txt", b"x\n");
    let binary = file(d.path(), "n.dat", b"a\0b");
    let data = open(&mut wm, &text, None, OpenHow::Default).unwrap();
    assert!(data.contains("\"argv\":[\"vim\""), "{data}");
    let data = open(&mut wm, &binary, None, OpenHow::Default).unwrap();
    assert!(data.contains("\"argv\":[\"less\""), "{data}");
    let before = wm.pane_count();
    let data = open(&mut wm, d.path(), None, OpenHow::Default).unwrap();
    assert!(!data.contains("argv"), "{data}");
    assert_eq!(wm.pane_count(), before + 1);
    // the other verbs are refused by class
    let e = open(&mut wm, &binary, None, OpenHow::Editor).unwrap_err();
    assert!(e.contains("binary"), "{e}");
    let e = open(&mut wm, d.path(), None, OpenHow::Pager).unwrap_err();
    assert!(e.contains("directory"), "{e}");
    let e = open(&mut wm, &text, None, OpenHow::NewPaneHere).unwrap_err();
    assert!(e.contains("text file"), "{e}");
    assert_eq!(wm.pane_count(), before + 1);
}

#[test]
fn launchable_text_opens_in_editor_but_launchable_binary_and_special_do_not() {
    let (mut wm, d) = opening();
    let script = file(d.path(), "x.sh", b"echo\n");
    let blob = file(d.path(), "x.bin", b"a\0b");
    let data = open(&mut wm, &script, None, OpenHow::Editor).unwrap();
    assert!(data.contains("\"argv\":[\"vim\""), "{data}");
    let before = wm.pane_count();
    let mut refused = vec![(blob, "extension .bin")];
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let fifo = d.path().join("pipe");
        let name = std::ffi::CString::new(fifo.as_os_str().as_bytes()).unwrap();
        // SAFETY: `name` is a NUL-terminated string that outlives the call.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        refused.push((crate::links::path::canonical(&fifo).unwrap(), "special file"));
    }
    for (path, rule) in refused {
        for how in [OpenHow::Default, OpenHow::Editor, OpenHow::Pager, OpenHow::NewPaneHere] {
            let e = open(&mut wm, &path, None, how).unwrap_err();
            assert!(e.contains(rule), "{how:?}: {e}");
        }
    }
    assert_eq!(wm.pane_count(), before);
}
