use super::*;

fn argv(v: &[&str]) -> Vec<String> { v.iter().map(|s| s.to_string()).collect() }

#[test]
fn editor_order_is_config_visual_editor_builtin() {
    assert_eq!(resolve_editor("hx", Some("vim"), Some("nano")), EditorChoice::External(argv(&["hx"])));
    assert_eq!(resolve_editor("", Some("vim -p"), Some("nano")), EditorChoice::External(argv(&["vim", "-p"])));
    assert_eq!(resolve_editor("", Some("  "), Some("nano")), EditorChoice::External(argv(&["nano"])));
    assert_eq!(resolve_editor("", None, None), EditorChoice::Builtin);
    assert_eq!(resolve_editor("builtin", Some("vim"), None), EditorChoice::Builtin);
}

#[test]
fn position_syntax_table() {
    let f = "/w/a.rs";
    for e in ["vi", "vim", "nvim", "nano", "micro", "emacs", "kak", "/usr/bin/vim"] {
        assert_eq!(editor_argv(&argv(&[e]), f, Some(42), Some(7)), argv(&[e, "+42", f]));
    }
    assert_eq!(editor_argv(&argv(&["hx"]), f, Some(42), Some(7)), argv(&["hx", "/w/a.rs:42:7"]));
    assert_eq!(editor_argv(&argv(&["code", "-g"]), f, Some(42), None), argv(&["code", "-g", "/w/a.rs:42"]));
    assert_eq!(editor_argv(&argv(&["code"]), f, Some(42), None), argv(&["code", "-g", "/w/a.rs:42"]));
    assert_eq!(editor_argv(&argv(&["ed-x"]), f, Some(42), None), argv(&["ed-x", f]));
    assert_eq!(editor_argv(&argv(&["vim"]), f, None, None), argv(&["vim", f]));
}

#[test]
fn code_and_hx_position_forms() {
    let f = "/w/a.rs";
    assert_eq!(editor_argv(&argv(&["code"]), f, Some(42), Some(7)), argv(&["code", "-g", "/w/a.rs:42:7"]));
    assert_eq!(editor_argv(&argv(&["code", "-w"]), f, Some(42), None), argv(&["code", "-w", "-g", "/w/a.rs:42"]));
    assert_eq!(editor_argv(&argv(&["code", "--goto"]), f, Some(42), None), argv(&["code", "--goto", "/w/a.rs:42"]));
    assert_eq!(editor_argv(&argv(&["code", "-w"]), f, None, None), argv(&["code", "-w", f]));
    assert_eq!(editor_argv(&argv(&["hx"]), f, Some(42), None), argv(&["hx", "/w/a.rs:42"]));
}

#[test]
fn pager_order_and_no_shell() {
    assert_eq!(resolve_pager("", None), argv(&["less"]));
    assert_eq!(resolve_pager("", Some("more")), argv(&["more"]));
    assert_eq!(pager_argv(&argv(&["less"]), "/w/a", Some(3)), argv(&["less", "+3", "/w/a"]));
    // metacharacters are plain argv words, never a shell line
    assert_eq!(resolve_editor("vim; rm", None, None), EditorChoice::External(argv(&["vim;", "rm"])));
}

#[test]
fn pager_config_wins_and_only_less_gets_a_position() {
    assert_eq!(resolve_pager("bat -p", Some("more")), argv(&["bat", "-p"]));
    assert_eq!(resolve_pager("", Some("  ")), argv(&["less"]));
    assert_eq!(pager_argv(&argv(&["more"]), "/w/a", Some(3)), argv(&["more", "/w/a"]));
    assert_eq!(pager_argv(&argv(&["less.exe", "-R"]), "/w/a", Some(3)), argv(&["less.exe", "-R", "+3", "/w/a"]));
}

#[test]
fn a_name_that_ends_like_a_position_only_opens_in_editors_that_take_it_literally() {
    for f in ["/w/log:12", "/w/log:12:3"] {
        assert_eq!(editor_argv(&argv(&["code"]), f, Some(42), None), argv(&["code", f]));
        assert_eq!(editor_argv(&argv(&["code"]), f, None, None), argv(&["code", f]));
        for e in ["hx", "/usr/bin/hx", "code", "code.exe", "zed", "subl", "cursor", "codium", "ed-x"] {
            let why = position_refusal(&argv(&[e]), f).unwrap_or_else(|| panic!("{e} must be refused"));
            assert!(why.contains("line number") && why.contains("pager"), "{why}");
        }
        for e in ["vi", "vim", "/usr/bin/nvim", "nano", "micro", "emacs", "kak", "vim.exe"] {
            assert_eq!(position_refusal(&argv(&[e]), f), None, "{e}");
        }
    }
    for f in ["/w/a.rs", "/w/log:", "/w/log:12a", "/w/12", "/w:12/log"] {
        for e in ["hx", "zed", "ed-x"] {
            assert_eq!(position_refusal(&argv(&[e]), f), None, "{e} {f}");
        }
    }
}

