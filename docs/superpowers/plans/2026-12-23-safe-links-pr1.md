# Safe Link & Path Opening, PR 1: Safety + Local Paths (Phase 72.1, LINK-01, LINK-02): Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Spec:** `docs/superpowers/specs/2026-12-23-safe-link-and-path-opening-design.md` (section 6 item 1).
**Baseline:** branch `feat/safe-links` @ `b977dcd`.

**Goal:** A launchable or special file is never handed to the system opener from any surface, including `file://` URLs (LINK-01). Right click on an existing local path shows a link menu whose default opens an editor or pager pane, and `:link-menu` / `:open-path` / `wm.command` / MCP reach the same actions (LINK-02).

**Not in PR 1:** hints open mode (LINK-03), `OSC 8` cell spans (LINK-04), remote open and the OSC 7 host (LINK-05).

**Architecture:** A new pure module `src/links/` holds path tokens, resolution, the safety classifier, `file://` handling and editor argv. Nothing launches a file without going through the classifier. The WM side generalises the URL menu into a link menu and adds `Action::OpenPath`, executed only through `WindowManager::apply`.

```
right click / left click / :link-menu / :open-path / wm.command / MCP
        -> Action::{LinkMenu, OpenPath, OpenUrl} -> WindowManager::apply
             remote pane origin?  -> Copy / Insert only (no stat, no open)
             resolve (links::path) -> inspect + classify (links::safety)
                Editor / Pager     -> program pane (argv, no shell) or built-in editor
                App / Reveal       -> allowed classes only; launcher seam; BILTERM_NO_BROWSER
                NewPaneHere/Copy/Insert
file:// URL -> links::fileurl::gate_file_url (host rule + classify) before ANY opener
```

---

## Global rules for every task

- TDD: write the listed tests, run them, see them fail, implement, see them pass, commit.
- No `pub` fields on `WindowManager` or `CompositePane`. `handle_wm_key_event` is not touched (menu keys go through `src/input/modal.rs`).
- Line ceiling is 1200 (hard). `src/colon_command/execute_wm.rs` (1190), `src/pane/mod.rs` (1186) and `src/wm/mod.rs` (1183) are nearly full: in `execute_wm.rs` add one-line match arms only, and add nothing to the other two.
- A task that adds or removes a file under `src/` runs `python3 scripts/arch-check.py --update` and commits the updated `docs/architecture/module-map.json` and `docs/CODEBASE_MAP.md` (the `arch` stage fails otherwise).
- `src/links/**` imports nothing from `wm`, `pane`, `ui` or `api`.
- No task writes a file at run time, so `secure_fs` is not needed.
- Cargo runs are quiet (`-q`). Gate: `scripts/verify.sh --only <stages>` prints one line.

## Decisions taken where the spec is silent or contradicts itself

**Owner approved 2026-12-23:** A1 (editor/pager for launchable text), A2 (binary default = pager), A3 (API gates everything but Copy/Insert), A4 (`open_path_local` capability), A10 (temporary `uniformity_exceptions` entry, closed by PR 2); left click on a path stays `select` (open-on-click opt-in); Windows unions the built-in list with `PATHEXT` (Task 2). A5-A9 stand as written.

| # | Point | Choice |
|---|-------|--------|
| A1 | Spec 4.4 gives launchable rows Copy/Insert only, but `.py`, `.sh`, `.js` are launchable and tracebacks are a primary case | A launchable **regular text file** keeps Editor and Pager rows. Never App or Reveal. Launchable binaries and bundles: Copy/Insert only |
| A2 | Spec table makes "default app" the Enter/click default for binaries; the owner said "system app only from the menu", "pager otherwise" | `OpenHow::Default` for a binary is **Pager**; App is the second menu row. `Default` never resolves to App or Reveal |
| A3 | Spec puts only `app`/`reveal` behind the write gate; editor file verbs over the API already need `allow_config_write` | For API callers every `OpenHow` except `Copy` and `Insert` is gated |
| A4 | The default Unix UI is the thin client, and the host cannot tell a local client from `--remote` | New client capability `open_path_local`, sent only for `Transport::Local`. Without it: no App/Reveal, no `file://` open |
| A5 | `path_click = "select"` "(today)": today a click on a path does nothing visible | `select` selects the path's whole extent, like `url_click = "select"`; `off` disables both path clicks. `url_click_modifier` applies to paths too |
| A6 | Left click on a `file://` URL: URL or Path? | Left click stays `OpenUrl` (gated). Right click shows the path menu |
| A7 | `OpenHow` has no value for "no verb given" | Add `OpenHow::Default` |
| A8 | `main.rs:42` has no `/`, so today's `is_path_token` misses it | Also accept `name.ext:LINE[:COL]` (existence still required) |
| A9 | Pager position syntax is unspecified | `+LINE` for `less` only; other pagers get the path |
| A10 | Keyboard route before hints mode (PR 2) | Copy-mode cursor + `:link-menu` / palette, then menu keys. No new chord; record this as a PR 1 `uniformity_exceptions` entry |

**Known limits left for PR 4:** OSC 7 still drops the host, so a manual `ssh` typed into a local pane is treated as local (launch rules still apply).

## File map

### Create

| File | Responsibility |
|------|----------------|
| `src/links/mod.rs` | `LinkTarget`, `LinkSpan`, `OpenHow`; module list |
| `src/links/path.rs` | Path tokens, `:LINE[:COL]` forms, resolution (I/O only in `resolve`) |
| `src/links/safety.rs` | `FileClass`, launchable table, `classify` (pure), `inspect` |
| `src/links/fileurl.rs` | `file://` parse/encode, host rule, `gate_file_url` |
| `src/links/editor.rs` | Editor/pager resolution and argv (pure) |
| `src/links/{path,safety,fileurl,editor}_tests.rs` | Unit tests |
| `src/config/links.rs` | `[links]` section |
| `src/vt/link_hit.rs` | `VtParser::link_span_at` |
| `src/wm/link_menu.rs` | `Action::LinkMenu` executor and rows (moved out of `url_open.rs`) |
| `src/wm/open_path.rs` (+ `open_path_tests.rs`) | `Action::OpenPath` executor, program panes, path launcher seam |
| `src/colon_command/parse_links.rs` | `:link-menu`, `:url-menu`, `:open-path` |
| `tests/link_surfaces.rs` | `UNI-R01` parity and write gate |

### Modify

