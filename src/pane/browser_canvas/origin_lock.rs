//! Navigation lock for explorer windows (3X2, owner decision 3).
//!
//! A browser window that holds the explorer page (`http://127.0.0.1:PORT/explorer/...`) may not
//! be navigated anywhere else: not from the nav bar, `:browser open`, `browser.control`, nor by
//! the page itself. The 3D page runs with the SwiftShader flag and holds a scoped token; a
//! foreign page must never meet either. The lock follows the window's URL, so it also applies
//! after a session restore or a crash relaunch.

/// The authority (`127.0.0.1:PORT`) an explorer window is locked to, or `None` when `url` is not
/// an explorer page.
pub fn explorer_lock_for(url: &str) -> Option<String> {
    let rest = url.get(..7).filter(|s| s.eq_ignore_ascii_case("http://")).map(|_| &url[7..])?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    let port = authority.strip_prefix("127.0.0.1:")?;
    if port.is_empty() || port.len() > 5 || !port.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let path = tail.split(['?', '#']).next().unwrap_or("");
    (path == "/explorer" || path.starts_with("/explorer/")).then(|| authority.to_string())
}

/// `true` when `url` stays on the locked authority. Userinfo (`user@host`), other ports and
/// look-alike hosts all differ from the exact `127.0.0.1:PORT` text and are refused.
pub fn same_locked_origin(lock: &str, url: &str) -> bool {
    let Some(rest) = url.get(..7).filter(|s| s.eq_ignore_ascii_case("http://")).map(|_| &url[7..]) else {
        return false;
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    rest[..end] == *lock
}

/// What the browser's own pages look like: allowed under the lock because they show an error or
/// nothing, never a site.
pub fn is_neutral_page(url: &str) -> bool {
    url == "about:blank" || url.starts_with("chrome-error://")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_is_derived_only_from_explorer_loopback_urls() {
        assert_eq!(explorer_lock_for("http://127.0.0.1:4242/explorer/?n=abc").as_deref(), Some("127.0.0.1:4242"));
        assert_eq!(explorer_lock_for("http://127.0.0.1:4242/explorer").as_deref(), Some("127.0.0.1:4242"));
        assert_eq!(explorer_lock_for("HTTP://127.0.0.1:4242/explorer/").as_deref(), Some("127.0.0.1:4242"));
        for no in [
            "https://127.0.0.1:4242/explorer/",
            "http://127.0.0.1/explorer/",
            "http://127.0.0.1:4242/",
            "http://127.0.0.1:4242/explorerx",
            "http://localhost:4242/explorer/",
            "http://127.0.0.1:4242@evil.example/explorer/",
            "http://evil.example/explorer/",
            "about:blank",
            "",
        ] {
            assert_eq!(explorer_lock_for(no), None, "{no}");
        }
    }

    #[test]
    fn only_the_exact_authority_stays_inside() {
        let lock = "127.0.0.1:4242";
        for yes in ["http://127.0.0.1:4242/explorer/", "http://127.0.0.1:4242/anything?x#y", "http://127.0.0.1:4242"] {
            assert!(same_locked_origin(lock, yes), "{yes}");
        }
        for no in [
            "http://127.0.0.1:4243/",
            "https://127.0.0.1:4242/",
            "http://127.0.0.1:4242@evil.example/",
            "http://127.0.0.1:4242.evil.example/",
            "http://evil.example/",
            "http://127.0.0.1:4242\\@evil.example/",
            "javascript:alert(1)",
            "about:blank",
        ] {
            assert!(!same_locked_origin(lock, no), "{no}");
        }
    }
}
