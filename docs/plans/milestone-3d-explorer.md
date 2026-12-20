# Milestone: 3D session and window explorer (browser canvas) - research and plan

Status: PLAN, all 12 owner decisions made (section 11); nothing built; spike 3X0 partly run (section 7.1). Date: 2026-12-15. Phase prefix: `3X`.
Index: [`milestones-index.md`](milestones-index.md). Related: [`milestone-browser-window.md`](milestone-browser-window.md)
(BW1 done, supplies the browser window), `docs/API.md` (RPC, HTTP transport), `docs/user-guide/14-browser-canvas.md`.
Origin: [`future-enhancements.md`](future-enhancements.md) entry "3D session and window explorer".

Legend: MUST = gate for merge. SHOULD = default behaviour, configurable. DECISION = owner choice, recommendation in
section 11. "Measured" = I ran it during this research (host and Chromium version given). "Unverified" = not checked.

## 1. Goals and non-goals

Owner request: "add a future milestone item for a 3d session and window explorer. we can use the web browser canvas
feature. implement TS/JS explorer in 3d with latest standard UI design best practices. Clicking on a session or window
brings it to focus".

Goals:

1. A 3D map of every session and its windows, drawn by a TypeScript page inside a bilterm browser window (BW1).
2. Click (or keyboard-activate) a session or window node and that session or window takes focus in bilterm.
3. The page and its JS ship inside the binary; no CDN, no remote script, no telemetry; no new Rust crate.
4. The page holds a narrow, local, scoped capability: read the map, focus a node. Nothing else.
5. Accessible by construction: a real DOM tree is the primary interface, the 3D view is an enhancement (section 6.4).
6. Degrades cleanly: no WebGL, synthetic backend (Windows) or an external browser still give a working explorer.

Non-goals (v1): editing layout from the map (move, close, drag windows between sessions: that is AV3/DW1/DW2 territory);
showing pane screen content (titles only); WebGPU; VR/stereo; multi-host (remote windows appear as the existing
`remote` tag only); replacing the drawer tree or the session map window (`session.map`).

## 2. Current state (evidence)

### 2.1 How the browser canvas loads a page

| Fact | Evidence |
|---|---|
| Only `http`, `https`, `about:blank` pass; `file://` needs `BILTERM_BROWSER_ALLOW_FILE=1`; `data:`, `javascript:`, `chrome:`, `view-source:`, leading `-`, control chars and whitespace are refused; 8 KiB cap. Any http host is allowed, including loopback (no host allowlist). A bare host gets `https://`. | `src/pane/browser_canvas/url_policy.rs:1-8, 82-118` |
| So the explorer cannot be a `data:` URL or an embedded `file://`; it must be served over loopback `http://`. | same |
| Chrome runs out of process: `--headless=new --remote-debugging-pipe`, private profile, sandbox on, `--force-dark-mode`, no GPU or WebGL flags, no `--enable-unsafe-swiftshader`. CDP goes over a pipe (fd 3/4), not a socket. | `cdp_launch.rs:97-118` |
| CDP surface bilterm uses today: `Page.*`, `Target.*`, `Input.*`, `Emulation.setDeviceMetricsOverride`, `Emulation.setEmulatedMedia` (only `prefers-color-scheme: dark`), `Page.startScreencast` (jpeg q70, every frame, max edge 4096). No `Runtime.*` (no `evaluate`, no `addBinding`). | `cdp_proto.rs:175-240`, `cdp_session.rs:21-24` |
| Pages are real Chromium pages: full JS, DOM, CSS, WebGL if the GPU process provides it. Input reaches the page as CDP mouse and key events. | `cdp_input.rs`, `BrowserEngine::dispatch_mouse/dispatch_key` `mod.rs:111-120` |
| The synthetic backend draws a fixed placeholder bitmap and runs no JS. On Windows the synthetic backend is always used (`cdp_launch.rs` imports `std::os::unix`). | `mod.rs:180-260`, `cdp_launch.rs:11`, `docs/user-guide/14-browser-canvas.md:13` |
| Binary discovery: `BILTERM_CHROME_PATH`, then platform paths. | `cdp.rs:25-60` |

### 2.2 JS and WebGL actually available (measured)

Measured on the Linux build host with Chromium 159.0.8154.58, `--headless=new --no-sandbox` (`--no-sandbox` only because the
probe ran as an ad-hoc command; bilterm itself keeps the sandbox on), no display attached, a probe page calling
`getContext('webgl2')` and `navigator.gpu.requestAdapter()`:

| Flags | WebGL | WebGPU |
|---|---|---|
| none (what bilterm passes today) | **none** (`NO WEBGL`) | `navigator.gpu` exists, adapter `null` |
| `--disable-gpu` | none | adapter null |
| `--enable-unsafe-swiftshader` | **WebGL2 via ANGLE + SwiftShader (Vulkan 1.3)** | adapter null |
| `--use-gl=angle --use-angle=swiftshader-webgl --enable-unsafe-swiftshader` | WebGL2 via SwiftShader | adapter null |

Consequences: (a) as bilterm launches Chrome today, a WebGL page will get no context on a headless or displayless host
(that host has two physical GPUs, yet headless without a display gave no WebGL: a real GPU path was not available to
headless there; unverified why); (b) `--enable-unsafe-swiftshader` is the one flag that makes WebGL work, and it is
named unsafe for a reason (section 2.5); (c) WebGPU is not a viable target or test target. Sources: SwiftShader flags and
the deprecation text at <https://chromium.googlesource.com/chromium/src/+/HEAD/docs/gpu/swiftshader.md>; the removal
announcement (deprecation warnings from Chrome 130, estimated desktop removal Chrome 137, opt-in via
`--enable-unsafe-swiftshader`, "not intended for running untrusted content") at
<https://groups.google.com/a/chromium.org/g/blink-dev/c/yhFguWS_3pM>. Unverified: macOS (Metal/ANGLE) and an installed
desktop Chrome with a display behave differently and need the same probe.

