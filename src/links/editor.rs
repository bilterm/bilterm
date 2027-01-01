//! Editor and pager resolution and argv (`LINK-02`). Pure: the caller passes config and environment
//! values in, and gets argv words back; nothing here is ever handed to a shell.

/// What "open in editor" starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditorChoice {
    /// A program and its arguments, to be run without a shell.
    External(Vec<String>),
    /// The built-in editor pane.
    Builtin,
}

/// Splits a command setting on whitespace; `None` when there are no words. There is no quoting:
/// a program path or an argument that contains a space cannot be given.
fn words(command: &str) -> Option<Vec<String>> {
    let argv: Vec<String> = command.split_whitespace().map(str::to_string).collect();
    (!argv.is_empty()).then_some(argv)
}

/// The table key of an argv: the program's file name without a `.exe` suffix.
fn program(argv: &[String]) -> &str {
    let name = argv.first().map_or("", |p| p.rsplit(['/', '\\']).next().unwrap_or(p));
    name.strip_suffix(".exe").unwrap_or(name)
}

/// `[links] editor`, then `$VISUAL`, then `$EDITOR`, then the built-in editor. Blank values are
/// skipped; a configured `builtin` wins over the environment.
pub fn resolve_editor(config: &str, visual: Option<&str>, editor: Option<&str>) -> EditorChoice {
    if config.trim() == "builtin" {
        return EditorChoice::Builtin;
    }
    [Some(config), visual, editor]
        .into_iter()
        .flatten()
        .find_map(words)
        .map_or(EditorChoice::Builtin, EditorChoice::External)
}

/// Why the editor `argv` must not be given `file`: it might open another file than that one. A
/// name that reads as a position goes only to editors known to take a file name literally.
pub fn position_refusal(argv: &[String], file: &str) -> Option<String> {
    let literal = matches!(program(argv), "vi" | "vim" | "nvim" | "nano" | "micro" | "emacs" | "kak");
    (reads_as_position(file) && !literal)
        .then(|| format!("{} may read the end of this file name as a line number, use the pager", program(argv)))
}

/// Why the command `argv` must not be given `file`: it runs through `cmd.exe` (it is `cmd`, or
/// one of its words is a batch file), which reads some characters of an argument as commands.
pub fn batch_refusal(argv: &[String], file: &str) -> Option<String> {
    // Windows drops trailing dots and spaces from a file name; quotes may surround either.
    let name = |word: &str| word.trim_start_matches(['"', '\'', ' ']).trim_end_matches(['"', '\'', '.', ' ']).to_ascii_lowercase();
    let shell = argv.first().is_some_and(|p| matches!(name(p).rsplit(['/', '\\']).next(), Some("cmd" | "cmd.exe")));
    // The words that carry `file` itself say nothing about the program.
    let script = argv.iter().enumerate().any(|(i, word)| {
        (i == 0 || !word.contains(file)) && (name(word).ends_with(".cmd") || name(word).ends_with(".bat"))
    });
    let special = ['&', '|', '<', '>', '^', '%', '"', '!', '(', ')', ',', ';', '='];
    ((shell || script) && file.contains(special))
        .then(|| "the program is a batch file and cmd.exe would read characters in this file name as commands, use the pager or copy".to_string())
}

