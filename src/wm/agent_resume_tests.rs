//! Table tests of the resume command builder.

use super::*;

const ID: &str = "dc065859-42e4-47a3-836f-cf1c890a6dfb";

fn r(agent: &str, typed: &str) -> Option<String> {
    resume_command(agent, typed, ID)
}

#[test]
fn each_agent_gets_its_own_resume_form() {
    assert_eq!(r("claude", "claude").unwrap(), format!("claude --resume {ID}"));
    assert_eq!(r("agy", "agy").unwrap(), format!("agy --conversation {ID}"));
    assert_eq!(r("cursor-agent", "cursor-agent").unwrap(), format!("cursor-agent --resume {ID}"));
    assert_eq!(r("grok", "grok").unwrap(), format!("grok --resume {ID}"));
    assert_eq!(r("codex", "codex").unwrap(), format!("codex resume {ID}"));
}

#[test]
fn continue_and_resume_flags_are_replaced_not_duplicated() {
    for typed in ["claude -c", "claude --continue", "claude --resume", "claude -r old-id", "claude --resume=old-id", "claude --resume old-id"] {
        assert_eq!(r("claude", typed).unwrap(), format!("claude --resume {ID}"), "{typed}");
    }
    assert_eq!(r("agy", "agy --conversation old -r other").unwrap(), format!("agy --conversation {ID}"));
    assert_eq!(r("agy", "agy -r 11111111-2222").unwrap(), format!("agy --conversation {ID}"));
    assert_eq!(r("codex", "codex resume --last").unwrap(), format!("codex resume {ID}"));
    assert_eq!(r("codex", "codex resume 99999999-aaaa").unwrap(), format!("codex resume {ID}"));
}

#[test]
fn prompts_are_dropped_and_other_flags_kept() {
    assert_eq!(
        r("claude", "claude --model sonnet --permission-mode acceptEdits 'fix the build'").unwrap(),
        format!("claude --model sonnet --permission-mode acceptEdits --resume {ID}")
    );
    assert_eq!(r("agy", "agy --mode accept-edits --model gemini-3 do the thing").unwrap(), format!("agy --mode accept-edits --model gemini-3 --conversation {ID}"));
    assert_eq!(r("grok", "grok --model=grok-4 hello").unwrap(), format!("grok --model=grok-4 --resume {ID}"));
    assert_eq!(r("codex", "codex --model o3 --sandbox workspace-write \"refactor\"").unwrap(), format!("codex --model o3 --sandbox workspace-write resume {ID}"));
    // A variadic flag keeps all of its values, then the prompt is dropped.
    assert_eq!(r("claude", "claude --add-dir /a /b --verbose prompt words").unwrap(), format!("claude --add-dir /a /b --verbose --resume {ID}"));
    // A forced fixed session id would fight the resume.
    assert_eq!(r("claude", "claude --session-id abc12345 --model x").unwrap(), format!("claude --model x --resume {ID}"));
}

