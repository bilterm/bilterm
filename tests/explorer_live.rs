//! 3X4: the explorer page in a real headless Chrome inside a bilterm browser window.
//!
//! Opt-in like `browser_cdp_live`: runs only with `BILTERM_BROWSER_CDP=1` and a Chromium-family
//! browser (`BILTERM_CHROME_PATH` or discovery); otherwise it prints `SKIPPED` (listed by verify.sh).
//! Nothing is evaluated inside the page. Everything is observed through pixels (the screencast
//! frame) and the control plane (`explorer.graph`/`explorer.focus` calls, `window.list` state).
//! Pixel checks use thresholds, never exact hashes: SwiftShader output varies by version.
//!
//! It also pins the flag: the explorer window launches with `--enable-unsafe-swiftshader`, so a
//! Chromium update that breaks software WebGL shows up here as a failure, not as a silent blank page.
//!
//! `BILTERM_BROWSER_CDP=1 cargo test --test explorer_live -- --nocapture`
#![cfg(unix)]

mod common;

use std::time::{Duration, Instant};

use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use bilterm::api::{AutomationControlPlane, RpcRequest};
use bilterm::input::mouse::handle_wm_mouse_event;
use bilterm::pane::browser_canvas::MediaRgbaFrame;

fn browser_frame(plane: &AutomationControlPlane) -> Option<&MediaRgbaFrame> {
    plane.wm.active_pane().browser_canvas()?.cached_frame()
}

/// Serves the control-plane requests that the explorer server forwards, and tallies them.
struct Pump {
    rx: tokio::sync::mpsc::Receiver<RpcRequest>,
    graph_calls: usize,
    focus_calls: Vec<String>,
}

impl Pump {
    fn run(&mut self, plane: &mut AutomationControlPlane) {
        while let Ok(req) = self.rx.try_recv() {
            if req.line.contains("\"explorer.graph\"") {
                self.graph_calls += 1;
            }
            if req.line.contains("\"explorer.focus\"") {
                self.focus_calls.push(req.line.clone());
            }
            let _ = req.reply.send(plane.handle_jsonrpc_line(&req.line));
        }
    }
}