| File | Change |
|------|--------|
| `src/lib.rs` | `pub mod links;` |
| `src/vt/{mod,detect,url_detect}.rs` | Register `link_hit`; use `links::path::is_path_token`; share `logical_lines` |
| `src/url_open.rs` | `open_url` gates `file://` |
| `src/wm/url_open.rs` | Gate in `execute_open_url`; menu code moves out; `local_files` on `UrlOpenTarget::Client` |
| `src/colon_command/execute_web.rs` | Gate `file://` in `execute_web_open_external` |
| `src/colon_command/{mod,parse,execute_wm}.rs` | Wire parser and executors |
| `src/action.rs`, `src/action_tests.rs` | `LinkMenu` (renamed from `UrlMenu`), `OpenPath` |
| `src/wm/wm_accessors.rs` | Write gate |
| `src/wm/overlays.rs`, `src/wm/overlays_tests.rs` | `Overlay::LinkMenu`, `render_link_menu` |
| `src/ui/url_menu_ui.rs` -> `src/ui/link_menu_ui.rs`, `src/ui/mod.rs` | Rename; greyed reason row |
| `src/input/{url_mouse,mouse,modal}.rs` | Link hit test, `path_click`, menu keys |
| `src/pane/scroll.rs` | `known_cwd()` |
| `src/config/mod.rs` | `links` field |
| `src/api/host_compose.rs` | Set `local_files` from the client capability |
| `src/attach/sideband.rs`, `src/thin/{mod,session_core}.rs`, `src/thin/gui/mod.rs` | `open_path_local` |
| `src/pane/completion.rs`, `src/ui/help_catalog.rs`, `src/ui/help_catalog_data.rs`, `src/command_registry.rs` | Catalog rows |
| `docs/user-guide/18-mouse-selection-and-urls.md`, `docs/user-guide/06-keyboard-mouse-and-command-reference.md`, `AGENTS.md` | Docs |

---

### Task 1: Path tokens and resolution

**Files:** Create `src/links/mod.rs`, `src/links/path.rs`, `src/links/path_tests.rs`. Modify `src/lib.rs`, `src/vt/detect.rs`.

- [ ] **Step 1: Failing tests** (`path_tests.rs`, attached with `#[cfg(test)] #[path = "path_tests.rs"] mod tests;`)

```rust
fn p(raw: &str, line: Option<u32>, col: Option<u32>) -> PathRef { PathRef { raw: raw.into(), line, col } }

#[test]
fn parses_line_col_forms() {
    for (input, want) in [
        ("src/main.rs:42:7", p("src/main.rs", Some(42), Some(7))),
        ("src/main.rs:42:7:", p("src/main.rs", Some(42), Some(7))),
        ("src/a.rs:12:let", p("src/a.rs", Some(12), None)),
        ("src/a.cs(3,9)", p("src/a.cs", Some(3), Some(9))),
        ("(./build.log).", p("./build.log", None, None)),
        ("~/notes.md,", p("~/notes.md", None, None)),
        ("main.rs:42", p("main.rs", Some(42), None)),
    ] { assert_eq!(parse_path_token(input), Some(want), "{input}"); }
    for no in ["README", "v1.2:3x", "https://a.b/c", "10.0.0.1:22", "a/b\x1b"] {
        assert_eq!(parse_path_token(no), None, "{no:?}");
    }
}

#[test]
fn finds_python_traceback_line_number() {
    let line = r#"  File "app/x.py", line 12, in <module>"#;
    let col = line.find("app").unwrap();
    assert_eq!(path_at(line, col).unwrap().2, p("app/x.py", Some(12), None));
}

#[test]
fn resolves_absolute_tilde_relative_and_diff_prefix() {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("src")).unwrap();
    std::fs::write(d.path().join("src/a.rs"), "x").unwrap();
    let want = canonical(&d.path().join("src/a.rs")).unwrap();
    for raw in ["src/a.rs", "a/src/a.rs", "b/src/a.rs", "~/src/a.rs", want.to_str().unwrap()] {
        assert_eq!(resolve(raw, Some(d.path()), Some(d.path())).unwrap(), want, "{raw}");
    }
    assert_eq!(resolve("src/a.rs", None, None), Err(ResolveError::NoCwd));
    assert_eq!(resolve("src/nope.rs", Some(d.path()), None), Err(ResolveError::NotFound));
}
```

Run `cargo test -q --lib links::path`. Expected: compile failure.

- [ ] **Step 2: Implement.** `mod.rs`: `pub mod path;`. In `path.rs`:
  - `pub struct PathRef { pub raw: String, pub line: Option<u32>, pub col: Option<u32> }`
  - Move `is_path_token` from `src/vt/detect.rs` here as `pub fn is_path_token`; `detect.rs` imports it (behaviour of `detect_visible_hints` unchanged).
  - `pub fn split_position(s: &str) -> PathRef` (trailing `:L[:C]` or `(L,C)`, used for explicit command arguments).
  - `pub fn parse_path_token(token: &str) -> Option<PathRef>`: trim wrapping `([<"'` and trailing `.,;:)]>"'`; cut position (text after it is ignored); require `is_path_token`, or A8; refuse control characters and `://`.
  - `pub fn path_at(line: &str, byte_col: usize) -> Option<(usize, usize, PathRef)>`: whitespace token under the column; apply `", line N"` when the token was quoted.
  - `pub fn canonical(p: &Path) -> std::io::Result<PathBuf>`: `fs::canonicalize`, stripping a `\\?\` prefix on Windows.
  - `pub fn resolve(raw: &str, cwd: Option<&Path>, home: Option<&Path>) -> Result<PathBuf, ResolveError>`: absolute; `~/`; else join cwd; if `symlink_metadata` fails retry without a leading `a/` or `b/`; return `canonical` (a dangling symlink is `NotFound`).

- [ ] **Step 3:** `python3 scripts/arch-check.py --update`; `scripts/verify.sh --only clippy unit arch`.
- [ ] **Step 4:** Commit `feat(72.1): pure path token and resolution module`.

---

### Task 2: Safety classifier

**Files:** Create `src/links/safety.rs`, `src/links/safety_tests.rs`. Modify `src/links/mod.rs`.

- [ ] **Step 1: Failing tests**

```rust
use crate::ext_browser::OpenerPlatform::{Linux, MacOs, Windows};

fn file(mode: u32, head: &[u8]) -> FileMeta { FileMeta { kind: EntryKind::File, unix_mode: Some(mode), head: head.to_vec() } }

#[test]
fn every_listed_extension_is_launchable_on_every_platform() {
    for ext in "desktop sh bash zsh fish py pl rb php jar appimage run bin exe com bat cmd ps1 psm1 \
                vbs vbe js jse wsf wsh msi msp lnk url scr cpl hta reg app command tool workflow \
                terminal scpt pkg mpkg".split_whitespace() {
        for plat in [Linux, MacOs, Windows] {
            for name in [format!("x.{ext}"), format!("X.{}", ext.to_uppercase())] {
                let c = classify(Path::new(&name), &file(0o644, b"hi"), plat);
                assert!(matches!(c, FileClass::Launchable { .. }), "{name} {plat:?} {c:?}");
            }
        }
    }
}