### 2.3 Data and focus RPCs (what exists, what is missing)

All RPC methods are served by one `AutomationControlPlane`; the method list is `RPC_METHODS` (`src/api/rpc.rs:20`,
drift-tested against `rpc_dispatch.rs`).

| Need | Method | Evidence and payload | Gap |
|---|---|---|---|
| Sessions list | `workspace.list` | `rpc_agent_ctl.rs:389`: `{workspaces:[{id:"w1",name,active,live,pane_count}, ...]}`; other sessions carry only `name`, `live`. | No window data for other sessions. |
| Windows of the active session | `window.list` | `window_manage.rs:827`: `{workspace,session,active_pane_id,count,windows:[{id,ref,title,title_locked,kind,focused,zoomed,minimized,session,rows,cols,remote}]}`. Iterates `self.panes` only. | Active session only; every row's `session` is the current one. |
| Session map | `session.map` | `rpc_session_map.rs:9-110`: `{active,focused,pinned,docked,target_session,holding_pane_id,overrides,sessions:[{name,parent,active,windows:[{pane_id,title,focused}]}]}` from `build_session_pack_inputs` (`session_map.rs:338`), which walks `ordered_pane_ids()` of the live panes and files them under the active session or a drag override. Parked sessions keep their panes in `BackgroundSessionState.panes` (`window_manage.rs:133`) and are not enumerated. | Same hole. **Also mutating:** an `op` param (`open`, `pickup`, `drop`, `target`, ...) runs `Action::SessionMap` first (`rpc_session_map.rs:10-41`). It cannot be exposed read-only by method name. |
| Layout/view model | `workspace.view_model` | `view_model.rs:149`: `{split_tree, z_stack, agents, utility_windows, css_tokens, layout_mode, epoch}` of the active session; `css_tokens` carries the active theme. | Active session only; useful for theme tokens and the epoch. |
| Snapshot | `workspace.snapshot` | `rpc.rs:398-407`: a PPM image export, not data. | Not usable. |
| Focus a window | `pane.focus` | `rpc_agent_ctl.rs:292`: params `selector` or `pane_id`; lowers to `Action::FocusPane`. | Behaviour for a pane in a parked session is unverified; likely needs a session switch first. |
| Focus a session | `workspace.select` | `rpc_agent_ctl.rs:412`: `name` or `wN`; lowers to `SessionTreeCommand("switch <name>")`, refuses unknown names. | Two-step (select session, then focus pane) is racy. |
| Not focus | `window.select` | `rpc_window.rs:174`: multi-select (`toggle`, `range`, `all`, `none`, `invert`, `explicit`), not focus. The future-enhancements entry names it; the plan corrects that. | Do not use. |

**Finding:** there is no existing read of "every session with its windows" and no single "focus window W in session S"
call. Phase 3X1 adds both as new methods; reusing `session.map` or `workspace.view_model` alone would show only the
active session.

### 2.4 How a page can call back into bilterm

| Option | State today | Notes |
|---|---|---|
| Local Unix socket / TCP JSON-RPC | Unix socket default; TCP needs `--token-file`. A page cannot open a Unix socket. | `docs/API.md` section on listeners. |
| Loopback HTTP server (`--http 127.0.0.1:PORT`) | Exists: `POST /rpc` (full JSON-RPC), `GET /events` (SSE), `GET /ws`, static `--web-dir`, `/tokens.css`. Bearer token (256-bit, 0600 file, constant-time compare), Host must be loopback (DNS-rebinding defence), `Origin` must equal `http://<host>`, **no CORS headers ever** unless `--cors-origin`, 1 MiB body, 64 connections. | `src/api/http.rs:388-420`, `docs/API.md` section 6. Docs say `--http` is used with `--headless`; whether the in-process TUI/GUI can start it is **unverified** (a `WebSurfaceState` with `enabled`, `port`, `url` exists: `web_surface.rs:20-50`; `:web open` only opens its URL, `execute_web.rs:14`). |
| Static assets | `--web-dir` serves files from disk with path confinement (`static_serve.rs:1-30`, 32 MiB cap, SPA fallback). Nothing is embedded; responses carry `X-Content-Type-Options: nosniff` but **no CSP**, no frame-ancestors (`http.rs:256`). | Needs an embedded-asset route and a CSP. |
| CDP binding | Not implemented. `Runtime.addBinding` plus `Runtime.bindingCalled` would give the page a JS function that reaches bilterm over the existing pipe, with no network listener and no token. | Needs `Runtime` domain support in `cdp_proto.rs`/`cdp_session.rs`, only works in the CDP backend, and the binding is visible to **whatever origin the tab navigates to** (the nav bar lets the user navigate away) so it needs an origin check on every call. I could not fetch the DevTools protocol page, so the exact fields and whether the call reports the frame origin are **unverified**. |
| Token scoping | **None.** Any authenticated RPC or HTTP caller can call every method, including `pane.send` and `pane.exec`. | Handing the page the normal bearer token would give any script on that origin full control. A scoped credential is required. |

### 2.5 Security notes on rendering

- `--enable-unsafe-swiftshader` runs JIT-compiled CPU rasterisation inside the GPU process; Chromium states it is not for
  untrusted content. Today bilterm's browser panes load arbitrary user-chosen sites, so the flag must not become a
  default for every browser pane. It can be limited to the explorer window (per-window launch args) because that window
  loads only first-party content (enforced by CSP plus navigation lock, section 5.3).
- Page titles, window titles and cwd can carry secrets; `sem.resolve` already reduces secret-looking pane titles to their
  first word (`docs/API.md`, `sem.resolve` row). The explorer endpoint reuses that redaction.

### 2.6 Pixels in thin clients and the GUI

