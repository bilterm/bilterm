use super::*;

pub(crate) const RULE: &str = "────────────────────────────────────────";
pub(crate) const DIM: &str = "\x1b[2m";
pub(crate) const INV: &str = "\x1b[7m";
pub(crate) const OFF: &str = "\x1b[0m";

fn pane_with(screen: &str) -> CompositePane {
    let mut pane = CompositePane::new_headless(1, 30, 60);
    pane.process_pty_output(format!("\x1b[?2004h\x1b[2J\x1b[H{screen}").as_bytes());
    pane
}

fn state(agent: &str, screen: &str) -> PromptState {
    prompt_state(agent, &pane_with(screen))
}

fn boxed(body: &str) -> String {
    format!("done.\r\n{RULE}\r\n{body}\r\n{RULE}\r\n  ? for shortcuts\x1b[?25l")
}

#[test]
fn claude_empty_box_and_placeholder() {
    assert_eq!(state("claude", &boxed("❯ ")), PromptState::Empty);
    assert_eq!(state("claude", &boxed(&format!("❯ {INV} {OFF}"))), PromptState::Empty);
    assert_eq!(state("claude", &boxed(&format!("❯ {INV}T{OFF}{DIM}ry \"fix lint\"{OFF}"))), PromptState::Empty);
    let old = "╭────────────────────╮\r\n│ >                  │\r\n╰────────────────────╯";
    assert_eq!(state("claude", old), PromptState::Empty);
}

#[test]
fn claude_drafts_of_every_shape_are_not_empty() {
    for body in [
        "❯ fix the".to_string(),
        format!("❯ {INV}x{OFF}"),                // cursor on the only character
        format!("❯ {INV}r{OFF}m -rf"),           // cursor moved to the start
        "❯ \r\n  second line".to_string(),       // draft starting with a newline
        "❯ [Pasted text #1 +3 lines]".to_string(),
        "! ls".to_string(),                      // shell mode
        "# remember".to_string(),                // memory mode
    ] {
        assert_eq!(state("claude", &boxed(&body)), PromptState::Draft, "{body:?}");
    }
    let normal = format!("{}\r\n  -- NORMAL --", boxed("❯ "));
    assert_eq!(state("claude", &normal), PromptState::Draft);
    assert_eq!(state("claude", "loading..."), PromptState::Draft, "no box: unknown");
}

#[test]
fn a_scrolled_view_is_unknown() {
    let mut pane = pane_with(&boxed("❯ "));
    for i in 0..60 {
        pane.process_pty_output(format!("\r\nline {i}").as_bytes());
    }
    pane.process_pty_output(format!("\x1b[2J\x1b[H{}", boxed("❯ ")).as_bytes());
    assert_eq!(prompt_state("claude", &pane), PromptState::Empty);
    pane.vt_mut().scroll_up(5);
    assert_eq!(prompt_state("claude", &pane), PromptState::Draft);
}

#[test]
fn dialogs_are_questions_and_status_lines_are_working() {
    let claude = "Do you want to proceed?\r\n❯ 1. Yes\r\n  2. No, and tell Claude (esc)";
    assert_eq!(state("claude", claude), PromptState::Question);
    let codex = "Would you like to run this?\r\n› 1. Yes, proceed\r\n  2. No\r\nPress enter to confirm";
    assert_eq!(state("codex", codex), PromptState::Question);
    let busy = format!("✻ Thinking… (esc to interrupt)\r\n{}", boxed("❯ "));
    assert_eq!(state("claude", &busy), PromptState::Working);
}

#[test]
fn codex_needs_the_placeholder_and_the_cursor() {
    let empty = format!("› earlier message\r\nok\r\n\r\n› {DIM}Ask Codex to do anything{OFF}\r\n\r\n  {DIM}100% context left{OFF}\x1b[4;3H");
    assert_eq!(state("codex", &empty), PromptState::Empty);
    let typed = "ok\r\n› fix the\r\n";
    assert_eq!(state("codex", typed), PromptState::Draft);
    let cursor_elsewhere = format!("› {DIM}Ask Codex{OFF}\r\n\x1b[5;1H");
    assert_eq!(state("codex", &cursor_elsewhere), PromptState::Draft);
    let two_lines = "› \r\n  more\x1b[1;3H";
    assert_eq!(state("codex", two_lines), PromptState::Draft);
}

#[test]
fn assumed_layouts_and_unknown_agents() {
    assert_eq!(state("pi", &format!("{RULE}\r\n{INV} {OFF}\r\n{RULE}\r\n~/x")), PromptState::Empty);
    assert_eq!(state("pi", &format!("{RULE}\r\nhello{INV} {OFF}\r\n{RULE}")), PromptState::Draft);
    assert_eq!(state("pi", &format!("{RULE}\r\n\r\n{RULE}")), PromptState::Draft, "no cursor");
    let oc = format!("  ┃  {DIM}Ask anything... \"x\"{OFF}\x1b[1;6H");
    assert_eq!(state("opencode", &oc), PromptState::Empty);
    assert_eq!(state("opencode", "  ┃  hello\x1b[1;11H"), PromptState::Draft);
    assert_eq!(state("agy", &format!("{RULE}\r\n> \r\n{RULE}")), PromptState::Empty);
    assert_eq!(state("grok", "╭──────────────╮\r\n│ ❯ hi         │\r\n╰──────────────╯"), PromptState::Draft);
    assert_eq!(state("aider", &boxed("❯ ")), PromptState::Draft);
}
