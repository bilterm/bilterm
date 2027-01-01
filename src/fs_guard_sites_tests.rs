//! Each user-influenced filesystem call on the main thread, with its path made to hang.
use super::testing::hang;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// A real directory that "stops answering", with something in it.
fn dead_dir() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = std::fs::canonicalize(dir.path()).unwrap();
    std::fs::create_dir(path.join(".git")).unwrap();
    std::fs::write(path.join("alpha.toml"), "").unwrap();
    (dir, path)
}

fn quick<T>(f: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let out = f();
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "took {:?}",
        start.elapsed()
    );
    out
}

#[cfg(unix)]
#[test]
fn a_pane_for_a_dead_directory_opens_at_home_and_keeps_the_wanted_directory() {
    let (_tmp, dead) = dead_dir();
    let _hang = hang(&dead);
    let cfg = crate::pty::PtyConfig {
        program: "/bin/sh".into(),
        cwd: Some(dead.clone()),
        ..Default::default()
    };
    let pane = quick(|| crate::pane::CompositePane::spawn(1, cfg).unwrap());
    let status = pane.status_message().unwrap_or_default().to_string();
    assert!(status.contains("is not responding; opened in"), "{status}");
    assert_ne!(pane.resolve_cwd(), dead);
    assert_eq!(pane.saved_cwd(), dead);
}

#[test]
fn completion_offers_nothing_for_a_dead_directory() {
    let (_tmp, dead) = dead_dir();
    let _hang = hang(&dead);
    let line = format!("cat {}/al", dead.display());
    let (_, _, out) =
        quick(|| crate::pane::completion::compute_completions(&line, line.len(), &dead));
    assert!(out.is_empty(), "{out:?}");
}

#[test]
fn theme_browse_of_a_dead_directory_says_so() {
    let (_tmp, dead) = dead_dir();
    let _hang = hang(&dead);
    let mut wm = crate::wm::WindowManager::new_headless(100, 30);
    quick(|| {
        crate::ui::file_browser::execute_theme_or_browser_command(
            &mut wm,
            &format!("browse {}/", dead.display()),
        )
    });
    let status = wm
        .active_pane()
        .status_message()
        .unwrap_or_default()
        .to_string();
    assert!(status.contains("is not responding"), "{status}");
}

#[test]
fn links_into_a_dead_directory_are_not_resolved() {
    let (_tmp, dead) = dead_dir();
    let _hang = hang(&dead);
    let file = dead.join("alpha.toml");
    let found = quick(|| crate::links::path::resolve(file.to_str().unwrap(), None, None));
    assert_eq!(found, Err(crate::links::path::ResolveError::NotResponding));
    let err = quick(|| crate::links::safety::inspect(&file)).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
}

#[test]
fn directory_questions_about_a_dead_directory_give_up() {
    let (_tmp, dead) = dead_dir();
    let _hang = hang(&dead);
    let err = quick(|| crate::wm::quick_terminal::validate_local_dir(dead.to_str().unwrap()))
        .unwrap_err();
    assert!(err.contains("not responding"), "{err}");
    assert_eq!(
        quick(|| crate::wm::quick_terminal::git_repo_root(&dead)),
        None
    );
    assert!(
        quick(|| crate::swarm::ops::repo_root(&dead))
            .unwrap_err()
            .to_string()
            .contains("not responding")
    );
    assert!(
        quick(|| crate::editor::io::load(&dead.join("alpha.toml")))
            .unwrap_err()
            .contains("not responding")
    );
    assert_eq!(
        quick(|| crate::editor::io::stat_stamp(&dead.join("alpha.toml"))),
        None
    );
    assert!(
        quick(|| crate::ui::theme_import::load_open_theme_file(&dead.join("alpha.toml"))).is_err()
    );
    assert!(
        quick(|| crate::pane::typography::register_custom_font_file(&dead.join("a.ttf")))
            .unwrap_err()
            .contains("not responding")
    );
    assert!(
        quick(|| crate::pane::typography::scan_and_register_fonts_dir(Path::new(&dead))).is_empty()
    );
}
