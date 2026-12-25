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

#[cfg(test)]
#[path = "editor_tests.rs"]
mod tests;
