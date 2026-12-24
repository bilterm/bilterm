//! Fake remote for `hosts` tests: a shell script standing in for `ssh DEST bilterm rpc-proxy`.

/// Answers every request line with `{"panes":3}`; `x.boom` gets a JSON-RPC error and `x.slow`
/// waits a second first. Returns the argv template.
pub(crate) fn fake_remote(dir: &std::path::Path) -> String {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join("fake.sh");
    let body = "#!/bin/sh\nwhile read -r l; do\n case \"$l\" in *x.slow*) sleep 1;; esac\n case \"$l\" in *x.boom*) echo '{\"jsonrpc\":\"2.0\",\"id\":1,\"error\":{\"code\":-1,\"message\":\"bad boom\"}}';; *) echo '{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"panes\":3}}';; esac\ndone\n";
    std::fs::write(&path, body).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    format!("{} {{dest}}", path.display())
}

/// Like [`fake_remote`], but answers `{"saw": <request line>}` so tests can see what arrived.
pub(crate) fn echo_remote(dir: &std::path::Path) -> String {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join("echo.sh");
    let body = "#!/bin/sh\nwhile read -r l; do\n case \"$l\" in *x.boom*) echo '{\"jsonrpc\":\"2.0\",\"id\":1,\"error\":{\"code\":-1,\"message\":\"bad boom\"}}';; *) printf '{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"saw\":%s}}\\n' \"$l\";; esac\ndone\n";
    std::fs::write(&path, body).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    format!("{} {{dest}}", path.display())
}