#[test]
fn a_batch_file_program_is_not_given_a_name_cmd_would_read() {
    let programs = [r"C:\bin\code.cmd", r"C:\bin\x.BAT", "edit.Cmd", "/w/x.bat", r"C:\bin\x.cmd. "];
    for p in programs {
        for c in ['&', '|', '<', '>', '^', '%', '"', '!', '(', ')', ',', ';', '='] {
            let why = batch_refusal(&[p.to_string()], &format!(r"C:\w\a{c}calc.txt")).unwrap_or_else(|| panic!("{p} {c}"));
            assert!(why.contains("batch file") && why.contains("pager") && why.contains("copy"), "{why}");
        }
        assert_eq!(batch_refusal(&[p.to_string()], r"C:\my dir\a-b_c.txt"), None, "{p}");
    }
    for p in ["vim", r"C:\bin\code.exe", r"C:\a.cmd\vim", "cmdr", "bat"] {
        assert_eq!(batch_refusal(&[p.to_string()], r"C:\w\a&calc&.txt"), None, "{p}");
    }
}

#[test]
fn any_batch_word_or_cmd_makes_the_command_a_batch_program() {
    let words = |c: &str| c.split_whitespace().map(str::to_string).collect::<Vec<_>>();
    for command in ["cmd /c x", r"C:\Windows\System32\CMD.EXE /c ed", "wrap x.cmd", r#"wrap "x.bat" -w"#] {
        assert!(batch_refusal(&words(command), r"C:\w\a&b.txt").is_some(), "{command}");
    }
    for word in [r#""x.bat" "#, "x.bat.", "x.bat ", r#""x.cmd". "#, r#" "x.BAT." "#, "'x.cmd'"] {
        let argv = ["wrap".to_string(), word.to_string()];
        assert!(batch_refusal(&argv, r"C:\w\a&b.txt").is_some(), "{word:?}");
    }
    // The file's own words do not count.
    let mut argv = words("code -g");
    argv.push(r"C:\w\a&b.cmd:3".to_string());
    assert_eq!(batch_refusal(&argv, r"C:\w\a&b.cmd"), None);
}

#[test]
fn posix_shell_quote_escapes_quotes_and_refuses_control_or_hidden() {
    assert_eq!(posix_shell_quote("/etc/hosts").unwrap(), "'/etc/hosts'");
    assert_eq!(posix_shell_quote("it's $(id);ls").unwrap(), "'it'\\''s $(id);ls'");
    for bad in ["/tmp/a\nb", "/tmp/a\x1bb", "/tmp/a\0b", "/tmp/a\u{202e}b", "/tmp/a\u{200b}b", "/tmp/a\\b"] {
        assert!(posix_shell_quote(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn resolve_remote_editor_falls_back_to_vi_instead_of_builtin() {
    assert_eq!(resolve_remote_editor("builtin", Some("nvim"), Some("nano")), argv(&["nvim"]));
    assert_eq!(resolve_remote_editor("builtin", None, None), argv(&["vi"]));
    assert_eq!(resolve_remote_editor("", None, None), argv(&["vi"]));
    assert_eq!(resolve_remote_editor("nano", Some("vim"), None), argv(&["nano"]));
}

#[test]
fn remote_editor_and_pager_commands_are_strictly_single_quoted() {
    assert_eq!(
        remote_editor_command(&argv(&["vim"]), "/var/log/app.log", Some(12), Some(4)).unwrap(),
        "'vim' '+12' '/var/log/app.log'"
    );
    assert_eq!(
        remote_editor_command(&argv(&["hx"]), "~/src/a'b;id.rs", Some(7), Some(2)).unwrap(),
        "'hx' ~/'src/a'\\''b;id.rs:7:2'"
    );
    assert_eq!(
        remote_editor_command(&argv(&["vim"]), "-rf", Some(3), None).unwrap(),
        "'vim' '+3' '--' '-rf'"
    );
    assert_eq!(
        remote_editor_command(&argv(&["vim"]), "+!id", Some(3), None).unwrap(),
        "'vim' '+3' '--' '+!id'"
    );
    assert_eq!(
        remote_pager_command(&argv(&["less", "-R"]), "/tmp/a $(id).log", Some(9)).unwrap(),
        "'less' '-R' '+9' '/tmp/a $(id).log'"
    );
    assert_eq!(
        remote_pager_command(&argv(&["less"]), "-f", None).unwrap(),
        "'less' '--' '-f'"
    );
    assert_eq!(
        remote_pager_command(&argv(&["less"]), "+!id", None).unwrap(),
        "'less' '--' '+!id'"
    );
    for bad in ["", "/tmp/a\nrm -rf /", "/tmp/a\x07b", "/tmp/a\u{202e}b", "/tmp/a\\b"] {
        assert!(remote_editor_command(&argv(&["vim"]), bad, None, None).is_err(), "{bad:?}");
        assert!(remote_pager_command(&argv(&["less"]), bad, None).is_err(), "{bad:?}");
    }
    assert!(remote_editor_command(&argv(&["vim\n;id"]), "/etc/hosts", None, None).is_err());
    assert!(remote_editor_command(&argv(&["hx"]), "/tmp/log:12", Some(5), None).is_err());
    assert!(remote_editor_command(&[], "/etc/hosts", None, None).is_err());
    assert!(remote_pager_command(&[], "/etc/hosts", None).is_err());
}