Browser frames are host-side pixels shipped as surfaces to thin clients (`host_surfaces.rs:135`, `MsgType::Surfaces`
`attach/frame.rs:81`, Kitty graphics in the thin TUI, `thin/gui_paint.rs` in the thin GUI). `has_blocking_overlay`
suppresses **all** surfaces while a modal, drawer, floating panel or stacked layout is up (`host_surfaces.rs:8`,
`ui/tui_media_gfx.rs:139-167`): the explorer would blank whenever the drawer is open until BW2 lands the occlusion rule.
Without Kitty graphics the frame is painted as half-block cells, so a 3D scene is a very coarse picture and small labels
are unreadable. Frames are JPEG q70 (`cdp_session.rs:21`), which also softens thin text. Screencast sends a frame per
repaint, so a page that renders continuously costs continuous frame traffic to every client.

### 2.7 Build, assets and supply chain

- No JS toolchain in the repo (no `package.json`); `Cargo.toml` has no `include`/`exclude`; `include_str!` is already used
  for docs (`agent_guide.rs:14`). `build.rs` only stamps version metadata and the Windows icon. `assets/` holds fonts.
- `deny.toml` covers Rust crates only (allow-list licences MIT, Apache-2.0, MPL-2.0, Unicode-3.0, Zlib; `unknown-registry`
  and `unknown-git` denied). It does not see npm packages.
- Verify gate: `scripts/verify.sh` stages are one per `tests/*.rs` plus `clippy`, `unit`, and optional tools that are
  SKIPPED visibly when absent (semgrep, cargo-audit, cargo-deny; `verify.sh:163-209`); output is one line. CDP live tests
  are opt-in via `BILTERM_BROWSER_CDP=1` (`docs/user-guide/14-browser-canvas.md:127`).

## 3. Research: 3D library choice (web, measured where noted)

Measured 2026-12-15 from the npm registry and jsDelivr:

| Option | Version | Licence | Size | Fit |
|---|---|---|---|---|
| three.js | 0.187.0 | MIT | `three.module.min.js` 392 KB + `three.core.min.js` 422 KB = 814 KB minified for the full library; gzip -9: 89 + 105 = 194 KB; brotli: 74 + 85 = 159 KB. A tree-shaken app bundle is smaller (third-party reports vary widely, so the real figure is a spike output). Unpacked package 21 MB (irrelevant to the bundle). | Recommended: smallest realistic general engine, MIT, huge ecosystem, `Raycaster`, `InstancedMesh`, `CSS2DRenderer` (an addon, not core, per the docs nav). |
| 3d-force-graph | 1.80.3 | MIT | Wraps three.js and `d3-force-3d`/ngraph; unpacked 16 MB. README: node click/hover/drag handlers, trackball/orbit/fly camera, `zoomToFit`, `pauseAnimation`, "about 4k elements" example, no stated maximum. | Poor fit: imposes a physics layout and its own pointer model, hides the scene graph we need for accessibility and stable positions. Good for a quick demo only. |
| three-forcegraph | 1.43.7 | MIT | 1.2 MB unpacked | Same objection, lower level. |
| Babylon.js (`@babylonjs/core`) | 9.40.0 | Apache-2.0 | 76 MB unpacked; large core | Heavier than needed; has a GUI and accessibility add-ons I did not evaluate. |
| regl | 2.1.1 | MIT | 1.2 MB unpacked; small runtime | Smallest, but we would hand-write picking, text and cameras; not worth it for a few hundred nodes. |
| Raw WebGL | n/a | n/a | 0 | Same objection as regl; keep as the fallback thought only. |

Recommendation: **three.js, imported by name (tree-shaken), with a project-owned layout and scene**, no wrapper library.
Unverified: exact tree-shaken size; Babylon's accessibility features.

## 4. Research: layout, usability, accessibility, budgets

### 4.1 Layout (evidence plus judgement)

Literature summary (arXiv results, not primary-read in full): 3D node-link drawings can remove edge crossings but suffer
occlusion, ambiguous depth, perspective distortion, harder navigation and harder text reading; the 2D projection changes
as the camera moves, which hurts the viewer's mental map (Alper et al., InfoVis 2011, <https://sites.cs.ucsb.edu/~holl/pubs/Alper-2011-Infovis.pdf>;
viewpoint-quality study <https://arxiv.org/html/2506.09212v2>; GD 2025 stereoscopic study
<https://drops.dagstuhl.de/storage/00lipics/lipics-vol357-gd2025/html/LIPIcs.GD.2025.37/LIPIcs.GD.2025.37.html>).
I found no study isolating label legibility in 3D. Judgement for this product:

- The data is a small strict hierarchy (typically 1-10 sessions, 1-20 windows each, panes below), not a general graph.
  Force-directed layout adds nothing (no cross-links) and costs stability.
- Recommended layout: **deterministic, stable, 2.5D.** Sessions are platforms (tiles) on a ground plane, placed by a
  squarified-treemap-like grid ordered by session name (positions never jump between refreshes); windows are cards
  standing on or arranged on the platform in the session's own window order; panes become sub-cards when a window is
  zoomed. Depth is used for **grouping and focus** (the focused session lifts, others recede), not for encoding data.
- Default camera: a tilted near-top-down view with limited orbit (clamped pitch, no roll), a "reset view" key, and a
  "flat" toggle that lays the same scene out in 2D (orthographic, no depth). Provide always-on depth cues: shadows or
  contact shading, size attenuation, fog or fade with distance.
- Known problems and mitigations: occlusion (platforms laid out so no card hides another from the default camera; picking
  also works from the DOM tree); labels (project labels as DOM text, section 4.3); picking in dense areas (hit areas never
  smaller than the 24 px target size, section 4.2).

### 4.2 WCAG 2.2 AA applied to a 3D canvas

Criteria confirmed at <https://www.w3.org/WAI/standards-guidelines/wcag/new-in-22/> and
<https://www.w3.org/WAI/WCAG22/Understanding/animation-from-interactions.html>:

| Criterion | Level | What it means here |
|---|---|---|
| 2.4.11 Focus Not Obscured (Minimum) | AA | A focused node or tree row must not be fully hidden by overlays (toolbar, tooltip, legend). Keep chrome off the selected node. |
| 2.5.7 Dragging Movements | AA | Orbit and pan by drag must also be possible with single clicks/keys: arrow-key orbit and pan, +/- zoom, on-screen buttons. |
| 2.5.8 Target Size (Minimum) | AA | Every pointer target at least 24x24 CSS px or spaced: enforce a minimum screen-space hit radius for nodes regardless of zoom, and 24 px buttons. |
| 2.4.13 Focus Appearance | AAA | Not required; adopt it anyway (SHOULD): visible focus ring with 3:1 contrast. |
| 2.3.3 Animation from Interactions | **AAA** (not AA) | Not a hard gate, but honouring `prefers-reduced-motion` is cheap and recommended (SHOULD). |

From the WCAG 2 spec (known, not re-fetched here): 1.4.3 text contrast 4.5:1 and 1.4.11 non-text contrast 3:1 (AA) apply
to labels and node edges/fills against the background; 1.4.1 forbids colour as the only cue (use shape/glyph/outline for
"current" and "focused"); 2.1.1 keyboard operability; 4.1.2 name, role, value for the DOM tree.

**Honest scope limit (decision 6):** inside bilterm the page runs in headless Chromium and the user sees pixels. Screen
readers and OS accessibility APIs do not see that page's DOM. So the in-page accessibility work serves the **external
browser** path (`:explorer --external`, and every Windows user) and sighted keyboard users; for a screen-reader user
inside bilterm the accessible alternative is the existing drawer tree, and the plan states it. Do not claim WCAG
conformance for the in-canvas view.

Design: the primary interface is a real `<ul role="tree">` of sessions, windows and panes (roving tabindex, arrow keys,
Enter focuses in bilterm, `aria-current` on the focused window and active session, `aria-label` with kind and session);
the 3D canvas is a synchronised view of the same model (`role="img"` plus label, or `aria-hidden`), and a selection in
either updates the other. A live region announces "focused window X in session Y".