#[test]
fn exec_bit_is_launchable_on_unix_only() {
    let m = file(0o755, b"hi");
    assert_eq!(classify(Path::new("tool-x"), &m, Linux), FileClass::Launchable { rule: LaunchRule::ExecBit, text: true });
    assert_eq!(classify(Path::new("tool-x"), &m, Windows), FileClass::Text);
}

#[test]
fn windows_trailing_dots_and_spaces_do_not_hide_an_extension() {
    for n in ["x.exe.", "x.bat ", "x.txt:evil.exe"] {
        assert!(matches!(classify(Path::new(n), &file(0o644, b"a"), Windows), FileClass::Launchable { .. }), "{n}");
    }
}

#[test]
fn windows_pathext_entries_are_launchable_too() {
    let extra = pathext_extensions(Some(".COM;.EXE;.FOO; ;.Bar"));
    assert_eq!(extra, vec!["com", "exe", "foo", "bar"]);
    let m = file(0o644, b"a");
    assert!(matches!(classify_with(Path::new("x.foo"), &m, Windows, &extra), FileClass::Launchable { rule: LaunchRule::PathExt(_), .. }));
    // PATHEXT is a Windows rule only
    assert_eq!(classify_with(Path::new("x.foo"), &m, Linux, &extra), FileClass::Text);
    assert_eq!(pathext_extensions(None), Vec::<String>::new());
}

#[test]
fn mac_bundle_directories_and_plain_directories() {
    let dir = FileMeta { kind: EntryKind::Dir, unix_mode: Some(0o755), head: vec![] };
    assert!(matches!(classify(Path::new("Evil.app"), &dir, MacOs), FileClass::Launchable { rule: LaunchRule::MacBundle(_), text: false }));
    assert_eq!(classify(Path::new("src"), &dir, Linux), FileClass::Dir);
}

#[test]
fn sniffs_text_and_binary() {
    assert_eq!(classify(Path::new("a.log"), &file(0o644, "héllo".as_bytes()), Linux), FileClass::Text);
    assert_eq!(classify(Path::new("a"), &file(0o644, b"ab\0cd"), Linux), FileClass::Binary);
    assert_eq!(classify(Path::new("a"), &file(0o644, &[0xff; 64]), Linux), FileClass::Binary);
    // a multi-byte character cut at the 8 KiB boundary stays text
    let mut head = vec![b'a'; 8191]; head.push(0xc3);
    assert_eq!(classify(Path::new("a"), &file(0o644, &head), Linux), FileClass::Text);
}

#[cfg(unix)]
#[test]
fn symlink_to_launchable_is_classified_by_target_and_fifo_is_special_without_blocking() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("real.desktop"), "[Desktop Entry]\n").unwrap();
    std::os::unix::fs::symlink(d.path().join("real.desktop"), d.path().join("notes.txt")).unwrap();
    let (target, meta) = inspect(&d.path().join("notes.txt")).unwrap();
    assert!(target.ends_with("real.desktop"));
    assert!(matches!(classify(&target, &meta, Linux), FileClass::Launchable { .. }));
    let fifo = d.path().join("f");
    let c = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    let (t, m) = inspect(&fifo).unwrap(); // must return: a fifo is never opened
    assert_eq!(classify(&t, &m, Linux), FileClass::Special);
}
```

- [ ] **Step 2: Implement.**

```rust
pub const SNIFF_BYTES: usize = 8 * 1024;
pub enum EntryKind { File, Dir, Special }
pub struct FileMeta { pub kind: EntryKind, pub unix_mode: Option<u32>, pub head: Vec<u8> }
pub enum LaunchRule { ExecBit, Extension(&'static str), PathExt(String), MacBundle(&'static str) }
pub enum FileClass { Dir, Text, Binary, Launchable { rule: LaunchRule, text: bool }, Special }
pub fn classify(path: &Path, meta: &FileMeta, platform: OpenerPlatform) -> FileClass; // = classify_with(.., &[])
pub fn classify_with(path: &Path, meta: &FileMeta, platform: OpenerPlatform, pathext: &[String]) -> FileClass;
pub fn pathext_extensions(raw: Option<&str>) -> Vec<String>; // pure: split on ';', trim, strip '.', lowercase, drop empties
pub fn current_pathext() -> Vec<String>; // Windows: pathext_extensions(env PATHEXT); elsewhere empty
pub fn inspect(path: &Path) -> std::io::Result<(PathBuf, FileMeta)>; // canonical target; reads head of regular files only
```

  - One `const LAUNCHABLE_EXTENSIONS` (the list in the test), applied on every platform. Per platform: exec bit (Linux, macOS; regular files only); bundle directories `app workflow terminal pkg mpkg` (all platforms, conservative); Windows name normalisation (trailing dots/spaces, `:stream`).
  - Windows: the extension is also checked against `PATHEXT` (owner 2026-12-23: "union with PATHEXT"); every non-test caller uses `classify_with(.., &current_pathext())`. `LaunchRule::PathExt` displays as "extension .foo (PATHEXT)".
  - Text: no NUL and replacement characters are at most 5% of `from_utf8_lossy` characters.
  - `LaunchRule` implements `Display` ("executable bit", "extension .desktop", "application bundle .app"); refusals print it.

- [ ] **Step 3:** arch-check update; `scripts/verify.sh --only clippy unit arch`.
- [ ] **Step 4:** Commit `feat(72.1): file safety classifier with launchable table`.

---

### Task 3: Route every `file://` open through the classifier (closes the safety bug)

**Files:** Create `src/links/fileurl.rs`, `src/links/fileurl_tests.rs`. Modify `src/links/mod.rs`, `src/url_open.rs`, `src/wm/url_open.rs`, `src/wm/url_open_tests.rs`, `src/colon_command/execute_web.rs`.

- [ ] **Step 1: Failing tests**

