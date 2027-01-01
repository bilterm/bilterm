use std::path::{Path, PathBuf};

use super::{Shell, opener_can_take, path_command, program_pane_config, shell_quote};
use crate::wm::link_menu::{LinkMenuItem, LinkMenuOp};
use crate::ext_browser::OpenerPlatform;
use crate::action::Action;
use crate::colon_command::parse_colon_command;
use crate::links::OpenHow;
use crate::wm::WindowManager;
use crate::wm::url_open::UrlOpenTarget;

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
fn remote_ssh_pane_opens_editor_and_pager_remotely_and_refuses_local_verbs() {
    let mut wm = WindowManager::new_headless(24, 80);
    wm.config_mut().links.editor = "vim".into();
    wm.config_mut().links.pager = "less".into();
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("a.txt");
    std::fs::write(&f, "x").unwrap();
    wm.active_pane_mut().set_remote_target(Some("u@box".into()));
    let before = wm.pane_count();
    for how in [OpenHow::App, OpenHow::Reveal, OpenHow::NewPaneHere] {
        let e = wm.apply_automation(op(f.to_str().unwrap(), how), None).unwrap_err();
        assert!(e.contains("remote"), "{how:?}: {e}");
    }
    assert_eq!(wm.pane_count(), before);
    // Remote editor opens a new ssh pane without touching the local file.
    wm.apply_automation(op("/no/such/remote/file", OpenHow::Editor), None).unwrap();
    assert_eq!(wm.pane_count(), before + 1);
    let data = wm.take_command_data().unwrap();
    assert!(data.contains("\"argv\":[\"ssh\"") && data.contains("u@box") && data.contains("'/no/such/remote/file'"), "{data}");
    // Focus back on original ssh pane for copy/insert checks.
    wm.focus_and_raise(1);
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

#[test]
fn app_command_per_platform() {
    use OpenerPlatform::*;
    let f = Path::new("/w/d/a.txt");
    assert_eq!(path_command(Linux, f, false), ("xdg-open".into(), vec!["/w/d/a.txt".into()]));
    assert_eq!(path_command(Linux, f, true), ("xdg-open".into(), vec!["/w/d".into()]));
    assert_eq!(path_command(MacOs, f, false), ("open".into(), vec!["/w/d/a.txt".into()]));
    assert_eq!(path_command(MacOs, f, true), ("open".into(), vec!["-R".into(), "/w/d/a.txt".into()]));
    assert_eq!(path_command(Windows, f, false), ("explorer".into(), vec!["/w/d/a.txt".into()]));
    assert_eq!(path_command(Windows, f, true), ("explorer".into(), vec!["/select,/w/d/a.txt".into()]));
    // explorer splits its command line at these, so it could open another file than the checked one
    for bad in ["C:/w/x.exe,a.txt", "C:/w/x.exe=a.txt"] {
        assert!(!opener_can_take(Windows, bad), "{bad}");
        assert!(opener_can_take(Linux, bad), "{bad}");
    }
}

type Launches = std::sync::Arc<std::sync::Mutex<Vec<(String, Vec<String>)>>>;

fn record_launches(wm: &mut WindowManager) -> Launches {
    let log = Launches::default();
    let sink = log.clone();
    wm.set_path_launcher(Some(Box::new(move |program, args| {
        sink.lock().unwrap().push((program.to_string(), args.to_vec()));
        Ok(())
    })));
    log
}

#[cfg(unix)]
#[test]
fn launchable_and_special_never_reach_the_path_launcher() {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::PermissionsExt;
    let (mut wm, d) = opening();
    let log = record_launches(&mut wm);
    let desktop = file(d.path(), "x.desktop", b"[Desktop Entry]\n");
    let exec = file(d.path(), "tool", b"data\n");
    std::fs::set_permissions(&exec, std::fs::Permissions::from_mode(0o755)).unwrap();
    file(d.path(), "x.sh", b"echo\n");
    let link = d.path().join("notes.txt");
    std::os::unix::fs::symlink(d.path().join("x.sh"), &link).unwrap();
    let fifo = d.path().join("pipe");
    let name = std::ffi::CString::new(fifo.as_os_str().as_bytes()).unwrap();
    // SAFETY: `name` is a NUL-terminated string that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let cases = [(desktop, "extension .desktop"), (exec, "executable bit"), (link, "extension .sh"), (fifo, "special file")];
    for (path, rule) in cases {
        for how in [OpenHow::App, OpenHow::Reveal] {
            let e = open(&mut wm, &path, None, how).unwrap_err();
            assert!(e.contains(rule), "{how:?}: {e}");
        }
    }
    assert!(log.lock().unwrap().is_empty());
    let text = file(d.path(), "a.txt", b"x\n");
    open(&mut wm, &text, None, OpenHow::App).unwrap();
    let launched = log.lock().unwrap().clone();
    assert_eq!(launched.len(), 1);
    assert!(launched[0].0 == "xdg-open" || launched[0].0 == "open", "{launched:?}");
    assert_eq!(launched[0].1, [text.display().to_string()]);
    let e = open(&mut wm, d.path(), None, OpenHow::App).unwrap_err();
    assert!(e.contains("use reveal"), "{e}");
    assert_eq!(log.lock().unwrap().len(), 1);
}

#[test]
fn local_thin_client_gets_a_file_url_and_remote_client_is_refused() {
    let (mut wm, d) = opening();
    let log = record_launches(&mut wm);
    let text = file(d.path(), "a.txt", b"x\n");
    let client = |local_files| UrlOpenTarget::Client { browsers: Vec::new(), can_open: true, local_files };
    wm.set_url_open_target(client(true));
    for (how, target) in [(OpenHow::App, text.as_path()), (OpenHow::Reveal, text.parent().unwrap())] {
        open(&mut wm, &text, None, how).unwrap();
        let queued = wm.take_client_url_opens();
        assert_eq!(queued.len(), 1);
        assert_eq!(queued[0].url, crate::links::fileurl::file_url_for(target));
        assert!(queued[0].url.starts_with("file://"));
    }
    wm.set_url_open_target(client(false));
    for how in [OpenHow::App, OpenHow::Reveal] {
        let e = open(&mut wm, &text, None, how).unwrap_err();
        assert!(e.contains("local client"), "{e}");
    }
    assert!(wm.take_client_url_opens().is_empty());
    assert!(log.lock().unwrap().is_empty());
}

// -- Hardening --

const UNSAFE: &str = "cannot be quoted safely";

/// `(name, local Unix result, remote result)`; `None` is a refusal.
const HOSTILE: [(&str, Option<&str>, Option<&str>); 12] = [
    (r"a\';id;#", None, None),
    ("a'b", None, None),
    ("a b", Some("'a b'"), Some("'a b'")),
    ("$(id)", Some("'$(id)'"), None),
    ("`id`", Some("'`id`'"), None),
    ("a&calc&.txt", Some("'a&calc&.txt'"), None),
    ("a;b", Some("'a;b'"), None),
    ("a!b", None, None),
    ("~/a b", Some("~/'a b'"), Some("~/'a b'")),
    ("-rf", Some("-rf"), Some("-rf")),
    ("café.txt", Some("café.txt"), Some("café.txt")),
    ("a\u{2019};id", None, None),
];

#[test]
fn hostile_names_are_quoted_for_every_shell_or_refused() {
    for (name, posix, remote) in HOSTILE {
        for (shell, want) in [(Shell::Posix, posix), (Shell::Remote, remote)] {
            match (shell_quote(name, shell), want) {
                (Ok(got), Some(want)) => assert_eq!(got, want, "{shell:?} {name}"),
                (Err(e), None) => assert!(e.contains(UNSAFE) && e.contains("copy"), "{e}"),
                (got, want) => panic!("{shell:?} {name}: {got:?}, want {want:?}"),
            }
        }
    }
    let win = |n| shell_quote(n, Shell::Windows).ok();
    assert_eq!(win(r"C:\w\a.txt").as_deref(), Some(r"C:\w\a.txt"));
    assert_eq!(win(r"C:\my dir\a,b").as_deref(), Some(r#""C:\my dir\a,b""#));
    for bad in ["a&calc&.txt", "%PATH%", "a\"b", "a'b", "$(id)", "`id`", "a!b", "a;b", "a^b"] {
        assert_eq!(win(bad), None, "{bad}");
    }
}

#[test]
fn a_remote_insert_is_exact_or_refused() {
    for (name, _, remote) in HOSTILE {
        let mut wm = WindowManager::new_headless(24, 80);
        wm.active_pane_mut().set_remote_target(Some("u@box".into()));
        let result = wm.apply_automation(op(name, OpenHow::Insert), None);
        assert_eq!(result.is_ok(), remote.is_some(), "{name}: {result:?}");
        assert_eq!(wm.active_pane().prompt().text(), remote.unwrap_or(""), "{name}");
    }
}

#[cfg(unix)]
#[test]
fn a_local_insert_and_cd_are_exact_or_refused() {
    let d = tempfile::tempdir().unwrap();
    let root = crate::links::path::canonical(d.path()).unwrap();
    for (i, (name, posix, _)) in HOSTILE.iter().enumerate() {
        if name.contains('/') {
            continue;
        }
        for dir in [false, true] {
            let parent = root.join(format!("{i}-{dir}"));
            std::fs::create_dir(&parent).unwrap();
            let p = parent.join(name);
            match dir {
                true => std::fs::create_dir(&p).unwrap(),
                false => std::fs::write(&p, "x").unwrap(),
            }
            let mut wm = WindowManager::new_headless(24, 200);
            let result = wm.apply_automation(op(p.to_str().unwrap(), OpenHow::Insert), None);
            let want = posix.map(|_| {
                let full = p.to_str().unwrap();
                let plain = full.chars().all(|c| c.is_alphanumeric() || "/._~-".contains(c));
                let q = if plain { full.to_string() } else { format!("'{full}'") };
                if dir { format!("cd {q} ") } else { q }
            });
            assert_eq!(result.is_ok(), want.is_some(), "{name}: {result:?}");
            let typed = wm.active_pane().prompt().text();
            assert!(!typed.contains('\n'));
            assert_eq!(typed, want.unwrap_or_default(), "{name}");
        }
    }
}

#[test]
fn insert_is_refused_on_the_alternate_screen() {
    let mut wm = WindowManager::new_headless(24, 80);
    wm.active_pane_mut().set_remote_target(Some("u@box".into()));
    wm.active_pane_mut().process_pty_output(b"\x1b[?1049h");
    let e = wm.apply_automation(op("/w/a", OpenHow::Insert), None).unwrap_err();
    assert!(e.contains("a full-screen program is running, use copy"), "{e}");
    assert!(wm.active_pane().prompt().text().is_empty());
    wm.active_pane_mut().process_pty_output(b"\x1b[?1049l");
    wm.active_pane_mut().set_prompt_mode(crate::pane::PromptMode::RegularTerminal);
    wm.apply_automation(op("/w/a", OpenHow::Insert), None).unwrap();
}

#[test]
fn an_api_caller_without_the_write_gate_learns_nothing_about_host_files() {
    let (mut wm, d) = opening();
    let confine = d.path().to_path_buf();
    let full = file(d.path(), "a.txt", b"x\n");
    wm.apply_automation(op("/no/such/file", OpenHow::Copy), Some(&confine)).unwrap();
    assert!(wm.take_command_data().unwrap().contains("\"path\":\"/no/such/file\""));
    assert_eq!(wm.active_pane().prompt().yank_buffer, "/no/such/file");
    wm.apply_automation(op("/no/such/file", OpenHow::Insert), Some(&confine)).unwrap();
    assert_eq!(wm.active_pane().prompt().text(), "/no/such/file");
    for target in [full.display().to_string(), "/no/such/file".to_string()] {
        // No menu, and the refusal is the same whether or not the file exists.
        let open = Action::LinkMenu(LinkMenuOp::Open { target: Some(target.clone()), at: None });
        let e = wm.apply_automation(open, Some(&confine)).unwrap_err();
        assert!(e.contains("link menu") && e.contains("allow_config_write"), "{target}: {e}");
        assert!(wm.link_menu().is_none());
    }
    // With the write gate the file is inspected as for a person.
    wm.config_mut().api.allow_config_write = true;
    let e = wm.apply_automation(op("/no/such/file", OpenHow::Copy), Some(&confine)).unwrap_err();
    assert!(e.contains("no such"), "{e}");
}

#[test]
fn every_opening_route_is_refused_over_the_api_by_default() {
    let (mut wm, d) = opening();
    let confine = d.path().to_path_buf();
    let full = file(d.path(), "a.txt", b"x\n");
    wm.apply(Action::LinkMenu(LinkMenuOp::Open { target: Some(full.display().to_string()), at: None })).unwrap();
    let before = wm.pane_count();
    let mut actions: Vec<Action> = OPENING.into_iter().map(|how| op(full.to_str().unwrap(), how)).collect();
    actions.push(Action::OpenUrl { url: Some(crate::links::fileurl::file_url_for(&full)), browser: None });
    actions.push(Action::LinkMenu(LinkMenuOp::Pick(Some(0))));
    for action in actions {
        let e = wm.apply_automation(action.clone(), Some(&confine)).unwrap_err();
        assert!(e.contains("allow_config_write"), "{action:?}: {e}");
    }
    assert_eq!(wm.pane_count(), before);
}

#[test]
fn a_program_that_cannot_start_leaves_panes_and_focus_as_they_were() {
    let (mut wm, d) = opening();
    let full = file(d.path(), "a.txt", b"x\n");
    wm.apply_automation(op(d.path().to_str().unwrap(), OpenHow::NewPaneHere), None).unwrap();
    // Programs are now really started, as on a session host.
    wm.host_ptys = true;
    let (count, focus) = (wm.pane_count(), wm.active_pane_id());
    for (editor, named) in [("/no/such/editor", "/no/such/editor"), ("bilterm-no-such-editor", "not found in PATH")] {
        wm.config_mut().links.editor = editor.into();
        let e = wm.apply_automation(op(full.to_str().unwrap(), OpenHow::Editor), None).unwrap_err();
        assert!(e.contains("cannot start") && e.contains(named), "{e}");
        assert_eq!((wm.pane_count(), wm.active_pane_id()), (count, focus));
    }
}

#[cfg(unix)]
#[test]
fn hx_is_not_given_a_file_named_like_a_position() {
    let (mut wm, d) = opening();
    wm.config_mut().links.editor = "hx".into();
    let odd = file(d.path(), "log:12", b"x\n");
    let before = wm.pane_count();
    let action = op(odd.to_str().unwrap(), OpenHow::Editor);
    // The `:open-path` parser would read the suffix too, so the action carries the name whole.
    let e = wm.apply_automation(action, None).unwrap_err();
    assert!(e.contains("pager"), "{e}");
    assert_eq!(wm.pane_count(), before);
}

#[test]
fn batch_file_editors_and_pagers_are_not_given_a_name_cmd_would_read() {
    let (mut wm, d) = opening();
    wm.config_mut().links.editor = "ed.cmd".into();
    wm.config_mut().links.pager = "pg.BAT".into();
    let odd = file(d.path(), "a&calc&.txt", b"x\n");
    let before = wm.pane_count();
    for how in [OpenHow::Editor, OpenHow::Pager] {
        let e = open(&mut wm, &odd, None, how).unwrap_err();
        assert!(e.contains("batch file"), "{how:?}: {e}");
    }
    assert_eq!(wm.pane_count(), before);
    let plain = file(d.path(), "a.txt", b"x\n");
    open(&mut wm, &plain, None, OpenHow::Editor).unwrap();
    assert_eq!(wm.pane_count(), before + 1);
}

#[test]
fn a_path_menu_in_the_quick_terminal_inserts_there() {
    let (mut wm, d) = opening();
    let full = file(d.path(), "a.txt", b"x\n");
    wm.toggle_quick_terminal();
    assert!(wm.is_quick_terminal_visible());
    wm.apply(Action::LinkMenu(LinkMenuOp::Open { target: Some(full.display().to_string()), at: None })).unwrap();
    let menu = wm.link_menu().expect("menu open");
    assert_eq!(menu.pane, 0);
    let row = menu.items.iter().position(|i| *i == LinkMenuItem::Path(OpenHow::Insert)).unwrap();
    wm.apply(Action::LinkMenu(LinkMenuOp::Pick(Some(row)))).unwrap();
    let typed = wm.quick_terminal().pane.prompt().text();
    assert!(typed.contains("a.txt"), "{typed:?}");
    assert!(wm.panes().values().all(|p| p.prompt().text().is_empty()));
}