/// Drives the host tick (what the real loop does) until `cond` holds or `what` times out.
fn wait_for(plane: &mut AutomationControlPlane, pump: &mut Pump, what: &str, secs: u64, cond: impl Fn(&AutomationControlPlane, &Pump) -> bool) {
    let start = Instant::now();
    loop {
        pump.run(plane);
        plane.wm.poll_all_ptys();
        if cond(plane, pump) {
            eprintln!("  ok  {what} ({} ms)", start.elapsed().as_millis());
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(secs), "timed out after {secs}s waiting for: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn px(f: &MediaRgbaFrame, x: usize, y: usize) -> (i32, i32, i32) {
    let i = (y * usize::from(f.width_px) + x) * 4;
    (i32::from(f.rgba[i]), i32::from(f.rgba[i + 1]), i32::from(f.rgba[i + 2]))
}

fn near(a: (i32, i32, i32), b: (i32, i32, i32), tol: i32) -> bool {
    (a.0 - b.0).abs() <= tol && (a.1 - b.1).abs() <= tol && (a.2 - b.2).abs() <= tol
}

/// Share of pixels that differ from the corner pixel (page background), in 0..=1.
fn coverage(f: &MediaRgbaFrame) -> f32 {
    let bg = px(f, usize::from(f.width_px) - 1, 2);
    let (w, h) = (usize::from(f.width_px), usize::from(f.height_px));
    let mut n = 0usize;
    for y in (0..h).step_by(3) {
        for x in (0..w).step_by(3) {
            if !near(px(f, x, y), bg, 12) {
                n += 1;
            }
        }
    }
    n as f32 / ((w / 3 + 1) * (h / 3 + 1)) as f32
}

/// Pixels of the right-hand (3D) half that look like a window card: grey, light, low saturation.
/// Returns the centroid of the largest connected blob, as frame pixels.
fn find_card(f: &MediaRgbaFrame) -> Option<(usize, usize, usize)> {
    let (w, h) = (usize::from(f.width_px), usize::from(f.height_px));
    let is_card = |x: usize, y: usize| {
        let (r, g, b) = px(f, x, y);
        let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
        mx > 120 && mx - mn < 60 && b >= r && mx - mn > 8
    };
    let mut seen = vec![false; w * h];
    let mut best: Option<(usize, usize, usize)> = None;
    for y0 in 0..h {
        for x0 in (w * 35 / 100)..w {
            if seen[y0 * w + x0] || !is_card(x0, y0) {
                continue;
            }
            let (mut stack, mut n, mut sx, mut sy) = (vec![(x0, y0)], 0usize, 0usize, 0usize);
            seen[y0 * w + x0] = true;
            while let Some((x, y)) = stack.pop() {
                n += 1;
                sx += x;
                sy += y;
                for (nx, ny) in [(x.wrapping_sub(1), y), (x + 1, y), (x, y.wrapping_sub(1)), (x, y + 1)] {
                    if nx < w && ny < h && nx >= w * 35 / 100 && !seen[ny * w + nx] && is_card(nx, ny) {
                        seen[ny * w + nx] = true;
                        stack.push((nx, ny));
                    }
                }
            }
            if n > 30 && best.is_none_or(|b| n > b.2) {
                best = Some((sx / n, sy / n, n));
            }
        }
    }
    best
}

fn dump(f: &MediaRgbaFrame, name: &str) {
    if let Ok(dir) = std::env::var("EXPLORER_LIVE_DUMP") {
        let mut out = format!("P6\n{} {}\n255\n", f.width_px, f.height_px).into_bytes();
        for p in f.rgba.chunks(4) {
            out.extend_from_slice(&p[..3]);
        }
        let _ = std::fs::write(std::path::Path::new(&dir).join(name), out);
    }
}

#[test]
fn explorer_renders_webgl_and_click_focuses_the_window() {
    if std::env::var("BILTERM_BROWSER_CDP").as_deref() != Ok("1") {
        common::skip("explorer_live: set BILTERM_BROWSER_CDP=1 (and install Chromium) to run");
        return;
    }
    if bilterm::pane::browser_canvas::cdp::discover_chromium_binary().is_none() {
        common::skip("explorer_live: no Chromium-family browser found (BILTERM_CHROME_PATH)");
        return;
    }
    let (_guard, _dirs) = common::sandbox_user_dirs();
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let screen = Rect::new(0, 0, 200, 60);
    let mut plane = AutomationControlPlane::new_headless(60, 200);
    let (tx, rx) = tokio::sync::mpsc::channel::<RpcRequest>(64);
    plane.wm.explorer_state().attach_runtime(tx, rt.handle().clone());
    let mut pump = Pump { rx, graph_calls: 0, focus_calls: Vec::new() };

    let terminal = plane.wm.active_pane_id();
    plane.wm.explorer_open(false).expect("explorer window opens");
    let explorer = plane.wm.active_pane_id();
    assert_ne!(explorer, terminal, "the explorer is a new window");
    let b = plane.wm.active_pane().browser_canvas().expect("browser canvas");
    assert!(b.current_url().contains("/explorer/"), "{}", b.current_url());
    assert!(b.is_locked(), "the explorer window carries the navigation lock");

    wait_for(&mut plane, &mut pump, "DevTools handshake", 30, |p, _| p.wm.active_pane().browser_canvas().is_some_and(|b| b.backend_name() == "cdp"));
    wait_for(&mut plane, &mut pump, "the page exchanged its nonce and asked for the graph", 30, |_, pu| pu.graph_calls >= 1);
    wait_for(&mut plane, &mut pump, "a non-empty frame (WebGL scene or tree drawn)", 30, |p, _| browser_frame(p).is_some_and(|f| coverage(f) > 0.04));
    // The 3D half only draws with a WebGL context: look for a window card in it.
    wait_for(&mut plane, &mut pump, "a window card is drawn in the 3D view (WebGL context obtained)", 30, |p, _| browser_frame(p).is_some_and(|f| find_card(f).is_some()));
    let f = browser_frame(&plane).unwrap();
    dump(f, "explorer.ppm");
    let (cx, cy, size) = find_card(f).unwrap();
    eprintln!("  card at frame px ({cx},{cy}), {size} px; frame {}x{}", f.width_px, f.height_px);

    // Click it through the mouse path. The explorer is tiled next to the terminal, so use its own
    // pane rect. Frame px -> cell inside the canvas body (first row is the nav bar).
    let pane_rect = plane.wm.compute_workspace_rects(screen).into_iter().find(|(id, _)| *id == explorer).map(|(_, r)| r).expect("explorer pane rect");
    let canvas = plane.wm.active_pane().canvas_rect(pane_rect);
    let body = Rect::new(canvas.x, canvas.y + 1, canvas.width, canvas.height - 1);
    let (fw, fh) = (f64::from(f.width_px), f64::from(f.height_px));
    let col = body.x + ((cx as f64 / fw) * f64::from(body.width)) as u16;
    let row = body.y + ((cy as f64 / fh) * f64::from(body.height)) as u16;
    let prompt = plane.wm.active_pane().prompt_rect(pane_rect);
    assert!(!(row >= prompt.y && row < prompt.bottom() && col >= prompt.x && col < prompt.right()), "the card is under the floating prompt");
    // Move, press and release with the host tick in between, like a real pointer.
    for kind in [MouseEventKind::Moved, MouseEventKind::Down(MouseButton::Left), MouseEventKind::Up(MouseButton::Left)] {
        handle_wm_mouse_event(&mut plane.wm, MouseEvent { kind, column: col, row, modifiers: KeyModifiers::NONE }, screen).unwrap();
        for _ in 0..5 {
            plane.wm.poll_all_ptys();
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    wait_for(&mut plane, &mut pump, "the page sent explorer.focus for the clicked window", 20, |_, pu| !pu.focus_calls.is_empty());
    wait_for(&mut plane, &mut pump, "focus moved to the terminal window", 10, |p, _| p.wm.active_pane_id() == terminal);
    let call = pump.focus_calls.last().unwrap();
    assert!(call.contains(&format!("\"window\":{terminal}")), "focus call names the terminal window: {call}");
}
