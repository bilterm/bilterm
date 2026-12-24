use super::*;

#[test]
fn large_pty_bursts_are_processed_without_dropping_mode_changes() {
    let mut pane = CompositePane::new_headless(1, 25, 80);
    // A mode switch at the front of a >256 KB burst must never be discarded.
    let mut events = vec![PtyEvent::Output(b"\x1b[?1049h".to_vec())];
    for _ in 0..40 {
        events.push(PtyEvent::Output(vec![b'x'; 8192]));
    }
    pane.ingest_pty_events(events);
    assert!(pane.vt.is_alternate_screen());
    assert!(pane.vt.total_bytes_processed() >= 40 * 8192);
}

#[test]
fn moving_or_hiding_prompt_never_resizes_canvas_or_emits_sigwinch() {
    let mut pane = CompositePane::new_headless(1, 25, 80);
    let viewport = Rect::new(0, 0, 80, 25);
    assert_eq!(pane.canvas_rect(viewport), Rect::new(0, 0, 80, 24));

    // Move prompt Top -> Bottom -> Floating: canvas size never changes
    pane.set_prompt_anchor(PromptAnchor::Bottom);
    assert_eq!(pane.prompt_rect(viewport).y, 21);
    assert!(!pane.resize_viewport(viewport).unwrap());

    pane.move_prompt_vertical(-5, 25);
    assert_eq!(pane.prompt.anchor, PromptAnchor::Floating { y_offset: 16 });
    assert!(!pane.resize_viewport(viewport).unwrap());

    pane.toggle_manual_raw_override();
    assert!(!pane.is_prompt_visible());
    assert!(!pane.resize_viewport(viewport).unwrap());
}

#[test]
fn alternate_screen_and_password_lock_auto_hide_floating_prompt() {
    let mut pane = CompositePane::new_headless(1, 25, 80);
    assert!(pane.is_prompt_visible());
    assert_eq!(pane.effective_routing_mode(), InputRoutingMode::CommandPrompt);

    // Enter DECSET 1049 alternate screen (e.g., vim / htop)
    pane.process_pty_output(b"\x1b[?1049h");
    assert!(!pane.is_prompt_visible());
    assert_eq!(
        pane.effective_routing_mode(),
        InputRoutingMode::RawPtyPassthrough
    );

    // Exit DECSET 1049 alternate screen -> prompt automatically restores
    pane.process_pty_output(b"\x1b[?1049l");
    assert!(pane.is_prompt_visible());

    // Simulate sudo !ECHO password prompt -> prompt hides and routes to RawPtyPassthrough
    pane.line_discipline.echo_enabled = false;
    assert!(!pane.is_prompt_visible());
    assert_eq!(
        pane.effective_routing_mode(),
        InputRoutingMode::RawPtyPassthrough
    );
}

#[test]
fn multiline_editing_undo_redo_and_word_navigation_work() {
    let mut prompt = FloatingPromptState::default();
    prompt.insert_str("echo first");
    prompt.insert_newline();
    prompt.insert_str("echo second");
    assert_eq!(prompt.lines.len(), 2);
    assert_eq!(prompt.text(), "echo first\necho second");

    // Undo removes "echo second"
    assert!(prompt.undo());
    assert_eq!(prompt.text(), "echo first\n");
    assert!(prompt.redo());
    assert_eq!(prompt.text(), "echo first\necho second");

    // Word navigation and kill/yank
    prompt.move_word_left();
    assert_eq!(prompt.cursor_col, 5);
    prompt.kill_to_end_of_line();
    assert_eq!(prompt.lines[1], "echo ");
    assert_eq!(prompt.yank_buffer, "second");
    prompt.yank();
    assert_eq!(prompt.lines[1], "echo second");
}

#[test]
fn submit_command_and_submit_prompt_enforce_identical_invariants() {
    let mut pane = CompositePane::new_headless(1, 25, 80);

    pane.prompt_mut().set_text("echo from_prompt");
    let submitted = pane.submit_prompt().expect("submit_prompt");
    assert_eq!(submitted, "echo from_prompt");
    assert_eq!(pane.prompt().text(), "");
    assert_eq!(pane.prompt().history, vec!["echo from_prompt".to_string()]);
    assert_eq!(pane.prompt().running_command.as_deref(), Some("echo from_prompt"));
    assert_eq!(pane.vt().command_blocks().len(), 1);

    pane.submit_command("echo programmatic").expect("submit_command");
    assert_eq!(
        pane.prompt().history,
        vec![
            "echo from_prompt".to_string(),
            "echo programmatic".to_string()
        ]
    );
    assert_eq!(
        pane.prompt().running_command.as_deref(),
        Some("echo programmatic")
    );
    assert_eq!(pane.vt().command_blocks().len(), 2);

    pane.set_read_only(true);
    assert!(pane.submit_command("echo blocked").is_err());
    pane.prompt_mut().set_text("echo blocked_prompt");
    assert!(pane.submit_prompt().is_err());
    assert_eq!(pane.vt().command_blocks().len(), 2);
}