```rust
// fileurl_tests.rs
#[test]
fn file_host_rule() {
    for ok in ["file:///etc/hosts", "file://localhost/etc/hosts", "FILE://LocalHost/etc/hosts", "file://myhost/etc/hosts"] {
        assert_eq!(parse_file_url(ok, "myhost").unwrap(), PathBuf::from("/etc/hosts"), "{ok}");
    }
    for bad in ["file://otherhost/etc/hosts", "file://myhost.evil/x", "file:///a%00b", "file:///a%0ab", "file:///a%zz"] {
        assert!(parse_file_url(bad, "myhost").is_err(), "{bad}");
    }
    assert_eq!(parse_file_url("file:///tmp/a%20b.txt#L3", "h").unwrap(), PathBuf::from("/tmp/a b.txt"));
}

// url_open_tests.rs  (regression for the unchecked file:// bug)
#[cfg(unix)]
#[test]
fn file_urls_to_launchable_files_never_reach_the_opener() {
    use std::os::unix::fs::PermissionsExt;
    let (mut wm, log) = recording_wm();
    let d = tempfile::tempdir().unwrap();
    let desktop = d.path().join("x.desktop");
    std::fs::write(&desktop, "[Desktop Entry]\nExec=id\n").unwrap();
    let exe = d.path().join("run-me");
    std::fs::write(&exe, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    for (path, rule) in [(&desktop, ".desktop"), (&exe, "executable bit")] {
        let url = format!("file://{}", path.display());
        wm.apply(Action::OpenUrl { url: Some(url.clone()), browser: None }).unwrap();
        assert!(status(&wm).contains(rule), "{}", status(&wm));
        wm.apply(Action::UrlMenu(UrlMenuOp::Open { url: Some(url.clone()), at: None })).unwrap();
        wm.apply(Action::UrlMenu(UrlMenuOp::Pick(Some(0)))).unwrap();
        wm.apply(Action::WebOpenExternal { url: Some(url) }).unwrap();
    }
    assert!(log.lock().unwrap().is_empty(), "opener must never be called");
}

#[cfg(unix)]
#[test]
fn file_urls_to_text_files_open_and_remote_hosts_or_panes_do_not() {
    let (mut wm, log) = recording_wm();
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("n.txt");
    std::fs::write(&f, "hi").unwrap();
    wm.apply(Action::OpenUrl { url: Some(format!("file://{}", f.display())), browser: None }).unwrap();
    assert_eq!(log.lock().unwrap().len(), 1);
    wm.apply(Action::OpenUrl { url: Some(format!("file://otherhost{}", f.display())), browser: None }).unwrap();
    wm.active_pane_mut().set_remote_target(Some("u@box".into()));
    wm.apply(Action::OpenUrl { url: Some(format!("file://{}", f.display())), browser: None }).unwrap();
    assert_eq!(log.lock().unwrap().len(), 1);
}
```

Also add `system_opener_entry_point_refuses_launchable_file_urls` in `fileurl_tests.rs`: `crate::url_open::open_url("file://<tmp>/x.desktop", None)` returns `Err` naming `.desktop` (it must fail before any spawn).

- [ ] **Step 2: Implement.**
  - `fileurl.rs`: `local_hostname()` (`libc::gethostname` on Unix, `COMPUTERNAME` on Windows); `parse_file_url(url, host) -> Result<PathBuf, String>` (empty, `localhost` or exact local host, case-insensitive; percent-decode; drop query/fragment; refuse control characters; strip the slash before a Windows drive letter); `file_url_for(path: &Path) -> String` (percent-encoded, passes `validate_open_url`); `gate_file_url(url) -> Result<String, String>`: parse, `inspect`, `classify`, allow only `Text | Binary | Dir`, return `file_url_for(canonical)` so the opener gets exactly the file that was checked.
  - `pub(crate) fn gate_if_file(url: &str) -> Result<String, String>` (non-`file:` passes through).
  - Call it in `url_open::open_url` (after `validate_open_url`; this is what a thin client runs), in `WindowManager::execute_open_url` (before `dispatch_url_open`; first refuse `file:` when `pane_origin(active_pane_id()).is_remote()`), and in `execute_web_open_external` (after `validate_external_url`).
  - `execute_web_open_external` has no opener seam and is headless in the test, so also assert its status names the rule.

- [ ] **Step 3:** arch-check update; `scripts/verify.sh --only clippy unit arch t:api_conformance`.
- [ ] **Step 4:** Commit `fix(72.1): classify file:// targets before any system opener`.

---

### Task 4: Thin clients: only a local client may open files

**Files:** `src/attach/sideband.rs`, `src/thin/mod.rs`, `src/thin/gui/mod.rs`, `src/thin/session_core.rs`, `src/thin/session_core_tests.rs`, `src/api/host_compose.rs`, `src/wm/url_open.rs`, `src/wm/url_open_tests.rs`, `src/attach/url_route_tests.rs`.

- [ ] **Step 1: Failing tests**

```rust
// url_open_tests.rs
#[test]
fn file_urls_need_a_local_client() {
    let (mut wm, _log) = recording_wm();
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("n.txt"), "hi").unwrap();
    let url = crate::links::fileurl::file_url_for(&d.path().join("n.txt"));
    wm.set_url_open_target(UrlOpenTarget::Client { browsers: vec![], can_open: true, local_files: false });
    wm.apply(Action::OpenUrl { url: Some(url.clone()), browser: None }).unwrap();
    assert!(wm.take_client_url_opens().is_empty());
    wm.set_url_open_target(UrlOpenTarget::Client { browsers: vec![], can_open: true, local_files: true });
    wm.apply(Action::OpenUrl { url: Some(url), browser: None }).unwrap();
    assert_eq!(wm.take_client_url_opens().len(), 1);
}
```

In `session_core_tests.rs` (same harness as the existing `Applied::OpenUrl` gesture test): `remote_transport_client_ignores_file_urls_from_the_host`: with `local_files == false` and a recent gesture, `Applied::OpenUrl { url: "file:///etc/hosts".into(), browser: None }` never calls the sink's `open_url`; with `true` it does.

- [ ] **Step 2: Implement.**
  - `sideband.rs`: `pub const CAP_OPEN_PATH_LOCAL: &str = "open_path_local";`
  - Add it to the `extra_caps` built in `src/thin/mod.rs` and `src/thin/gui/mod.rs` only when the transport is `Transport::Local`; store the same boolean as `local_files` in the session state that holds `last_gesture`, and check it in the `Applied::OpenUrl` arm.
  - `UrlOpenTarget::Client` gains `local_files: bool`; `host_compose.rs` sets it from `client_has_cap(client, CAP_OPEN_PATH_LOCAL)`; `dispatch_url_open` refuses `file:` without it. Update the existing constructors in `url_open_tests.rs`.
  - No message type or wire shape changes, so golden vectors are untouched.

- [ ] **Step 3:** `scripts/verify.sh --only clippy unit t:thin_client_e2e t:thin_remote_e2e t:host_compose_parity`.
- [ ] **Step 4:** Commit `fix(72.1): thin clients open files only over the local transport`.

---

### Task 5: `[links]` config and editor resolution

**Files:** Create `src/config/links.rs`, `src/links/editor.rs`, `src/links/editor_tests.rs`. Modify `src/config/mod.rs`, `src/links/mod.rs`.

- [ ] **Step 1: Failing tests**