#[test]
fn env_assignments_program_paths_and_quoting() {
    assert_eq!(r("claude", "FOO=bar /usr/local/bin/claude --model opus").unwrap(), format!("FOO=bar /usr/local/bin/claude --model opus --resume {ID}"));
    // Quoted values with spaces or quotes survive, quoted safely.
    assert_eq!(r("claude", "claude --append-system-prompt 'be terse; no ($) tricks'").unwrap(), format!("claude --append-system-prompt 'be terse; no ($) tricks' --resume {ID}"));
    assert_eq!(r("claude", r#"claude --name "it's mine""#).unwrap(), format!(r#"claude --name 'it'\''s mine' --resume {ID}"#));
    assert_eq!(r("claude", "claude --add-dir ~/src/x").unwrap(), format!("claude --add-dir ~/src/x --resume {ID}"));
    assert_eq!(quote("plain-word_1.2"), "plain-word_1.2");
    assert_eq!(quote(""), "''");
    assert_eq!(quote("a b"), "'a b'");
    assert_eq!(quote("$(x)"), "'$(x)'");
}

#[test]
fn wrappers_are_stripped_and_a_foreign_word_parks() {
    assert_eq!(r("grok", "env grok").unwrap(), format!("grok --resume {ID}"));
    assert_eq!(r("grok", "FOO=1 env grok").unwrap(), format!("FOO=1 grok --resume {ID}"));
    assert_eq!(r("claude", "exec claude --model x").unwrap(), format!("claude --model x --resume {ID}"));
    assert_eq!(r("grok", "env -i grok").unwrap(), format!("grok --resume {ID}"));
    assert!(r("grok", "env grok").unwrap().contains("grok --resume"));
    assert!(!r("grok", "env grok").unwrap().starts_with("env "));
    assert_eq!(r("claude", "sudo -u user claude"), None, "the wrapper's argument is not the agent");
    assert_eq!(r("claude", "env --resume"), None);
}

#[test]
fn lines_that_cannot_be_resumed_return_none() {
    assert_eq!(r("claude", "claude -p 'summarize'"), None, "print mode is one-shot");
    assert_eq!(r("claude", "claude --print hi"), None);
    assert_eq!(r("claude", "claude mcp add x"), None, "a different command");
    assert_eq!(r("codex", "codex exec 'do it'"), None);
    assert_eq!(r("claude", "claude | tee log"), None);
    assert_eq!(r("claude", "claude; rm -rf x"), None);
    assert_eq!(r("claude", "claude `evil`"), None);
    assert_eq!(r("claude", "claude 'unterminated"), None);
    assert_eq!(r("claude", "claude \"$HOME\""), None);
    assert_eq!(r("claude", ""), None);
    assert_eq!(r("gemini", "gemini"), None, "no adapter: park");
    assert_eq!(r("aider", "aider"), None);
}

#[test]
fn ids_must_be_plain_identifiers() {
    for bad in ["", "a", "short", "x y z q r s", "id;rm -rf /", "$(x)xxxxxxxx", "../../etc/passwd", "ab\ncdefgh", "-rf-flaglike", &"a".repeat(200)] {
        assert_eq!(resume_command("claude", "claude", bad), None, "{bad:?}");
    }
    assert!(resume_command("claude", "claude", "019a1b2c-3d4e-7f80-9a0b-1c2d3e4f5a6b").is_some());
    assert!(resume_command("agy", "agy", "abcdef0123456789").is_some());
}

#[test]
fn resume_flags_are_what_gets_stored() {
    assert_eq!(resume_flags("claude", "claude --model sonnet -c 'x'"), vec!["--model", "sonnet"]);
    assert_eq!(resume_flags("agy", "agy --mode accept-edits"), vec!["--mode", "accept-edits"]);
    assert!(resume_flags("claude", "claude -p hi").is_empty());
    assert!(resume_flags("aider", "aider --x").is_empty());
    assert_eq!(resume_flags("pi", "pi --x"), vec!["--x"]);
    assert!(supports("grok") && supports("grok-build") && !supports("gemini"));
}

#[test]
fn table_covers_all_supported_agents_and_grok_build() {
    let cases = [
        ("claude", "claude --dangerously-skip-permissions --model opus", Some(format!("claude --dangerously-skip-permissions --model opus --resume {ID}"))),
        ("grok", "grok --model grok-4 --effort high", Some(format!("grok --model grok-4 --effort high --resume {ID}"))),
        ("grok", "grok-build --model grok-4", Some(format!("grok-build --model grok-4 --resume {ID}"))),
        ("grok-build", "grok-build --model grok-4", Some(format!("grok-build --model grok-4 --resume {ID}"))),
        ("grok", "grok build .", None),
        ("agy", "agy --workspace /tmp/p --model gemini-3", Some(format!("agy --workspace /tmp/p --model gemini-3 --conversation {ID}"))),
        ("cursor-agent", "cursor-agent --model sonnet --resume old-id-1234", Some(format!("cursor-agent --model sonnet --resume {ID}"))),
        ("codex", "codex -c model=o3 resume --last", Some(format!("codex -c model=o3 resume {ID}"))),
    ];
    for (agent, typed, want) in cases {
        assert_eq!(r(agent, typed), want, "{agent}: {typed}");
    }
}

#[test]
fn agy_current_flags_survive_and_prompts_do_not() {
    let id = "cbf956e4-9bc8-4d03-bcf5-1268838a2aef";
    assert_eq!(
        resume_command("agy", "agy --effort high --agent plan --add-dir /x", id).as_deref(),
        Some("agy --effort high --agent plan --add-dir /x --conversation cbf956e4-9bc8-4d03-bcf5-1268838a2aef")
    );
    assert_eq!(resume_command("agy", "agy -i 'fix it' --model m", id).as_deref(), Some("agy --model m --conversation cbf956e4-9bc8-4d03-bcf5-1268838a2aef"));
    assert_eq!(resume_command("agy", "agy --resume old", id).as_deref(), Some("agy --conversation cbf956e4-9bc8-4d03-bcf5-1268838a2aef"));
    assert!(resume_command("agy", "agy agentview", id).is_none());
}

#[test]
fn pi_and_opencode_resume_by_session_flag() {
    let id = "0198a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b";
    assert_eq!(resume_command("pi", "pi --model sonnet --thinking high -c", id).as_deref(), Some(&*format!("pi --model sonnet --thinking high --session {id}")));
    assert_eq!(resume_command("pi", "pi --session oldoldold1 fix the bug", id).as_deref(), Some(&*format!("pi --session {id}")));
    assert_eq!(resume_command("opencode", "opencode -m a/b -s ses_old12345678", "ses_0123456789abcdefghij").as_deref(), Some("opencode -m a/b --session ses_0123456789abcdefghij"));
    assert!(resume_command("opencode", "opencode run hi", id).is_none());
    assert!(resume_command("pi", "pi -p 'x'", id).is_none());
    assert!(supports("pi") && supports("opencode") && !supports("gemini"));
    let args = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(crate::wm::agent_ident::id_from_argv("pi", &args(&["--session", id])).as_deref(), Some(id));
    assert_eq!(crate::wm::agent_ident::id_from_argv("opencode", &args(&["-s", "ses_0123456789abcdefghij"])).as_deref(), Some("ses_0123456789abcdefghij"));
    assert_eq!(crate::wm::agent_ident::id_from_argv("agy", &args(&["--resume", id])).as_deref(), Some(id));
}