/// Whether `file` ends in `:<digits>`, which some editors take for a position.
fn reads_as_position(file: &str) -> bool {
    file.rsplit_once(':').is_some_and(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The full argv that opens `file` at `line`/`col` in the editor `argv`. An editor not in the
/// table gets the file only.
pub fn editor_argv(argv: &[String], file: &str, line: Option<u32>, col: Option<u32>) -> Vec<String> {
    let mut out = argv.to_vec();
    let Some(line) = line else {
        out.push(file.to_string());
        return out;
    };
    let suffixed = match col {
        Some(col) => format!("{file}:{line}:{col}"),
        None => format!("{file}:{line}"),
    };
    match program(argv) {
        "vi" | "vim" | "nvim" | "nano" | "micro" | "emacs" | "kak" => {
            out.extend([format!("+{line}"), file.to_string()]);
        }
        "hx" => out.push(suffixed),
        "code" if !reads_as_position(file) => {
            if !out.iter().any(|a| a == "-g" || a == "--goto") {
                out.push("-g".to_string());
            }
            out.push(suffixed);
        }
        _ => out.push(file.to_string()),
    }
    out
}

/// `[links] pager`, then `$PAGER`, then `less`.
pub fn resolve_pager(config: &str, pager_env: Option<&str>) -> Vec<String> {
    [Some(config), pager_env]
        .into_iter()
        .flatten()
        .find_map(words)
        .unwrap_or_else(|| vec!["less".to_string()])
}

/// The full argv that pages `file`; only `less` is given a `+LINE` position.
pub fn pager_argv(argv: &[String], file: &str, line: Option<u32>) -> Vec<String> {
    let mut out = argv.to_vec();
    if let Some(line) = line.filter(|_| program(argv) == "less") {
        out.push(format!("+{line}"));
    }
    out.push(file.to_string());
    out
}

/// Refuses control or hidden (zero-width / bidi) characters in untrusted text.
fn refuse_unsafe_chars(s: &str, what: &str) -> Result<(), String> {
    if s.chars().any(char::is_control) {
        return Err(format!("{what} contains control characters"));
    }
    if s.chars().any(crate::links::is_hidden_char) {
        return Err(format!("{what} contains invisible or direction-changing characters"));
    }
    Ok(())
}

/// POSIX single-quote escaping: wraps `word` in `'...'` with internal `'` escaped as `'\''`.
/// Refuses control, hidden, and backslash (`\`) characters because shells like `fish` still
/// interpret `\` inside single quotes (matching `Shell::Remote` in `open_path_insert.rs`).
pub fn posix_shell_quote(word: &str) -> Result<String, String> {
    refuse_unsafe_chars(word, "argument")?;
    if word.contains('\\') {
        return Err("argument contains '\\', which is unsafe across remote shells like fish".to_string());
    }
    let mut out = String::with_capacity(word.len() + 2);
    out.push('\'');
    for ch in word.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    Ok(out)
}

/// Resolves the editor argv to run on a remote host. Skips `[links] editor = "builtin"` (the
/// built-in editor only opens local files) and falls back to `$VISUAL`, `$EDITOR`, then `vi`.
pub fn resolve_remote_editor(config: &str, visual: Option<&str>, editor: Option<&str>) -> Vec<String> {
    let cfg = (config.trim() != "builtin").then_some(config);
    [cfg, visual, editor]
        .into_iter()
        .flatten()
        .find_map(words)
        .unwrap_or_else(|| vec!["vi".to_string()])
}

/// Quotes a remote file argument with POSIX single quotes, keeping a leading `~/` outside quotes
/// so the remote shell expands `$HOME`.
fn quote_remote_path(arg: &str) -> Result<String, String> {
    if let Some(rest) = arg.strip_prefix("~/")
        && !rest.is_empty()
    {
        return Ok(format!("~/{}", posix_shell_quote(rest)?));
    }
    posix_shell_quote(arg)
}

fn validate_remote_parts(argv: &[String], file: &str, role: &str) -> Result<(), String> {
    refuse_unsafe_chars(file, "path")?;
    if file.is_empty() {
        return Err("no path given".to_string());
    }
    if argv.is_empty() {
        return Err(format!("no remote {role} configured"));
    }
    for word in argv {
        if word.is_empty() {
            return Err(format!("empty argument in remote {role} command"));
        }
        refuse_unsafe_chars(word, &format!("{role} argument"))?;
    }
    if let Some(why) = batch_refusal(argv, file) {
        return Err(why);
    }
    Ok(())
}

fn format_remote_command(full: &[String], file: &str) -> Result<String, String> {
    let last_idx = full.len().checked_sub(1).ok_or("no remote program to run")?;
    let mut parts = Vec::with_capacity(full.len() + 1);
    for (i, arg) in full.iter().enumerate() {
        if i == last_idx {
            // Guard both `-` (option flags) and `+` (vim/less ex-commands like `+!id`).
            if file.starts_with(['-', '+']) {
                parts.push("'--'".to_string());
            }
            parts.push(quote_remote_path(arg)?);
        } else {
            parts.push(posix_shell_quote(arg)?);
        }
    }
    Ok(parts.join(" "))
}

/// Builds a POSIX single-quoted command line opening `file` on a remote host with editor `argv`.
/// Refuses control/hidden characters, empty parts, batch scripts, and editors that would misread
/// `file` as a line number.
pub fn remote_editor_command(
    argv: &[String],
    file: &str,
    line: Option<u32>,
    col: Option<u32>,
) -> Result<String, String> {
    validate_remote_parts(argv, file, "editor")?;
    if let Some(why) = position_refusal(argv, file) {
        return Err(why);
    }
    let full = editor_argv(argv, file, line, col);
    format_remote_command(&full, file)
}

/// Builds a POSIX single-quoted command line paging `file` on a remote host with pager `argv`.
pub fn remote_pager_command(
    argv: &[String],
    file: &str,
    line: Option<u32>,
) -> Result<String, String> {
    validate_remote_parts(argv, file, "pager")?;
    let full = pager_argv(argv, file, line);
    format_remote_command(&full, file)
}

#[cfg(test)]
#[path = "editor_tests.rs"]
mod tests;