```rust
// config/links.rs
#[test]
fn defaults_and_toml() {
    let c: crate::config::BiltermConfig = toml::from_str("").unwrap();
    assert_eq!((c.links.path_click, c.links.hints_default), (PathClick::Select, HintsDefault::Open));
    assert!(c.links.editor.is_empty() && c.links.pager.is_empty());
    let c: crate::config::BiltermConfig =
        toml::from_str("[links]\npath_click=\"open\"\nhints_default=\"insert\"\neditor=\"code -w\"\n").unwrap();
    assert_eq!((c.links.path_click, c.links.editor.as_str()), (PathClick::Open, "code -w"));
}

// links/editor_tests.rs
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
fn pager_order_and_no_shell() {
    assert_eq!(resolve_pager("", None), argv(&["less"]));
    assert_eq!(resolve_pager("", Some("more")), argv(&["more"]));
    assert_eq!(pager_argv(&argv(&["less"]), "/w/a", Some(3)), argv(&["less", "+3", "/w/a"]));
    // metacharacters are plain argv words, never a shell line
    assert_eq!(resolve_editor("vim; rm", None, None), EditorChoice::External(argv(&["vim;", "rm"])));
}
```

- [ ] **Step 2: Implement** `LinksConfig { path_click: PathClick, hints_default: HintsDefault, editor: String, pager: String }` with `#[serde(default)]`, kebab-case enums and `Default`, modelled on `src/config/browser.rs`; add `pub links: LinksConfig` to `BiltermConfig` and its `Default`. Do **not** add `links.*` to the `:set` key table (an editor value is a command; it must not be settable over the API). Implement the pure functions in `editor.rs` (split on whitespace; basename without `.exe` selects the table row).
- [ ] **Step 3:** arch-check update; `scripts/verify.sh --only clippy unit arch t:api_config_commands`.
- [ ] **Step 4:** Commit `feat(72.1): [links] config and editor/pager argv resolution`.

---

### Task 6: `UrlMenu` becomes `LinkMenu` (`:url-menu` stays as alias)

**Files:** Create `src/wm/link_menu.rs`, `src/colon_command/parse_links.rs`. Rename `src/ui/url_menu_ui.rs` -> `src/ui/link_menu_ui.rs`. Modify `src/wm/url_open.rs`, `src/wm/url_open_tests.rs`, `src/wm/mod.rs` (module line only, no net growth past 1200), `src/wm/overlays.rs`, `src/wm/overlays_tests.rs`, `src/wm/wm_accessors.rs`, `src/ui/mod.rs`, `src/input/{url_mouse,modal,mouse}.rs`, `src/action.rs`, `src/action_tests.rs`, `src/colon_command/{mod,parse,execute_wm}.rs`, `src/pane/completion.rs`, `src/ui/help_catalog.rs`, `src/ui/help_catalog_data.rs`, `src/command_registry.rs`, `src/attach/url_route_tests.rs`, `src/input/url_mouse_tests.rs`.

- [ ] **Step 1: Failing test** (`url_open_tests.rs`)

```rust
#[test]
fn link_menu_and_url_menu_alias_parse_to_the_same_action() {
    let p = |s: &str| parse_colon_command(s);
    for tail in ["", " next", " prev", " pick 2", " close", " copy", " https://a.b"] {
        assert_eq!(p(&format!(":link-menu{tail}")), p(&format!(":url-menu{tail}")), "{tail}");
    }
    assert_eq!(p(":link-menu copy"), Some(Ok(Action::LinkMenu(LinkMenuOp::CopyTarget))));
}
```

- [ ] **Step 2: Implement.** Rename `Action::UrlMenu` -> `Action::LinkMenu`, `UrlMenuOp` -> `LinkMenuOp` (new variant `CopyTarget`: the Copy row of the open menu, else the target under the copy cursor), `UrlMenuState` -> `LinkMenuState`, `UrlMenuItem` -> `LinkMenuItem` (`Open` -> `OpenUrl`), `Overlay::UrlMenu` -> `Overlay::LinkMenu`, `render_url_menu` -> `render_link_menu`, `wm.url_menu()` -> `wm.link_menu()`. Move the menu code from `wm/url_open.rs` to `wm/link_menu.rs`, and the `url-menu` parse arm to `parse_links.rs` (heads `link-menu | linkmenu | url-menu | urlmenu`). `colon_form()` emits `:link-menu ...`. Completion and palette: add `:link-menu` rows (`next prev pick close copy`), keep the `:url-menu` completion row, add an `EXTRA` alias row `:url-menu` -> `:link-menu`; update both help lines. No behaviour change otherwise: every existing menu assertion stays, with new names.
- [ ] **Step 3:** arch-check update; `scripts/verify.sh --only clippy unit arch t:phase51_palette_parity t:host_compose_parity`.
- [ ] **Step 4:** Commit `refactor(72.1): generalise URL menu into LinkMenu, keep :url-menu alias`.

---

### Task 7: `Action::OpenPath` with Copy/Insert, remote rule, write gate and command surfaces

**Files:** Create `src/wm/open_path.rs`, `src/wm/open_path_tests.rs`. Modify `src/links/mod.rs` (`OpenHow`), `src/action.rs`, `src/action_tests.rs`, `src/colon_command/{parse_links,execute_wm}.rs`, `src/wm/wm_accessors.rs`, `src/wm/mod.rs` (module line), `src/pane/completion.rs`, `src/ui/help_catalog.rs`, `src/ui/help_catalog_data.rs`.

- [ ] **Step 1: Failing tests** (`open_path_tests.rs`)

```rust
fn op(path: &str, how: OpenHow) -> Action { Action::OpenPath { path: path.into(), line: None, col: None, how } }

#[test]
fn parses_open_path_and_round_trips() {
    assert_eq!(parse_colon_command(":open-path src/a.rs:4:2 pager"),
        Some(Ok(Action::OpenPath { path: "src/a.rs".into(), line: Some(4), col: Some(2), how: OpenHow::Pager })));
    assert_eq!(parse_colon_command(":open-path my notes.md"), Some(Ok(op("my notes.md", OpenHow::Default))));
    for how in [OpenHow::Default, OpenHow::Editor, OpenHow::Pager, OpenHow::App, OpenHow::Reveal, OpenHow::NewPaneHere, OpenHow::Copy, OpenHow::Insert] {
        let a = op("/w/a.rs", how);
        assert_eq!(parse_colon_command(&a.colon_form()), Some(Ok(a.clone())));
    }
}

#[test]
fn copy_and_insert_quote_but_never_submit() {
    let mut wm = WindowManager::new_headless(24, 80);
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("a b.txt"), "x").unwrap();
    wm.active_pane_mut().set_tracked_cwd(Some(d.path().to_path_buf()));
    wm.apply(op("a b.txt", OpenHow::Insert)).unwrap();
    assert!(wm.active_pane().prompt().text().contains("a b.txt'"));
}

#[test]
fn remote_pane_allows_only_copy_and_insert_without_touching_the_local_file() {
    let mut wm = WindowManager::new_headless(24, 80);
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("a.txt");
    std::fs::write(&f, "x").unwrap();
    wm.active_pane_mut().set_remote_target(Some("u@box".into()));
    let before = wm.pane_count();
    for how in [OpenHow::Default, OpenHow::Editor, OpenHow::Pager, OpenHow::App, OpenHow::Reveal, OpenHow::NewPaneHere] {
        let e = wm.apply_automation(op(f.to_str().unwrap(), how), None).unwrap_err();
        assert!(e.contains("remote"), "{how:?}: {e}");
    }
    assert_eq!(wm.pane_count(), before);
    // Copy works for a path that does not exist locally: proof it is not stat'ed
    wm.apply_automation(op("/no/such/remote/file", OpenHow::Copy), None).unwrap();
}

#[test]
fn api_callers_may_only_copy_and_insert_without_the_write_gate() {
    let mut wm = WindowManager::new_headless(24, 80);
    for how in [OpenHow::Default, OpenHow::Editor, OpenHow::Pager, OpenHow::App, OpenHow::Reveal, OpenHow::NewPaneHere] {
        assert!(wm.config_write_denied(&op("/w/a", how)).is_some(), "{how:?}");
    }
    for how in [OpenHow::Copy, OpenHow::Insert] {
        assert!(wm.config_write_denied(&op("/w/a", how)).is_none());
    }
    wm.config_mut().api.allow_config_write = true;
    assert!(wm.config_write_denied(&op("/w/a", OpenHow::App)).is_none());
}
```