#[test]
fn submitting_prompt_into_inline_raw_tui_uses_bracketed_paste_and_carriage_return() {
    let mut pane = CompositePane::new_headless(1, 25, 80);
    // Simulate an inline TUI like `agy` or `claude` enabling bracketed paste (?2004h) and Kitty keyboard (>1u)
    // in non-canonical mode while the user keeps the Command Prompt active.
    pane.process_pty_output(b"\x1b[?2004h\x1b[>1u");
    pane.line_discipline_mut().canonical_mode = false;
    pane.line_discipline_mut().foreground_pgid = Some(200);
    pane.line_discipline_mut().shell_pgid = Some(100);

    let msg = "/swe-skills:planning-with-contracts build MPU6050 driver";
    let payload = pane.build_submission_payload(msg);
    assert_eq!(
        payload,
        format!("\x1b[200~{msg}\x1b[201~\r").into_bytes(),
        "submitting from Command Prompt into a bracketed-paste raw TUI must wrap in 200~/201~ and end with CR (\\r)"
    );
}

#[test]
fn remote_input_tap_collects_and_caps() {
    let mut pane = CompositePane::new_headless(1, 25, 80);
    // Off by default: nothing is mirrored.
    pane.write_to_pty(b"ignored").unwrap();
    assert!(!pane.remote_input_tap());
    assert!(pane.take_remote_input().is_empty());

    pane.set_remote_input_tap(true);
    pane.write_to_pty(b"ls\r").unwrap();
    pane.write_to_pty(b"pwd\r").unwrap();
    assert_eq!(pane.take_remote_input(), b"ls\rpwd\r".to_vec());
    assert!(pane.take_remote_input().is_empty(), "drained once");

    // Capped at REMOTE_INPUT_CAP between drains; the excess is dropped.
    let cap = crate::tmux::link::REMOTE_INPUT_CAP;
    pane.write_to_pty(&b"a".repeat(cap - 10)).unwrap();
    pane.write_to_pty(&b"b".repeat(100)).unwrap();
    pane.write_to_pty(b"more").unwrap();
    let got = pane.take_remote_input();
    assert_eq!(got.len(), cap);
    assert_eq!(&got[cap - 10..], b"bbbbbbbbbb");

    // Turning the tap off drops buffered bytes.
    pane.write_to_pty(b"x").unwrap();
    pane.set_remote_input_tap(false);
    assert!(pane.take_remote_input().is_empty());
}

#[test]
fn link_raw_input_keeps_typed_bytes_out_of_the_prompt_history() {
    // T-51.1-01: while the primary pane awaits control, typed ssh passwords go raw to the link.
    let mut pane = CompositePane::new_headless(1, 25, 80);
    assert!(pane.is_prompt_visible());
    pane.set_link_raw_input(true);
    assert_eq!(pane.effective_routing_mode(), InputRoutingMode::RawPtyPassthrough);
    pane.set_remote_input_tap(true);
    pane.write_to_pty(b"hunter2\r").unwrap();
    assert_eq!(pane.take_remote_input(), b"hunter2\r".to_vec());
    assert!(pane.prompt().history.is_empty());
    assert_eq!(pane.prompt().text(), "");
    pane.set_link_raw_input(false);
    assert!(pane.is_prompt_visible());
}

#[test]
fn pending_clipboard_and_media_records_are_count_capped_oldest_first() {
    use crate::clipboard::ClipboardSource;
    let mut pane = CompositePane::new_headless(1, 25, 80);
    let n = crate::clipboard::MAX_PENDING_CLIPBOARD_RECORDS + 10;
    for i in 0..n {
        pane.record_clipboard_event(ClipboardSource::ExplicitCopy, format!("c{i}"));
        pane.record_media_passthrough("image/png", i);
    }
    let clips = pane.take_pending_clipboard_records();
    assert_eq!(clips.len(), crate::clipboard::MAX_PENDING_CLIPBOARD_RECORDS);
    assert_eq!(clips.first().unwrap().1, "c10");
    assert_eq!(clips.last().unwrap().1, format!("c{}", n - 1));
    let media = pane.take_pending_media_records();
    assert_eq!(media.len(), crate::clipboard::MAX_PENDING_CLIPBOARD_RECORDS);
    assert_eq!(media.first().unwrap().1, 10);
}

#[test]
fn known_cwd_is_none_without_a_tracked_directory() {
    let pane = CompositePane::new_headless(1, 25, 80);
    assert_eq!(pane.known_cwd(), None);
}

#[test]
fn known_cwd_returns_the_tracked_directory() {
    let mut pane = CompositePane::new_headless(1, 25, 80);
    let dir = std::env::temp_dir();
    pane.set_tracked_cwd(Some(dir.clone()));
    assert_eq!(pane.known_cwd(), Some(dir));
}

#[test]
fn known_cwd_is_none_for_a_relative_directory() {
    let mut pane = CompositePane::new_headless(1, 25, 80);
    pane.set_tracked_cwd(Some(std::path::PathBuf::from("$DIR/sub")));
    assert_eq!(pane.known_cwd(), None);
}