Preferences (MDN-verified for `forced-colors`: <https://developer.mozilla.org/en-US/docs/Web/CSS/@media/forced-colors>):
`forced-colors: active` forces `color`, `background-color`, `outline-color` and SVG fill/stroke and removes `box-shadow` and
`text-shadow`; WebGL canvas pixels are not recoloured, so the DOM tree must carry meaning (borders with `ButtonText`,
`Highlight`) and the canvas must not be the only indicator. `prefers-reduced-motion: reduce` -> no camera easing, no
idle drift, instant focus transitions. `prefers-color-scheme` and the active theme come from `/tokens.css`
(`http.rs:455`, `view_model.rs` `css_tokens`). Bilterm currently emulates only `prefers-color-scheme: dark`
(`cdp_proto.rs:215`); passing `prefers-reduced-motion` and `forced-colors` features through the same
`Emulation.setEmulatedMedia` call is expected to work but is **unverified**.

### 4.3 Labels and picking

- Labels: DOM text via three's `CSS2DRenderer` (addon) keeps real text, selection and AA contrast, costs per-frame layout
  (docs: keep counts modest, cull occluded/off-screen). SDF text in WebGL (for example troika-three-text, **not
  evaluated**) avoids DOM cost but loses DOM text. Recommendation: CSS2D for at most ~60 visible labels with level of
  detail (session names always; window titles on hover/zoom/focus), DOM tree carries all text.
- Picking: CPU `Raycaster` against instanced meshes is fine at a few hundred objects; GPU colour-ID picking only if the
  spike shows raycasting over budget. Keyboard and DOM-tree selection never need picking.
- Truncate and sanitise titles (reuse the 80-char rule from BW1 `content_pane.rs`), strip control characters, render as
  text nodes only (never `innerHTML`).

### 4.4 Budgets (targets to be confirmed by the spike)

| Budget | Target |
|---|---|
| Scale | Designed for 500 nodes (sessions + windows + visible panes); above that collapse sessions to one node each. |
| GPU path | 60 fps at 200 nodes, one draw call per node type (instancing), under 100 draw calls. |
| SwiftShader path (CI, GPU-less hosts) | At least 15 fps at 200 nodes, 1280x720 (spike S2 measures it). |
| Idle | Render on demand: 0 frames per second when nothing changes (also keeps screencast traffic at zero); animation only during camera moves and focus transitions. |
| Refresh | Graph poll at 1 Hz, or SSE-driven when events exist; diff and update instances, never rebuild the scene. |
| Bundle | At most 450 KB minified JS (brotli at most 150 KB) including three.js tree-shaken; a gate fails the build above it (unverified achievable; spike S5). |
| Payload | `explorer.graph` at most 256 KiB for 500 nodes (titles capped at 80 chars). |

## 5. Design

### 5.1 Architecture

```
bilterm host (TUI/GUI/daemon)                       headless Chromium (browser window, BW1)
  AutomationControlPlane  <-- loopback HTTP --  explorer page (TS bundle, embedded in binary)
   explorer.graph  (read)   GET /explorer/        three.js scene + DOM tree
   explorer.focus  (action) POST /explorer/rpc    click/Enter -> focus -> host focuses -> next poll
   scoped token             Authorization: Bearer <scoped token, JS memory only>
```

`:explorer` opens a browser window (`browser.window`) at `http://127.0.0.1:PORT/explorer/?n=<nonce>`.

### 5.2 Data: two new read/act methods (3X1)

- `explorer.graph` (read-only, no params): `{epoch, active_session, active_window, sessions:[{name, parent, active, live, windows:[{id, title, kind, focused, minimized, remote:{...}|null, panes?:[...]}]}], theme:{...}}`, built from one pass over the live panes and every `BackgroundSessionState.panes`. Titles pass the `sem.resolve` redaction. Never returns screen text, argv, cwd or env. `epoch` lets the page skip unchanged payloads (`If-None-Match` style `since`).
- `explorer.focus {session, window?}`: one atomic call that switches session (if needed) then focuses the pane, through `Action`s (`SessionTreeCommand("switch ...")`, `Action::FocusPane`) via `WindowManager::apply` (UNI-R01, ARCH). Unknown session/window -> error. Rate limited (for example 10 per second).
- Both are added to `RPC_METHODS`, `docs/API.md`, MCP (as actions on an existing tool; tool count stays), and `bilterm ctl`.

### 5.3 Serving, token and CSP (3X2)

- Assets embedded with `include_bytes!` in `src/api/explorer_assets.rs` (index.html, one JS, one CSS), served at `/explorer/*`
  with `Cache-Control: no-store`, `X-Content-Type-Options: nosniff`, and
  `Content-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'` (no inline script, no eval, no remote origin). New code, since no CSP exists today.
- Credential: **not** the full API bearer token. Opening the window mints a one-time **nonce** (128-bit, 30 s TTL, single use,
  bound to the pane id of that browser window). The page exchanges it once at `POST /explorer/session` for a **scoped
  token** held only in JS memory; the URL then contains a dead nonce, so leaking the URL (nav bar, `browser.state`,
  history) gives nothing. The scoped token authorises only `explorer.graph` and `explorer.focus` on `/explorer/rpc`, is
  invalidated when that window closes (`remove_pane`), and when the server stops. Constant-time compare via
  `secure_fs::constant_time_eq`; entropy from the same source as `generate_http_token`.
- Reuse the existing Host check (loopback only) and Origin check (same origin only), and add: `/explorer/rpc` accepts
  only POST with `Content-Type: application/json` and the bearer header (no cookies, so no ambient credential, no CSRF),
  and never sets CORS headers.
- Navigation lock: the explorer window is flagged so the nav bar and `:browser open` refuse to leave the explorer
  origin (MUST, owner decision 3), so the SwiftShader flag (2.5) and scoped token never meet a foreign page.
- Failure mode: if the host cannot serve HTTP, `:explorer` says so and points at `workspace.list`/the drawer tree.

### 5.4 Viewer (3X3-3X4)

TypeScript source in `web/explorer/src`, strict mode, no runtime dependency except three.js; built with a pinned `esbuild`
into `web/explorer/dist/explorer.js` and `.css` (committed, section 5.5). Modules: `model.ts` (graph diff, selection),
`layout.ts` (pure, deterministic, unit-testable without a browser), `scene.ts` (three.js, instancing, camera, on-demand
render), `tree.ts` (accessible DOM tree), `a11y.ts` (live region, preferences), `api.ts` (fetch, polling, token), `theme.ts`.
Behaviour: click/Enter on a session or window -> `explorer.focus` -> optimistic highlight, reconcile on next graph.
Current session and focused window are marked by shape + outline + glyph (not colour alone) and use the same glyph names
as the drawer tree. Keyboard: Tab to tree, arrows move, Enter focuses, `+`/`-` zoom, arrows with Shift orbit, `0` reset,
`F` toggle flat, `/` filter, `?` help. All text through `textContent`.

### 5.5 Build and shipping

- Committed bundle + committed source + `package-lock.json`; the Rust build needs no Node (matches `build.rs` and the
  `cargo install` path; no new Rust crate, so `deny.toml` is unchanged).
- JS supply chain, pinned exact versions, `npm ci --ignore-scripts`: runtime `three`; dev `typescript`, `esbuild`, a test runner (`node:test` preferred, zero extra deps). Licences: three MIT, esbuild MIT, TypeScript Apache-2.0, all inside the `deny.toml` allow-list spirit; add an npm licence/audit check to the new gate and `THIRD_PARTY` notice of three.js shipped in `dist`.
- New verify stage `explorer-bundle`: if Node is present, rebuild and compare the hash with the committed `dist` (fail on drift, enforce the size budget, run `tsc --noEmit` and the layout unit tests); if Node is absent it is SKIPPED visibly like semgrep (`skips.txt`). CI/`ci-local.sh` has Node, so drift cannot merge.
- Binary growth: embed brotli-precompressed assets and serve with `Content-Encoding: br` only if the client sends it, else keep raw (unverified need; raw is below ~0.5 MB).

### 5.6 Surfaces (UNI-R01)

| Capability | Mouse | Keys | Colon | RPC / ctl | MCP | CLI |
|---|---|---|---|---|---|---|
| Open explorer window | menu "Window > Explorer" | palette entry (no new chord; chord table owned by the index) | `:explorer [--external] [--float]` | `explorer.open {external}` | `bilterm_browser` action `explorer` | `bilterm ctl explorer.open` |
| Read map | n/a (page) | n/a | `:explorer list` (text) | `explorer.graph` | `bilterm_window_manage` action `explorer` | `bilterm ctl explorer.graph` |
| Focus node | click in page | Enter in page | `:explorer focus <session> [<window>]` | `explorer.focus` | same tool, action `explorer_focus` | `bilterm ctl explorer.focus` |

`--external` opens the same URL in the system browser via `ext_browser.rs`. The text fallback `:explorer list` is the
no-JS, no-Chromium, no-WebGL path from inside bilterm.

## 6. Phases

Every phase: tests first; headless; `scripts/verify.sh` PASS; ARCH-R04 (files target 800-1000 lines); classic goldens unchanged; docs updated.

| Phase | Scope | Files (first touch) | Tests and exit criteria |
|---|---|---|---|
| **3X0** spike | Section 7. Throwaway under `spikes/explorer3d/`; no merge to `src/`. | `spikes/explorer3d/*` | Spike pass/fail table below recorded in the plan; go/no-go. |
| **3X1** data + focus | `explorer.graph`, `explorer.focus`, `:explorer list|focus`, redaction, parity (colon/RPC/MCP/ctl). | New `src/api/rpc_explorer.rs`, `src/wm/explorer_graph.rs`; shared `rpc.rs`, `rpc_dispatch.rs`, `mcp.rs`, `parse_*`, `docs/API.md`, `command_registry.rs`. | MUST: includes parked sessions; focus across sessions is atomic; secret-looking titles redacted; no pane content; unknown targets error; drift test of `RPC_METHODS`; parity test. |
| **3X2** serving + token + CSP | Embedded asset route, nonce -> scoped token, CSP, Host/Origin checks, navigation lock, `:explorer` opening a browser window, `--external`. | New `src/api/explorer_assets.rs`, `src/api/explorer_http.rs`; shared `http.rs`, `web_surface.rs`, `src/wm/browser_window.rs`. | MUST: token cannot call any other method (negative tests for `pane.send`, `session.map` ops, `config.*`); nonce single use + TTL; scoped token dies with window; CSP header exact; cross-origin and bad-Host refused; no CORS. |
| **3X3** viewer + accessible tree | TS app: layout, scene, DOM tree, keyboard, preferences, theme, empty/error states, no-WebGL fallback. | `web/explorer/**`, committed `dist`. | MUST: layout unit tests (deterministic, stable under insert/remove); tree keyboard + ARIA test; bundle budget; `explorer-bundle` stage; no-WebGL path renders the tree. |
| **3X4** headless WebGL + click-to-focus E2E | Opt-in live test (below), SwiftShader flag only for the explorer window. | `tests/explorer_live.rs`, `src/pane/browser_canvas/cdp_launch.rs` (per-window extra args). | MUST (when Chromium present, else visible SKIP): WebGL context obtained, non-empty frame, click at projected node focuses the right window. |
| **3X5** polish | Reduced-motion/forced-colors emulation, flat mode, filter, theme sync, perf budgets enforced, user guide chapter, thin client check, macOS GUI texture check, Windows external-browser path. | `docs/user-guide/14-browser-canvas.md` + new chapter, `cdp_proto.rs` emulated media. | SHOULD: budgets met on the spike fixture; thin client golden (surface present when no overlay); Windows: `--external` works, in-canvas message explains why not. |

Dependencies: BW1 (done) is required. BW2 (occlusion-aware surfaces, float layer) is a soft dependency: until then the
explorer blanks in thin clients while the drawer or a modal is open, and it cannot float. 3X1 can start immediately and is
useful on its own (an atomic cross-session focus). Merge order with others: touches `rpc.rs`, `mcp.rs`, `completion.rs`
(textual conflicts only, one arm each) and `http.rs` (no other milestone touches it).

## 7. What to prototype first (spike 3X0, about 2 days, measurable)

Build a throwaway page (three.js, instanced cards, CSS2D labels, DOM tree) fed by a fixture of 8 sessions x 12 windows
(plus a 500-node stress fixture) served by a 30-line local server, opened in a real bilterm browser window on the Linux
build host. Record in this document:

| # | Question | Pass | Fail action |
|---|---|---|---|
| S1 | WebGL2 context in a bilterm CDP window with `--enable-unsafe-swiftshader` added for that window only | context created, renderer string logged, fallback to tree when absent | no-go for in-canvas 3D; ship tree + `--external` only |
| S2 | Frame rate under SwiftShader at 1280x720, 200 nodes, continuous camera motion, measured as screencast frames delivered per second to `poll_screencast_frame`; idle rate with render-on-demand | at least 15 fps moving; 0 fps idle for 10 s | drop to flat 2D scene or fewer nodes |
| S3 | Picking: 100 random synthetic clicks via `dispatch_mouse` at projected node centres | 99 or more select the intended node | switch to GPU picking or larger hit radius |
| S4 | End to end: click -> `explorer.focus` -> `window.list` shows the target focused | median under 250 ms | optimise polling, optimistic UI |
| S5 | Tree-shaken bundle size | at most 450 KB min, at most 150 KB brotli | trim imports or drop CSS2D addon |
| S6 | Legibility in the pane: window title labels at 12 px CSS in the bilterm frame (JPEG q70) in Kitty-graphics and half-block modes; contrast of labels at least 4.5:1, node outlines at least 3:1 | readable in Kitty mode; half-block documented as degraded | enlarge labels, hide labels in half-block mode |
| S7 | Does `pane.focus` work for a pane in a parked session, and does the in-process TUI/GUI have an HTTP server (answers two unverified items) | documented answers | adjust 3X1/3X2 |

Kill criteria: if S1 or S2 fails on the Linux build host, the 3D scene becomes an optional enhancement of the DOM tree
that is shown only when WebGL is available, and the milestone ships the accessible explorer first.

### 7.1 Spike results (run 2026-12-19, headless Chrome 159 on the Linux build host, not yet inside a bilterm window)

Code: `spikes/explorer3d/` (throwaway; `measure.js` runs S1-S3 against `serve.js`). Fixture 8 sessions x 12 windows = 104 nodes
(also 16 x 12 = 208).

| # | Result | Verdict |
|---|---|---|
| S1 | Default flags: no WebGL. With `--enable-unsafe-swiftshader`: WebGL2 via ANGLE, Vulkan 1.3, SwiftShader. Confirms decision 3 (flag needed). | PASS. Re-run with bilterm's exact `chrome_args` set (sandbox on, `--force-dark-mode`) plus the flag (`measure-bilterm.js`): same result. Inside a live bilterm pane: not run (needs the 3X3 launch path). |
| S2 | 104 nodes 60.5 fps, 208 nodes 60.8 fps while orbiting; idle 0 frames in 10 s (render on demand). These are the page's own rendered frames, capped by the display refresh rate, not frames delivered through `poll_screencast_frame`. | PASS for the page, also under bilterm's flag set (104 nodes 60.6 fps, 208 nodes 61.0 fps, idle 0). Screencast delivery not yet measured. |
| S3 | 99 of 100 synthetic clicks at projected node centres selected the intended node. The miss was a session platform centre, where a window card stands: expected for this layout. Session nodes need a pickable edge or label. | PASS (99, the threshold) |
| S4 | Needs the 3X1 focus method. | NOT RUN |
| S5 | 544,352 B minified (budget 450 KB), 112,643 B brotli (budget 150 KB). Includes `CSS2DRenderer`. | FAIL on minified size, and it cannot be trimmed: named imports change nothing, `CSS2DRenderer` is only 2.5 KB, and `three.module.js` + `three.core.js` are 538 KB of the 544 KB (the WebGLRenderer floor). Owner call: raise the minified budget to about 600 KB, or drop three.js. Brotli (113 KB, what crosses loopback) is inside its budget. |
| S6 | Measured on a real frame (980x1120) from `tests/explorer_live.rs` (`EXPLORER_LIVE_DUMP`), WCAG contrast. Kitty: label text 19.1:1 against its outline and 6.4:1 against the plane, card wireframe 6.4:1 against the plane; JPEG q70 changes nothing measurable. Half-block (simulated: box downsample to about 108x62 cells, 2 px per cell): label 3.6:1 against the plane, wireframe 2.6:1, label unreadable by eye. Only the session label is drawn in 3D: window cards carry no title label, so the 12 px window-title criterion is not testable yet. | PASS in Kitty mode. Half-block FAILS the 4.5:1 and 3:1 bars and stays documented as degraded (the tree is the fallback). Window title label for the current window added afterwards (`ca10a88`, about 12 px in the frame, other windows stay unlabelled). Half-block figures are a simulation; real terminal output is check #330. |
| S7a | `--http` is read only at `--headless` daemon start (`src/main.rs`). A daemon started without it, including the per-user host `main`, reports `web.status` enabled=false, and no `web.*` RPC starts it. With it, `/health` and `POST /rpc` with the bearer token work. | In-process HTTP is NOT available: 3X2 adds the on-demand loopback listener (risk table fallback) |
| S7b | `session.map` and `workspace.list` list parked sessions with EMPTY window lists; `pane.list` and `window.list` cover only the active session. Pane ids repeat per session. `workspace.select` switches session and works. `pane.focus` with an id that does not exist (2, 3, 999) returns `status: "focused"` and changes nothing. | Data hole confirmed: 3X1 must list parked windows, focus via `workspace.select` then `pane.focus`, and fail on unknown targets |

Kill criteria (S1 or S2 fail on the Linux host): not triggered. Still to run before 3X3 starts: S1/S2 inside a live bilterm pane (screencast delivery), S4 (after 3X1).

## 8. Verification per platform

| Phase | Linux (remote build host) | macOS (GUI checks) | Windows |
|---|---|---|---|
| 3X1 | verify.sh incl. parity and redaction | same tests | build, headless tests |
| 3X2 | verify.sh incl. negative scope tests | same | build; HTTP serving works (no browser needed) |
| 3X3 | `explorer-bundle` stage (Node), unit tests | bundle drift check | synthetic window shows the placeholder; `--external` shows the tree |
| 3X4 | live WebGL test with Chromium + SwiftShader; visible SKIP without Chromium | check Metal/ANGLE path (unverified) and GUI texture | not applicable (no CDP launch) |
| 3X5 | thin TUI/GUI surface golden | GUI texture + z-order | external browser, message |

Headless WebGL test shape (3X4): `tests/explorer_live.rs` gated by `BILTERM_BROWSER_CDP=1` and Chromium discovery
(`discover_chromium_binary`); starts a headless host plane with a fixture workspace (3 sessions), opens the explorer
window with the SwiftShader flag, waits (deadline, no sleeps, `tests/common/mod.rs`) until the page reports ready through
the frame (non-background pixel coverage above a threshold) and the graph epoch, clicks the screen position the layout
module computes for a chosen node (layout is pure TS, mirrored by a small exported JSON of positions in test mode), then
asserts via `workspace.list`/`window.list` that focus moved. No `Runtime.evaluate` is needed because everything is observed
through pixels and RPC. Pixel assertions use thresholds, never exact hashes (SwiftShader output varies by version).

## 9. Windows, macOS, thin clients

- Windows: no CDP launch today, so in-canvas the page cannot run (synthetic engine has no JS). `:explorer` there opens the
  system browser (`--external` behaviour, with the host serving the page) and says why; `:explorer list` stays available.
  A CDP port on Windows (BW5 territory) would lift this; Windows WebGL flags are unverified.
- macOS: CDP discovery exists (`cdp.rs:32-45`); WebGL there normally uses the hardware path in a display session; unverified
  for headless Chrome. GUI texture check required.
- Thin clients: the host runs the browser and serves the page, so thin TUI/GUI see surfaces; limits in 2.6.

## 10. Risks

| Risk | Mitigation |
|---|---|
| No WebGL in bilterm's headless Chrome as launched (measured) | Per-window SwiftShader flag for the explorer only; DOM-tree-first design works without it; spike S1. |
| `--enable-unsafe-swiftshader` weakens the sandbox story | Explorer window only, first-party content only, CSP + navigation lock; never a default. Chromium may change the flag (it was the subject of a removal announcement); pin the check in 3X4 so a Chromium update that breaks it is a visible test failure. |
| Page given too much power | Scoped nonce/token with two methods, negative tests, no cookies, no CORS, same-origin only. |
| Titles leak secrets into a screencast or external browser | Redaction in `explorer.graph`; titles only; external browser is on loopback and token scoped. |
| Misleading accessibility claim | Plan states the in-canvas limit; conformance claimed only for the external-browser view and verified there (automated axe-style check, manual keyboard pass). |
| Data hole (parked sessions) harder than expected | 3X1 first; spike S7 confirms. |
| Frame traffic from continuous rendering | Render on demand, idle 0 fps, S2 measures. |
| Coarse picture in half-block terminals | Detect, hide small labels, say so; the tree and `:explorer list` remain. |
| Node toolchain supply chain | Pinned exact versions, `--ignore-scripts`, lockfile committed, bundle drift gate, three.js is the only runtime dependency. |
| Bundle bloat | Budget gate in `explorer-bundle`. |
| HTTP server unavailable in the in-process TUI/GUI | S7; if true, 3X2 adds a loopback listener started on demand with the existing `validate_http_bind` and token rules. |

## 11. Owner decisions (all 12 decided 2026-12-18/19)

1. **Bridge: scoped loopback HTTP vs CDP binding.** DECIDED 2026-12-18 (owner): scoped loopback HTTP. Recommendation was: scoped loopback HTTP (works in thin clients, external browsers and Windows; no CDP protocol growth). CDP `Runtime.addBinding` stays a later option once its origin behaviour is verified.
2. **Page may not use the full API token.** DECIDED 2026-12-18 (owner): scoped token. Recommendation was yes: nonce -> scoped token, two methods only.
3. **Allow `--enable-unsafe-swiftshader`, for the explorer window only.** DECIDED 2026-12-18 (owner): yes, and the navigation lock is a MUST (not SHOULD). Recommendation was yes, with navigation lock; alternative: require a GPU/display and otherwise show only the tree.
4. **Library.** DECIDED 2026-12-19 (owner): three.js, own layout. Recommendation was three.js, own layout, no 3d-force-graph.
5. **Layout.** DECIDED 2026-12-19 (owner): deterministic 2.5D platforms with a flat toggle. Recommendation was deterministic 2.5D platforms with a flat toggle, not force-directed.
6. **Accessibility scope.** DECIDED 2026-12-19 (owner): DOM tree first, WCAG 2.2 AA for the external-browser view; in-canvas limit documented. Recommendation was: DOM tree primary, WCAG 2.2 AA targeted and tested for the external-browser view, in-canvas limit documented, drawer tree remains the screen-reader path inside bilterm.
7. **Bundle shipping.** DECIDED 2026-12-19 (owner): commit source + built dist + lockfile, with the drift check. Recommendation was: committed source + built `dist` + lockfile, rebuilt-and-compared in a new `explorer-bundle` stage that SKIPs visibly without Node; no Node in the Rust build.
8. **Panes in the map.** DECIDED 2026-12-19 (owner): sessions and windows only in v1. Recommendation was: sessions and windows in v1, panes as sub-nodes in 3X5 only if the spike budget allows.
9. **Read-only vs actions.** DECIDED 2026-12-19 (owner): focus only in v1. Recommendation was: focus only in v1 (no close/move/send from the map).
10. **Order vs BW2.** DECIDED 2026-12-19 (owner): start 3X1-3X3 now; thin-client claim and `--float` wait for BW2. Recommendation was: start 3X1-3X3 now; schedule 3X5's thin-client claim after BW2, and offer `--float` once BW2 lands.
11. **Entry points.** DECIDED 2026-12-19 (owner): `:explorer` and a palette entry, no chord. Recommendation was: `:explorer` and a palette entry, no new global chord (chord table is owned by the index).
12. **Windows v1.** DECIDED 2026-12-19 (owner): external browser plus the text list. Recommendation was: external-browser only plus the text list, until a Windows CDP launch exists.

## 12. Not verified in this research

- Whether the in-process TUI/GUI can start the HTTP/web surface (docs describe `--http` with `--headless`).
- `pane.focus` behaviour for panes of parked sessions; whether another read already lists them (none found by grep).
- `Runtime.addBinding`/`bindingCalled` details (protocol page did not load).
- `Emulation.setEmulatedMedia` accepting `prefers-reduced-motion` and `forced-colors` in the Chromium bilterm uses.
- Why headless Chromium found no WebGL on a host that has GPUs (likely no display/GPU process path; not diagnosed); macOS and Windows WebGL behaviour.
- Tree-shaken three.js size; troika-three-text; Babylon accessibility features; any 3D label-legibility study.
- WCAG 1.4.1/1.4.3/1.4.11/2.1.1/4.1.2 are cited from knowledge of the spec, not re-fetched today.

## 12. 3X3 status (2026-12-19)

Built in `web/explorer` (TypeScript strict; `layout.ts`, `model.ts`, `tree.ts`, `a11y.ts`, `api.ts`, `theme.ts`, `scene.ts`, `main.ts`), 22 `node:test` tests (layout determinism and stability under insert/remove, tree keyboard and ARIA, API token handling, no-WebGL detection). Output is committed to `src/api/explorer_assets/` (the directory the Rust build already embeds; no separate `web/explorer/dist`). Bundle: about 572 KB minified, 120 KB brotli. **Budget assumption, owner decision S5 still pending:** `web/explorer/build.mjs` enforces 600 KB minified / 160 KB brotli, i.e. keeps three.js; dropping three.js instead means rewriting `scene.ts` on canvas 2D. Smoke-tested in headless Chrome against a mock server with and without `--enable-unsafe-swiftshader` (tree renders, canvas renders, click calls `explorer.focus` with the bearer token, nonce removed from the URL, no console or CSP errors). Not yet done: host-sent `theme`, window `kind/minimized/remote` fields (3X1 gap).

## 13. 3X4 status (2026-12-19)

`chrome_args`/`launch` take `software_webgl`; `CdpBrowserBackend::spawn_process` sets it exactly when `origin_lock::explorer_lock_for(url)` is `Some`, so only the locked explorer window gets `--enable-unsafe-swiftshader` (unit test: off by default, once when on, URL still last, sandbox still on). `tests/explorer_live.rs` (opt-in `BILTERM_BROWSER_CDP=1`, visible SKIP without Chromium) runs a headless control plane with the explorer server attached, opens the explorer window, waits for the nonce exchange and graph poll, for a non-empty frame, and for a window card drawn in the 3D half (only possible with a WebGL context), then clicks the card's frame position through `handle_wm_mouse_event` and asserts the page sent `explorer.focus` naming the other window and that focus moved. Deviation from section 6: no layout-JSON export; the card is located by pixels, so the test needs nothing from the page. Thresholds, no exact hashes. Found while testing: the explorer window is tiled beside the terminal, so tests must use `compute_workspace_rects` for its pane rect, not the screen; the page's camera fit now accounts for narrow viewports; the explorer window's title is its own nonce URL until the page sets one (the nonce is spent by then).