In `src/action_tests.rs`: add the match arm `Action::OpenPath { .. } => Some(":open-path /tmp/x copy")` and samples for every `OpenHow` in `every_action_is_reachable_from_keymap_colon_or_rpc`.

- [ ] **Step 2: Implement.**
  - `OpenHow { Default, Editor, Pager, App, Reveal, NewPaneHere, Copy, Insert }` with `parse`/`as_str` (`here` = NewPaneHere).
  - `parse_links.rs`: `:open-path <path>[:L[:C]] [verb]`: a final verb word is removed, the rest is joined with one space, surrounding quotes removed, then `split_position`.
  - `WindowManager::execute_open_path(path, line, col, how) -> bool` delegating to a private `open_path_from(pane_id, ...)` (the menu passes its own pane in Task 11). Order: (1) refuse control characters; (2) **if `pane_origin(pane).is_remote()`**: Copy/Insert on the raw string, else error "path is on a remote host"; (3) `known` cwd, `resolve`, `inspect`, `classify`; (4) verb. In this task the other verbs return "not available yet" (filled by Tasks 8 and 9).
  - Cwd here is `pane.tracked_cwd()` / `vt().reported_cwd()`; Task 10 replaces this with `known_cwd()`.
  - Insert: POSIX single-quote the path when it has characters outside `[A-Za-z0-9/._~-]`; directories insert `cd <path> ` (the "cd here" row). Refuse `is_read_only()` and `is_injection_password_locked()`. Into the prompt via `prompt_mut().insert_str`; when the pane is in raw passthrough or alternate screen, `write_input` the bytes. Never append a newline.
  - Copy: `record_yank` + `sync_clipboard_records`, as the URL menu does.
  - Result: status line, `set_command_data` JSON `{ok,message,path}`, `record_automation_error` on failure (copy the tail of `execute_open_url`).
  - `config_write_denied`: deny `Action::OpenPath` unless `how` is `Copy` or `Insert`.
  - `execute_wm.rs`: one line `ColonCommand::OpenPath { .. } => wm.execute_open_path_action(&cmd),` (helper destructures).
  - Completion `(":open-path", &[])`; palette `(":open-path ", "—", "Open a path: editor, pager, app, reveal, here, copy or insert")`; help line.

- [ ] **Step 3:** arch-check update; `scripts/verify.sh --only clippy unit arch t:action_reachability t:phase51_palette_parity`.
- [ ] **Step 4:** Commit `feat(72.1): Action::OpenPath with copy/insert, remote refusal and write gate`.

---

### Task 8: Editor pane, pager pane, new pane here

**Files:** `src/wm/open_path.rs`, `src/wm/open_path_tests.rs`.

- [ ] **Step 1: Failing tests**

```rust
#[test]
fn editor_and_pager_open_program_panes_with_argv_and_parent_cwd() {
    let mut wm = WindowManager::new_headless(50, 200);
    wm.config_mut().links.editor = "vim".into();
    wm.config_mut().links.pager = "less".into();
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("a.rs"), "x\n").unwrap();
    let full = crate::links::path::canonical(&d.path().join("a.rs")).unwrap();
    for (how, prog) in [(OpenHow::Editor, "vim"), (OpenHow::Pager, "less")] {
        let before = wm.pane_count();
        wm.apply(Action::OpenPath { path: full.display().to_string(), line: Some(3), col: None, how }).unwrap();
        assert_eq!(wm.pane_count(), before + 1);
        let data = wm.take_command_data().unwrap();
        assert!(data.contains(&format!("\"argv\":[\"{prog}\",\"+3\"")), "{data}");
    }
}

#[test]
fn program_pane_config_is_argv_without_a_shell() {
    let c = program_pane_config(vec!["vim".into(), "+3".into(), "/w/a b;rm".into()], PathBuf::from("/w"), 24, 80);
    assert_eq!((c.program.as_str(), c.args.as_slice()), ("vim", ["+3".to_string(), "/w/a b;rm".to_string()].as_slice()));
    assert_eq!(c.cwd.as_deref(), Some(Path::new("/w")));
}

#[test]
fn builtin_editor_opens_the_file_at_the_line() {
    // config editor = "builtin": editor_pane_ids() gains one pane whose cursor line is 2 (0-based)
}

#[test]
fn default_verb_is_editor_for_text_pager_for_binary_new_pane_for_dir() {
    // assert the argv[0] / pane count for a text file, a file containing NUL, and a directory
}

#[test]
fn launchable_text_opens_in_editor_but_launchable_binary_and_special_do_not() {
    // x.sh opens in the editor; x.bin with NUL bytes and a fifo (unix) are refused naming the rule
}
```

The last three are written out fully with real assertions (`wm.editor_pane_ids()`, `wm.pane(id).unwrap().editor()`).

- [ ] **Step 2: Implement.**
  - `fn program_pane_config(argv, cwd, rows, cols) -> PtyConfig` (`..PtyConfig::default()`).
  - `fn spawn_program_pane(&mut self, pane_id, argv, cwd) -> Result<PaneId>`: follow the pattern of `spawn_dos_pane` (`src/wm/dos_pane.rs`), but create with `split_focused_with(SplitDirection::Vertical, Some(cwd), true)` so no spare shell is spawned; when `!model_only_panes()` build `CompositePane::spawn`, `attach_history`, `set_scroll_mode_from_config`, set `PromptMode::RegularTerminal`, replace the placeholder; on spawn error `remove_pane(id)`. Focus the source pane first so the split lands beside it. Closing on exit is the existing `reap_or_hold_exited` path.
  - Editor: `resolve_editor(cfg.links.editor, $VISUAL, $EDITOR)`; `Builtin` -> `EditorState::open_file`, `goto_line`, set the cursor column, `spawn_editor_pane`. Pager: `resolve_pager` + `pager_argv`.
  - Pass the absolute canonical path as one argv element. cwd = parent directory (the directory itself for `NewPaneHere`, which uses `split_focused_in`).
  - Class rules: Text -> Editor/Pager; Binary -> Pager (Editor refused); `Launchable{text:true}` -> Editor/Pager (A1); other Launchable and Special refused with the rule; Dir -> NewPaneHere only.

