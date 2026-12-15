//! A native GUI loop turns SIGHUP/SIGTERM into a quit, so the workspace is dropped and its
//! terminals are handed to a keeper instead of the process dying under them. No window is opened.
#![cfg(unix)]

mod common;

use std::time::{Duration, Instant};

use bilterm::app::App;
use bilterm::pane::CompositePane;

#[test]
fn a_shutdown_signal_makes_the_gui_loop_quit() {
    let rt_dir = common::short_root().join(format!("bt-guisig-{}", bilterm::secure_fs::unique_suffix()));
    bilterm::secure_fs::create_private_dir_all(&rt_dir).unwrap();
    // SAFETY: the only test in this binary; set before any other thread reads the environment.
    unsafe {
        std::env::set_var("BILTERM_RUNTIME_DIR", &rt_dir);
        std::env::set_var("XDG_RUNTIME_DIR", &rt_dir);
    }
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    let _enter = runtime.enter();
    let mut app = App::new(CompositePane::new_headless(1, 24, 80));
    let mut live = app.start_gui_live();
    // A second loop with the quit confirmation already open: the signal does not wait for it.
    let mut asking = App::new(CompositePane::new_headless(1, 24, 80));
    let mut asking_live = asking.start_gui_live();
    asking.request_quit_from_user();
    assert!(asking.wm.quit_confirm().is_some() && !asking.should_exit());
    std::thread::sleep(Duration::from_millis(300)); // let the handlers register
    app.pump_gui_live(&mut live);
    assert!(!app.should_exit());

    // SAFETY: signals this process only, after its handler is installed.
    unsafe { libc::raise(libc::SIGHUP) };
    let end = Instant::now() + Duration::from_secs(10);
    while !app.should_exit() {
        assert!(Instant::now() < end, "the signal did not quit the GUI loop");
        std::thread::sleep(Duration::from_millis(20));
        app.pump_gui_live(&mut live);
    }
    assert!(app.wm.quit_confirm().is_none(), "a signal never asks");
    while !asking.should_exit() {
        assert!(Instant::now() < end, "the open confirmation held up the signal");
        std::thread::sleep(Duration::from_millis(20));
        asking.pump_gui_live(&mut asking_live);
    }
    let _ = std::fs::remove_dir_all(&rt_dir);
}
