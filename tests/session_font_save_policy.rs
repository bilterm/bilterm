//! A saved session carries a `[font]` table only after a runtime font change.

use bilterm::wm::WindowManager;

#[test]
fn session_file_has_a_font_table_only_after_a_runtime_change() {
    let mut wm = WindowManager::new_headless(24, 80);
    let fresh = toml::to_string_pretty(&wm.snapshot_session("s")).unwrap();
    assert!(!fresh.contains("[font]"), "{fresh}");
    wm.font_zoom_in();
    let changed = toml::to_string_pretty(&wm.snapshot_session("s")).unwrap();
    assert!(changed.contains("[font]"), "{changed}");
}
