//! `file://` URLs: parsing, encoding and the gate every URL passes before a system opener.

use std::path::{Path, PathBuf};

use crate::ext_browser::OpenerPlatform;
use crate::links::safety::{self, FileClass};

/// `true` for anything a system opener would read as a `file:` URL.
pub fn is_file_url(url: &str) -> bool {
    url.trim_start()
        .get(..5)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("file:"))
}

/// This machine's name as a `file://` URL may spell it (empty when unknown).
pub fn local_hostname() -> String {
    #[cfg(unix)]
    {
        let mut buf = [0u8; 256];
        // SAFETY: `buf` is writable for the length passed; the last byte stays NUL.
        let rc = unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len() - 1) };
        if rc != 0 {
            return String::new();
        }
        let len = buf.iter().position(|b| *b == 0).unwrap_or(buf.len());
        String::from_utf8_lossy(&buf[..len]).into_owned()
    }
    #[cfg(not(unix))]
    {
        std::env::var("COMPUTERNAME").unwrap_or_default()
    }
}

/// `true` when `authority` names this machine (empty, `localhost`, or `host`, ignoring case).
pub fn is_local_host(authority: &str, host: &str) -> bool {
    authority.is_empty()
        || authority.eq_ignore_ascii_case("localhost")
        || (!host.is_empty() && authority.eq_ignore_ascii_case(host))
}

/// The path a local `file://` URL names. The host must be empty, `localhost` or `host`.
pub fn parse_file_url(url: &str, host: &str) -> Result<PathBuf, String> {
    let url = url.trim();
    let rest = url
        .get(..7)
        .filter(|scheme| scheme.eq_ignore_ascii_case("file://"))
        .map(|_| &url[7..])
        .ok_or_else(|| "not a file:// URL".to_string())?;
    let rest = rest.split(['?', '#']).next().unwrap_or_default();
    let slash = rest
        .find('/')
        .ok_or_else(|| "file:// URL has no path".to_string())?;
    let (authority, path) = rest.split_at(slash);
    if !is_local_host(authority, host) {
        return Err("file:// URL names another host".to_string());
    }
    let bytes = percent_decode(path.as_bytes())?;
    // The same refusal as for a typed path, before anything looks the file up.
    let decoded = String::from_utf8_lossy(&bytes);
    if decoded.chars().any(char::is_control) {
        return Err("file:// URL contains a control character".to_string());
    }
    if decoded.chars().any(crate::links::is_hidden_char) {
        return Err("file:// URL contains invisible or direction-changing characters".to_string());
    }
    path_from_bytes(bytes)
}

fn percent_decode(raw: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(raw.len());
    let mut bytes = raw.iter().copied();
    let digit = |b: Option<u8>| b.and_then(|b| char::from(b).to_digit(16));
    while let Some(b) = bytes.next() {
        if b != b'%' {
            out.push(b);
            continue;
        }
        match (digit(bytes.next()), digit(bytes.next())) {
            (Some(high), Some(low)) => out.push((high * 16 + low) as u8),
            _ => return Err("file:// URL has a bad % escape".to_string()),
        }
    }
    Ok(out)
}

#[cfg(unix)]
fn path_from_bytes(bytes: Vec<u8>) -> Result<PathBuf, String> {
    use std::os::unix::ffi::OsStringExt;
    Ok(PathBuf::from(std::ffi::OsString::from_vec(bytes)))
}

#[cfg(not(unix))]
fn path_from_bytes(bytes: Vec<u8>) -> Result<PathBuf, String> {
    let text = String::from_utf8(bytes).map_err(|_| "file:// URL is not UTF-8".to_string())?;
    // `/C:/x` is how a drive path is spelled in a URL.
    let text = match text.as_bytes() {
        [b'/', drive, b':', ..] if drive.is_ascii_alphabetic() => &text[1..],
        _ => &text,
    };
    // Looking at a UNC or device path already contacts another machine.
    if text.starts_with(['/', '\\']) && text[1..].starts_with(['/', '\\']) {
        return Err("file:// URL names a network or device path".to_string());
    }
    Ok(PathBuf::from(text))
}

/// The percent-encoded `file://` URL of an absolute path.
pub fn file_url_for(path: &Path) -> String {
    #[cfg(unix)]
    let bytes = {
        use std::os::unix::ffi::OsStrExt;
        path.as_os_str().as_bytes().to_vec()
    };
    #[cfg(not(unix))]
    let bytes = path.to_string_lossy().replace('\\', "/").into_bytes();
    let mut url = String::from("file://");
    if bytes.first() != Some(&b'/') {
        url.push('/');
    }
    for b in bytes {
        if b.is_ascii_alphanumeric() || b"/-._~:".contains(&b) {
            url.push(char::from(b));
        } else {
            url.push_str(&format!("%{b:02X}"));
        }
    }
    url
}

/// Allows a `file://` URL to reach a system opener only when its target is plain data or a
/// directory, and returns the URL of exactly the file that was inspected. Reads the file system,
/// so it may block: never call it while rendering.
pub fn gate_file_url(url: &str) -> Result<String, String> {
    let path = parse_file_url(url, &local_hostname())?;
    let (target, meta) = safety::inspect(&path)
        .map_err(|e| format!("refusing to open {}: cannot inspect it: {e}", path.display()))?;
    let class = safety::classify_with(
        &target,
        &meta,
        OpenerPlatform::current(),
        &safety::current_pathext(),
    );
    match class {
        FileClass::Dir | FileClass::Text | FileClass::Binary => Ok(file_url_for(&target)),
        FileClass::Launchable { rule, .. } => Err(format!(
            "refusing to open launchable file {}: {rule}",
            target.display()
        )),
        FileClass::Special => Err(format!(
            "refusing to open special file {}",
            target.display()
        )),
    }
}

/// [`gate_file_url`] for `file:` URLs; every other URL passes through unchanged.
pub fn gate_if_file(url: &str) -> Result<String, String> {
    if is_file_url(url) {
        gate_file_url(url)
    } else {
        Ok(url.to_string())
    }
}

#[cfg(test)]
#[path = "fileurl_tests.rs"]
mod tests;
