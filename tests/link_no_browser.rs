//! `BILTERM_NO_BROWSER` stops `:open-path` app and reveal. One test only, so the environment
//! change cannot race another.

use bilterm::action::Action;
use bilterm::links::OpenHow;
use bilterm::wm::WindowManager;

#[test]
fn no_browser_variable_stops_app_and_reveal() {
    // SAFETY: the only test in this binary, and no thread has been started yet.
    unsafe { std::env::set_var("BILTERM_NO_BROWSER", "1") };
    let mut wm = WindowManager::new_headless(24, 80);
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.txt");
    std::fs::write(&file, "x\n").unwrap();
    for how in [OpenHow::App, OpenHow::Reveal] {
        let action = Action::OpenPath { path: file.display().to_string(), line: None, col: None, how };
        let error = wm.apply_automation(action, None).unwrap_err();
        assert!(error.contains("BILTERM_NO_BROWSER"), "{how:?}: {error}");
    }
}
