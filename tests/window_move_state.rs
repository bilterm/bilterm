//! Window numbers are only unique inside one session: state keyed by them (queued prompts, pane
//! mail, agent names) must stay with its window across session switches and moves, and a moved
//! window must always be placed in the target's layout.

use std::sync::Mutex;
use std::time::Instant;

use bilterm::wm::split_tree::SplitDirection;
use bilterm::wm::WindowManager;

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn isolated<T>(f: impl FnOnce(WindowManager) -> T) -> T {
    let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    unsafe {
        std::env::set_var("XDG_CONFIG_HOME", dir.path());
        std::env::set_var("XDG_STATE_HOME", dir.path());
    }
    let mut wm = WindowManager::new_headless(24, 80);
    wm.config_mut().session_dir = Some(dir.path().join("sessions").to_string_lossy().into_owned());
    f(wm)
}

/// Sessions "default" and "b", each with windows 1 and 2; "default" is active on return.
fn two_sessions(wm: &mut WindowManager) {
    wm.split_focused(SplitDirection::Vertical).unwrap();
    wm.create_new_session(Some("b"), false).unwrap();
    wm.split_focused(SplitDirection::Vertical).unwrap();
    assert_eq!(wm.pane_count(), 2);
    wm.switch_to_session_preserving_panes("default").unwrap();
}

fn switch(wm: &mut WindowManager, name: &str) {
    wm.switch_to_session_preserving_panes(name).unwrap();
    wm.sync_pane_names();
}

fn name_of(wm: &WindowManager, id: usize) -> String {
    wm.agent_mail().name_for_pane(id).expect("window has a mail name").to_string()
}

#[test]
fn creating_a_session_keeps_the_prompts_of_the_one_left_behind() {
    isolated(|mut wm| {
        two_sessions(&mut wm);
        wm.prompt_queue_mut().enqueue(2, "waits").unwrap();
        wm.create_new_session(Some("fresh"), false).unwrap();
        assert!(wm.prompt_queue().items(2).is_empty());
        switch(&mut wm, "default");
        assert_eq!(wm.prompt_queue().items(2), vec!["waits"]);
    });
}

#[test]
fn switching_sessions_keeps_prompts_and_names_with_their_window() {
    isolated(|mut wm| {
        two_sessions(&mut wm);
        wm.sync_pane_names();
        let mine = name_of(&wm, 2);
        wm.prompt_queue_mut().enqueue(2, "for default").unwrap();
        wm.note_pane_message(2, "bob", Instant::now());

        switch(&mut wm, "b");
        assert!(wm.prompt_queue().items(2).is_empty(), "b's window 2 got default's prompt");
        assert!(wm.pane_mail_view(2, Instant::now()).is_none(), "b's window 2 got default's mail");
        assert_ne!(name_of(&wm, 2), mine, "b's window 2 took default's agent name");

        switch(&mut wm, "default");
        assert_eq!(wm.prompt_queue().items(2), vec!["for default"]);
        assert!(wm.pane_mail_view(2, Instant::now()).is_some());
        assert_eq!(name_of(&wm, 2), mine);
    });
}

#[test]
fn moved_window_takes_its_state_to_its_new_number() {
    isolated(|mut wm| {
        two_sessions(&mut wm);
        wm.sync_pane_names();
        let moved = name_of(&wm, 2);
        wm.prompt_queue_mut().enqueue(2, "travels").unwrap();
        wm.note_pane_message(2, "bob", Instant::now());

        // Window 2 is taken in "b", so the moved one lands as 3.
        wm.move_window_to_session(Some(2), "b", false).unwrap();
        wm.sync_pane_names();
        assert!(wm.prompt_queue().items(2).is_empty());

        // The number freed in the source is reused by the next window, which starts clean.
        switch(&mut wm, "b");
        assert!(wm.prompt_queue().items(2).is_empty(), "b's own window 2 got the prompt");
        assert_eq!(wm.prompt_queue().items(3), vec!["travels"]);
        assert!(wm.pane_mail_view(3, Instant::now()).is_some());
        assert_eq!(name_of(&wm, 3), moved);

        switch(&mut wm, "default");
        let fresh = wm.split_focused(SplitDirection::Vertical).unwrap();
        assert_eq!(fresh, 2);
        assert!(wm.prompt_queue().items(2).is_empty(), "new window inherited the prompt");
        assert!(wm.pane_mail_view(2, Instant::now()).is_none());
        assert_ne!(name_of(&wm, 2), moved);
    });
}

#[test]
fn moving_from_a_parked_session_carries_state() {
    isolated(|mut wm| {
        two_sessions(&mut wm);
        switch(&mut wm, "b");
        wm.prompt_queue_mut().enqueue(2, "parked").unwrap();
        switch(&mut wm, "default");

        wm.move_window_from_session(Some(2), Some("b"), "default", false).unwrap();
        assert_eq!(wm.prompt_queue().items(3), vec!["parked"]);
        assert!(wm.prompt_queue().items(2).is_empty());
    });
}

#[test]
fn window_moved_beside_a_floated_top_window_is_tiled() {
    isolated(|mut wm| {
        two_sessions(&mut wm);
        switch(&mut wm, "b");
        wm.float_window(2).unwrap();
        switch(&mut wm, "default");

        wm.move_window_to_session(Some(2), "b", false).unwrap();
        let bg = &wm.window_manage().background_sessions["b"];
        assert!(bg.panes.contains_key(&3));
        assert!(bg.split_tree.contains(3), "moved window has no place in the layout: {:?}", bg.split_tree);
    });
}

#[test]
fn window_moved_into_an_all_floated_session_is_tiled() {
    isolated(|mut wm| {
        two_sessions(&mut wm);
        switch(&mut wm, "b");
        wm.float_window(1).unwrap();
        wm.float_window(2).unwrap();
        switch(&mut wm, "default");

        wm.move_window_to_session(Some(2), "b", false).unwrap();
        let bg = &wm.window_manage().background_sessions["b"];
        assert!(bg.split_tree.contains(3), "moved window has no place in the layout: {:?}", bg.split_tree);
    });
}

#[test]
fn moving_a_parked_window_leaves_the_same_number_on_screen_alone() {
    isolated(|mut wm| {
        two_sessions(&mut wm);
        wm.create_new_session(Some("c"), false).unwrap();
        switch(&mut wm, "default");
        wm.fleet_mut().register_ssh_pane("box", 1, "box", Vec::new());

        wm.move_window_from_session(Some(1), Some("b"), "c", false).unwrap();
        assert_eq!(wm.fleet().nodes.len(), 1, "window 1 on screen lost its ssh link");
        wm.move_window_to_session(Some(1), "c", false).unwrap();
        assert!(wm.fleet().nodes.is_empty(), "a link ends with the window that had it");
    });
}