- [ ] **Step 3:** `scripts/verify.sh --only clippy unit`.
- [ ] **Step 4:** Commit `feat(72.1): open paths in editor, pager or new pane`.

---

### Task 9: Default app and reveal, launcher seam, `BILTERM_NO_BROWSER`

**Files:** `src/wm/open_path.rs`, `src/wm/open_path_tests.rs`, `src/wm/url_open.rs` (`UrlOpenState` holds the seam).

- [ ] **Step 1: Failing tests**

```rust
#[test]
fn app_command_per_platform() {
    use OpenerPlatform::*;
    let f = Path::new("/w/d/a.txt");
    assert_eq!(path_command(Linux, f, false), ("xdg-open".into(), vec!["/w/d/a.txt".into()]));
    assert_eq!(path_command(Linux, f, true), ("xdg-open".into(), vec!["/w/d".into()]));
    assert_eq!(path_command(MacOs, f, true), ("open".into(), vec!["-R".into(), "/w/d/a.txt".into()]));
    assert_eq!(path_command(Windows, f, true), ("explorer".into(), vec!["/select,/w/d/a.txt".into()]));
}

#[cfg(unix)]
#[test]
fn launchable_and_special_never_reach_the_path_launcher() {
    // recording set_path_launcher; x.desktop, exec file, symlink -> x.sh, fifo:
    // App and Reveal each return Err naming the rule, log stays empty;
    // a .txt file gives exactly one ("xdg-open"|"open", [canonical]) record.
}

#[test]
fn local_thin_client_gets_a_file_url_and_remote_client_is_refused() {
    // Client{local_files:true}: App queues one UrlOpenRequest starting "file://"; launcher not called.
    // Reveal queues the parent directory. Client{local_files:false}: Err, queue empty.
}
```

Add `tests/link_no_browser.rs` (single test so the env change cannot race): set `BILTERM_NO_BROWSER=1` (`unsafe { std::env::set_var(..) }`), headless WM with no launcher, `OpenPath` App and Reveal on a text file both return `Err` containing `BILTERM_NO_BROWSER`.

- [ ] **Step 2: Implement** `pub type PathLauncher = Box<dyn FnMut(&str, &[String]) -> Result<(), String> + Send>;` and `WindowManager::set_path_launcher` (test seam, beside `set_url_opener`); pure `path_command`. Order for App/Reveal: classify (again, at launch time) -> Client target (queue `file_url_for`, or refuse) -> launcher seam -> `BILTERM_NO_BROWSER` -> headless "would open" -> `ext_browser::spawn_detached`. Allowed classes: `Text | Binary | Dir` only; App on a Dir is refused with "use reveal".
- [ ] **Step 3:** arch-check not needed; `scripts/verify.sh --only clippy unit t:link_no_browser`.
- [ ] **Step 4:** Commit `feat(72.1): default app and reveal behind the classifier`.

---

### Task 10: `link_span_at` hit test and the pane's known cwd

**Files:** Create `src/vt/link_hit.rs`. Modify `src/vt/mod.rs`, `src/vt/url_detect.rs` (`logical_lines`, `Glyph` become `pub(super)`), `src/links/mod.rs` (`LinkTarget`, `LinkSpan`), `src/pane/scroll.rs`, `src/wm/open_path.rs`.

- [ ] **Step 1: Failing tests**

```rust
// vt/link_hit.rs
#[test]
fn url_wins_over_path_and_path_needs_the_predicate() {
    let mut vt = VtParser::new(4, 60, 100);
    vt.process(b"https://a.b/src/x.rs src/x.rs:9 gone/y.rs\r\n");
    let yes = |r: &PathRef| r.raw == "src/x.rs";
    assert!(matches!(vt.link_span_at(0, 3, &yes).unwrap().target, LinkTarget::Url(_)));
    let s = vt.link_span_at(0, 23, &yes).unwrap();
    assert_eq!(s.target, LinkTarget::Path { raw: "src/x.rs".into(), line: Some(9), col: None });
    assert!(vt.link_span_at(0, 33, &yes).is_none());
}

#[test]
fn wrapped_path_is_found_whole() {
    let mut vt = VtParser::new(4, 10, 100);
    vt.process(b"x src/abcdefgh.rs:3\r\n");
    let s = vt.link_span_at(1, 1, &|_| true).unwrap();
    assert_eq!((s.start, s.end.0), ((0, 2), 1));
}

// wm/open_path_tests.rs
#[test]
fn unknown_cwd_is_not_guessed_from_the_bilterm_process() {
    let mut wm = WindowManager::new_headless(24, 80);
    assert_eq!(wm.active_pane().known_cwd(), None);
    let e = wm.apply_automation(op("Cargo.toml", OpenHow::Copy), None).unwrap_err();
    assert!(e.contains("working directory"), "{e}");
}
```

- [ ] **Step 2: Implement.**
  - `LinkTarget { Url(String), Path { raw, line, col } }` (`Osc8` is added by PR 3; leave a comment marking the first-priority slot in `link_span_at`). `LinkSpan { start: (u16,u16), end: (u16,u16), target }`.
  - `VtParser::link_span_at(row, col, exists: &dyn Fn(&PathRef) -> bool)`: URL via `url_span_at`, else `path_at` on the joined logical line, mapped back to cells. `file://` text stays `Url` (A6).
  - `CompositePane::known_cwd() -> Option<PathBuf>`: `resolve_pane_cwd_with_source`, `None` when the source is `CwdSource::Spawn`. On macOS add a `proc_pidinfo` (`PROC_PIDVNODEPATHINFO`) lookup of the foreground process, then the child, next to the Linux `/proc` block.
  - `open_path_from` uses `known_cwd()`; `NoCwd` reports "working directory of this pane is unknown". Remote origins keep skipping it.

- [ ] **Step 3:** arch-check update; `scripts/verify.sh --only clippy unit arch t:vt_split_invariance t:quick_terminal_surfaces`.
- [ ] **Step 4:** Commit `feat(72.1): link_span_at hit test and known pane cwd`.

---

### Task 11: Path rows in the link menu, right click and `path_click`

