//! `BILTERM_NO_BROWSER` stops `:open-path` app and reveal. One test only, so the environment
//! change cannot race another.

use bilterm::action::Action;
use bilterm::links::OpenHow;
use bilterm::wm::WindowManager;
use bilterm::wm::url_open::UrlOpenTarget;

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

    // Neither the launcher seam nor a local thin client may be used instead.
    let launched = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = launched.clone();
    wm.set_path_launcher(Some(Box::new(move |_, _| {
        count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    })));
    for client in [false, true] {
        if client {
            wm.set_url_open_target(UrlOpenTarget::Client { browsers: Vec::new(), can_open: true, local_files: true });
        }
        for how in [OpenHow::App, OpenHow::Reveal] {
            let action = Action::OpenPath { path: file.display().to_string(), line: None, col: None, how };
            let error = wm.apply_automation(action, None).unwrap_err();
            assert!(error.contains("BILTERM_NO_BROWSER"), "client {client} {how:?}: {error}");
        }
    }
    assert_eq!(launched.load(std::sync::atomic::Ordering::SeqCst), 0);
    assert!(wm.take_client_url_opens().is_empty());
}
