//! `bilterm remote` and `--remote NAME` against the real binary, in a private HOME.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

/// Runs bilterm with no terminal, `HOME`/XDG inside `dir` and `dir/bin` first on `PATH`.
/// Returns (exit code, stdout + stderr).
fn bilterm(dir: &Path, args: &[&str]) -> (Option<i32>, String) {
    let path = format!("{}:{}", dir.join("bin").display(), std::env::var("PATH").unwrap_or_default());
    let out = Command::new(env!("CARGO_BIN_EXE_bilterm"))
        .args(args)
        .current_dir(dir)
        .env("HOME", dir)
        .env("XDG_CONFIG_HOME", dir.join("config"))
        .env("XDG_STATE_HOME", dir.join("state"))
        .env("XDG_RUNTIME_DIR", dir)
        .env("BILTERM_RUNTIME_DIR", dir.join("run"))
        .env("PATH", path)
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("BILTERM_REMOTE_COMMAND")
        .stdin(std::process::Stdio::null())
        .output()
        .expect("run bilterm");
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    (out.status.code(), text)
}

const PROFILE: &str = "[remotes.boxy]\nname = \"boxy\"\ndestination = \"me@boxy.invalid\"\n";

#[test]
fn remote_with_a_broken_config_reports_it() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("broken.toml"), "[remotes.boxy\n").unwrap();
    let (code, out) = bilterm(dir.path(), &["--remote", "boxy", "--config", "broken.toml"]);
    assert_ne!(code, Some(0), "{out}");
    assert!(out.contains("invalid broken.toml"), "{out}");
}

#[test]
fn remote_subcommand_uses_the_config_flag_for_list_and_add() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("other.toml");
    std::fs::write(&file, PROFILE).unwrap();
    for args in [
        &["remote", "list", "--config", "other.toml"][..],
        &["remote", "-c", "other.toml", "list"],
        &["remote", "list", "--config=other.toml"],
        &["--config", "other.toml", "remote", "list"],
    ] {
        let (code, out) = bilterm(dir.path(), args);
        assert!(code == Some(0) && out.contains("me@boxy.invalid"), "{args:?}: {out}");
    }
    let (code, out) = bilterm(dir.path(), &["remote", "add", "two", "u@two.invalid", "-c", "other.toml"]);
    assert_eq!(code, Some(0), "{out}");
    assert!(std::fs::read_to_string(&file).unwrap().contains("[remotes.two]"), "{out}");
    assert!(!dir.path().join("config/bilterm/config.toml").exists(), "the default config is not touched");
    let (code, out) = bilterm(dir.path(), &["remote", "list", "--config"]);
    assert!(code == Some(2) && out.contains("needs a file"), "{out}");
}

#[test]
fn check_without_bilterm_suggests_editing_a_saved_profile() {
    let dir = tempfile::tempdir().unwrap();
    // A stand-in ssh: the far side has no bilterm (127).
    let bin = dir.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    std::fs::write(bin.join("ssh"), "#!/bin/sh\nexit 127\n").unwrap();
    std::fs::set_permissions(bin.join("ssh"), std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::write(dir.path().join("other.toml"), PROFILE).unwrap();

    let (code, out) = bilterm(dir.path(), &["remote", "check", "boxy", "--config", "other.toml"]);
    assert_eq!(code, Some(1), "{out}");
    assert!(out.contains("bilterm_path") && out.contains("other.toml") && !out.contains("remote add"), "{out}");

    let (_, out) = bilterm(dir.path(), &["remote", "check", "fresh.invalid"]);
    assert!(out.contains("bilterm remote add fresh.invalid fresh.invalid --bilterm-path"), "{out}");
}