**Files:** `src/wm/link_menu.rs`, `src/ui/link_menu_ui.rs`, `src/input/{url_mouse,mouse}.rs`, `src/colon_command/parse_links.rs`, `src/input/url_mouse_tests.rs`.

- [ ] **Step 1: Failing tests** (`url_mouse_tests.rs`, using its `wm_with` / `find` / `mouse` helpers; put `a.rs`, `x.desktop`, `sub/` in a temp dir and `set_tracked_cwd` to it)

```rust
#[test] fn right_click_on_a_text_path_shows_editor_first() {
    // rows == [Editor, Pager, App, Reveal, Copy, Insert]; Pick(None) adds an editor pane
}
#[test] fn launchable_row_set_and_greyed_reason() {
    // x.desktop (text): [Editor, Pager, Copy, Insert], menu.note contains ".desktop";
    // x.bin with NUL: [Copy, Insert]; the note row is rendered and not clickable
}
#[test] fn directory_rows() { // [NewPaneHere, Insert("cd here"), Reveal, Copy] }
#[test] fn remote_pane_path_menu_is_copy_and_insert_only() {
    // set_remote_target; right click on a non-existent path still opens the menu with [Copy, Insert]
}
#[test] fn right_click_on_a_missing_local_path_opens_no_menu() {}
#[test] fn left_click_follows_path_click() {
    // Select (default): extent selected, no pane added. Open: editor argv in command data.
    // Off: nothing selected and right click shows no menu.
}
#[test] fn link_menu_command_takes_a_path_and_copy() {
    // ":link-menu <abs a.rs>:3" opens the same rows; ":link-menu copy" yanks the path
}
```

Each body is written with real assertions on `wm.link_menu().unwrap().items`.

- [ ] **Step 2: Implement.**
  - `LinkMenuState { target: LinkTarget, header: String, note: Option<String>, pane: PaneId, anchor, items, selected }`; `LinkMenuItem::{OpenUrl(Option<String>), Copy, Path(OpenHow)}`. Labels: "Open in editor pane", "Open in pager pane", "Open with default app", "Show in file manager", "New pane here", "cd here" (Insert on a directory), "Copy path", "Insert path". Binary rows: Pager, App, Reveal, Copy, Insert (A2). App/Reveal are omitted when the target client has `local_files == false`.
  - `LinkMenuOp::Open { url: Option<String> .. }` becomes `Open { target: Option<String>, at }`; a string containing `://` or starting `mailto:` is a URL, else a path (`split_position`). A `file://` URL goes through `parse_file_url` and becomes a Path target; a refused host shows Copy only with the reason.
  - With no explicit target: selection, then the link under the copy cursor.
  - `link_menu_layout` adds one dim, unselectable row for `note`; header is `sanitize_display` of the canonical path.
  - Pick calls `open_path_from(menu.pane, ..)`, which re-classifies (the file may have changed).
  - `url_mouse.rs`: `right_click_url` -> `right_click_link`, `select_clicked_url` -> `select_clicked_link`; URL targets obey `browser.url_click`, path targets obey `links.path_click`; the predicate is `resolve(..).is_ok()` for local panes (at most one per click) and `true` for remote panes (computed with `wm.pane_origin` before borrowing the pane). `path_click = "open"` lowers to `OpenPath { how: Default }`.
  - Keys need no change beyond the rename (`handle_url_menu_key` -> `handle_link_menu_key`).

- [ ] **Step 3:** `scripts/verify.sh --only clippy unit t:input_mouse_wm_coverage t:input_modal_coverage`.
- [ ] **Step 4:** Commit `feat(72.1): right click and path_click on local paths`.

---

### Task 12: Surface parity test, docs, full gate

**Files:** Create `tests/link_surfaces.rs`. Modify `docs/user-guide/18-mouse-selection-and-urls.md`, `docs/user-guide/06-keyboard-mouse-and-command-reference.md`, `AGENTS.md`.

- [ ] **Step 1: Tests** (public API only: `handle_wm_mouse_event`, `handle_wm_key_event`, `WindowManager::apply`, `AutomationControlPlane::{new_headless, handle_jsonrpc_line, handle_mcp_line}`; config `editor = "vim"` so the argv in command data is deterministic)

```rust
#[test] fn right_click_menu_command_rpc_and_mcp_open_the_same_editor_argv() {
    // 1. right click + Enter; 2. ":link-menu <p>:3" + ":link-menu pick 1"; 3. ":open-path <p>:3";
    // 4. wm.command over JSON-RPC (allow_config_write); 5. MCP bilterm_colon_command.
    // Each: one new pane, identical "argv".
}
#[test] fn write_gate_refuses_open_verbs_over_rpc_and_mcp() {
    // default config: editor, pager, app, reveal, here, and ":link-menu pick" are errors naming
    // allow_config_write; pane count and both launcher logs unchanged. copy and insert succeed.
}
#[test] fn launchable_file_is_refused_on_every_surface() {
    // exec file and .desktop via :open-path app/reveal, menu, file:// :open-url, :web external,
    // RPC and MCP with the gate open: both seams stay empty.
}
```

These should pass on first run; a failure is a parity bug to fix in the owning module.

- [ ] **Step 2: Docs.** Chapter 18: retitle to "Mouse Selection, URLs and File Paths"; add path forms, resolution order, the menu rows per file class, the launchable list and refusal messages, `file://` host rule, `:open-path`, `:link-menu` (alias `:url-menu`), `[links]`, API gate, thin-client rule, `BILTERM_NO_BROWSER` (now also blocks app/reveal), limits (no spaces in detected paths; hints open mode, OSC 8 and remote panes not yet). Chapter 6: command and mouse rows. `AGENTS.md`: replace the "Clickable URLs" architecture bullet with a "Links" bullet naming `src/links/**`, `wm/{url_open,link_menu,open_path}.rs`, and the rule **"no file reaches a system opener except through `links::safety`"**.
- [ ] **Step 3:** `scripts/verify.sh` (full). Expected: `PASS n/n`. Then `scripts/ci-local.sh --quick` before any push.
- [ ] **Step 4:** Commit `test(72.1): link surface parity; docs for safe link opening`.

---

## Requirement coverage

| Requirement | Tasks |
|-------------|-------|
| LINK-01 (launchable/special never opened, rule named, `file://` host) | 2, 3, 4, 9, 12 |
| LINK-02 (right click on path, editor/pager default, `:link-menu` / `:open-path` / API) | 1, 5, 6, 7, 8, 10, 11, 12 |

## Seams left for later PRs

- PR 2: `links::path::path_at` and `LinksConfig::hints_default` (parsed, not yet read).
- PR 3: `LinkTarget::Osc8` takes first priority in `link_span_at`.
- PR 4: the remote branch at the top of `open_path_from`; `open_path_local` capability; OSC 7 host.
