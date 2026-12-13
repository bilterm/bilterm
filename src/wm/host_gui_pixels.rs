//! Host side of the GUI pixel sidebands (thin-client plan step 11d): what the in-process
//! `GuiWorkspaceRenderer` draws on top of the cell layer, produced on the host for GUI thin
//! clients at *their* cell px:
//!
//! - canvas scenes and Tektronix vectors (`PixelCanvasBuffer::render_pane_scene`) per pane,
//! - the agents window graph and Navigator icons (`agents_gui`), which also clear the cells they
//!   cover (the GUI composed frame gets those cells too),
//! - the overlay rects pane pixels hide under (per-cell occlusion), and
//! - per-pane smooth-scroll phases.
//!
//! Everything is a [`Candidate`] for the usual `SurfaceTracker`, so change detection, the media
//! rate limit and the wire caps of PR 9 apply unchanged.

use std::hash::{Hash, Hasher};

use ratatui::buffer::{Buffer, Cell};
use ratatui::layout::Rect;

use super::host_surfaces::fit_rgba_within;
use super::host_view::HostView;
use crate::attach::gui_layer::{CellRect, ScrollHint, GUI_SCENE_ID_BASE, GUI_TOP_ID_BASE};
use crate::attach::limits::{SurfaceLimits, MAX_GUI_OVERLAYS, MAX_GUI_SCROLL_HINTS};
use crate::attach::sideband::{pixel_rev, Candidate};
use crate::pane::CompositePane;
use crate::ui::pixel_canvas::PixelCanvasBuffer;

/// Top-layer id offset of the quick terminal's scene (it floats above every overlay but modals).
const QT_SCENE_OFFSET: u32 = 0x0800_0000;

/// These pixels go only to `gui_pixels` clients, so they use the larger GUI caps.
const LIM: SurfaceLimits = SurfaceLimits::GUI;

/// The GUI-cap downscale (a no-op for anything up to a full 4K-at-2x pane).
fn fit(w: u16, h: u16, rgba: Vec<u8>) -> Option<(u16, u16, Vec<u8>)> {
    fit_rgba_within(w, h, rgba, LIM.surface_bytes, LIM.surface_px)
}

/// Pixels per cell to render a `cols` x `rows` scene at, so it fits the `gui_pixels` per-surface
/// caps: the client's own cell px up to a full-screen pane on a 4K display at 2x; only a larger
/// one is rendered below the client's cell px and scaled up by the client, never refused.
pub fn scene_px_per_cell(cols: u16, rows: u16, cw: u16, ch: u16) -> (u32, u32) {
    let (w, h) = (f64::from(cols.max(1)) * f64::from(cw.max(1)), f64::from(rows.max(1)) * f64::from(ch.max(1)));
    let side = f64::from(LIM.surface_px);
    let k = ((LIM.surface_bytes / 4) as f64 / (w * h)).sqrt().min(side / w).min(side / h).min(1.0);
    let px = |c: u16| ((f64::from(c.max(1)) * k).floor() as u32).max(1);
    (px(cw), px(ch))
}

/// Renders one pane's scene for a client cell size, with the prompt rect left transparent (as the
/// in-process renderer does). `None` when it does not fit the caps.
fn render_scene(pane: &CompositePane, cfg: &crate::config::BiltermConfig, canvas: Rect, prompt: Option<Rect>, cw: u16, ch: u16) -> Option<(u16, u16, Vec<u8>)> {
    let (pcw, pch) = scene_px_per_cell(canvas.width, canvas.height, cw, ch);
    let mut pix = PixelCanvasBuffer::render_pane_scene(pane, cfg, canvas.width, canvas.height, pcw, pch);
    if let Some(pr) = prompt.map(|p| p.intersection(canvas)).filter(|p| p.width > 0 && p.height > 0) {
        let (ox, oy) = (u32::from(pr.x - canvas.x) * pcw, u32::from(pr.y - canvas.y) * pch);
        let (ow, oh) = (u32::from(pr.width) * pcw, u32::from(pr.height) * pch);
        for py in oy..(oy + oh).min(pix.height) {
            for px in ox..(ox + ow).min(pix.width) {
                let i = ((py * pix.width + px) as usize) * 4;
                pix.rgba[i..i + 4].copy_from_slice(&[0, 0, 0, 0]);
            }
        }
    }
    let (w, h) = (u16::try_from(pix.width).ok()?, u16::try_from(pix.height).ok()?);
    fit(w, h, pix.rgba)
}

/// A cheap identity of what `render_scene` would draw, so an unchanged scene is not re-rendered.
/// Sprites and decaying phosphor change without a generation bump: those scenes key on the clock
/// (the tracker's media rate limit then bounds the re-render rate).
fn scene_key(pane: &CompositePane, cfg: &crate::config::BiltermConfig, canvas: Rect, prompt: Option<Rect>, cw: u16, ch: u16) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let (scene, tek) = (pane.canvas_scene(), pane.vt().tektronix());
    (pane.vt().generation(), scene.generation, scene.primitives.len(), scene.plots.len(), scene.sprites.len(), scene.image_view.is_some()).hash(&mut h);
    (tek.segments.len(), tek.decaying_segments.len(), pane.vt().cursor_position()).hash(&mut h);
    (canvas, prompt, cw, ch, std::mem::discriminant(&cfg.theme), std::mem::discriminant(&cfg.focal_zoom_mode), cfg.focal_zoom_pct).hash(&mut h);
    if !scene.sprites.is_empty() || !tek.decaying_segments.is_empty() {
        std::time::Instant::now().hash(&mut h);
    }
    h.finish()
}

fn has_scene(pane: &CompositePane) -> bool {
    pane.canvas_scene().has_visible_content() || pane.vt().tektronix().has_visible_content()
}

impl<'a> HostView<'a> {
    /// Cell rects over which pane pixels are hidden for GUI clients: the floating panels, modals,
    /// menus and the quick terminal (the renderer's overlay set). A blocking state without a rect
    /// (rename dialog, history popup, unsafe-paste prompt, stacked layout) or too many rects gives
    /// one whole-screen rect: every pane pixel hides, the PR 9 rule.
    pub fn gui_overlay_rects(&self, area: Rect) -> Vec<CellRect> {
        let wm = self.wm;
        let ws = wm.shell_layout(area).workspace;
        let modal_open = !matches!(wm.modal(), crate::wm::Modal::None);
        let modal_rect = wm.active_modal_rect(ws);
        let rectless = (modal_open && modal_rect.is_none())
            || wm.rename_dialog_open()
            || wm.active_pane().prompt().history_popup_open
            || wm.active_pane().pending_unsafe_paste().is_some()
            || (wm.layout_mode() == crate::wm::WorkspaceLayoutMode::Stacked && wm.pane_count() > 1);
        let rects = crate::wm::overlays::Overlay::ALL.iter().map(|o| o.rect(wm, area));
        let mut out: Vec<CellRect> = rects.flatten().map(|r| r.intersection(area)).filter(|r| r.width > 0 && r.height > 0).map(CellRect::from).collect();
        out.dedup();
        if rectless || out.len() > MAX_GUI_OVERLAYS {
            return vec![CellRect::from(area)];
        }
        out
    }

    /// Smooth-scroll phases of the panes that are mid-scroll: the pane canvas rows (minus a prompt
    /// band at its top or bottom) are drawn `phase_milli / 1000` of a cell lower on the client.
    pub fn gui_scroll_hints(&self, area: Rect) -> Vec<ScrollHint> {
        let wm = self.wm;
        let framed = wm.is_framed();
        let mut out = Vec::new();
        for (id, outer) in wm.compute_workspace_rects(wm.shell_layout(area).workspace) {
            let Some(pane) = wm.pane(id) else { continue };
            let phase = pane.scroll_state().subcell_offset_px(1000).round() as i16;
            if phase == 0 {
                continue;
            }
            let inner = if framed { crate::wm::inset_window_frame(outer) } else { outer };
            let mut rect = pane.canvas_rect(inner).intersection(area);
            if pane.is_prompt_visible() {
                let pr = pane.prompt_rect(inner).intersection(rect);
                if pr.height > 0 {
                    if pr.bottom() >= rect.bottom() {
                        rect.height = pr.y.saturating_sub(rect.y);
                    } else if pr.y <= rect.y {
                        rect.height = rect.bottom().saturating_sub(pr.bottom());
                        rect.y = pr.bottom();
                    } else {
                        continue; // a prompt band in the middle: keep the rows whole
                    }
                }
            }
            if rect.width > 0 && rect.height > 0 && out.len() < MAX_GUI_SCROLL_HINTS {
                out.push(ScrollHint { rect: rect.into(), phase_milli: phase.clamp(-1000, 1000) });
            }
        }
        out
    }

    /// Canvas scenes and Tektronix vectors of the visible panes, rendered at `(cw, ch)` px per cell
    /// when the tracker asks for pixels (ids `GUI_SCENE_ID_BASE | pane`; the quick terminal's is a
    /// top-layer id).
    pub fn gui_scene_candidates(&self, area: Rect, cw: u16, ch: u16) -> Vec<Candidate<'a>> {
        let wm = self.wm;
        let ws = wm.shell_layout(area).workspace;
        let framed = wm.is_framed();
        let mut places: Vec<(u32, &'a CompositePane, Rect, Option<Rect>)> = Vec::new();
        for (id, outer) in wm.compute_workspace_rects(ws) {
            let Some(pane) = wm.pane(id) else { continue };
            let inner = if framed { crate::wm::inset_window_frame(outer) } else { outer };
            let sid = GUI_SCENE_ID_BASE | (u32::try_from(id).unwrap_or(0) & 0xffff);
            places.push((sid, pane, pane.canvas_rect(inner), pane.is_prompt_visible().then(|| pane.prompt_rect(inner))));
        }
        if wm.is_quick_terminal_visible() {
            let qt = &wm.quick_terminal().pane;
            let outer = wm.quick_terminal().overlay_rect(ws);
            let sid = GUI_TOP_ID_BASE + QT_SCENE_OFFSET + (u32::try_from(qt.id()).unwrap_or(0) & 0xffff);
            places.push((sid, qt, qt.canvas_rect(outer), qt.is_prompt_visible().then(|| qt.prompt_rect(outer))));
        }
        let cfg = wm.config();
        let mut out = Vec::new();
        for (id, pane, canvas, prompt) in places {
            let canvas = canvas.intersection(area);
            if canvas.width == 0 || canvas.height == 0 || !has_scene(pane) {
                continue;
            }
            out.push(Candidate {
                id,
                col: canvas.x,
                row: canvas.y,
                cols: canvas.width,
                rows: canvas.height,
                src_key: scene_key(pane, cfg, canvas, prompt, cw, ch),
                media: true,
                pixels: Box::new(move || render_scene(pane, cfg, canvas, prompt, cw, ch)),
            });
        }
        out
    }

    /// The agents graph and Navigator icon textures at `(cw, ch)` px per cell, as top-layer
    /// candidates. `cells` (the GUI composed frame, row-major over `area`) gets the in-process
    /// pass's edits: covered cells cleared, graph labels drawn. Those edits do not depend on the
    /// cell px (panels are drawn at 100 % on the host).
    pub fn gui_agents_candidates(&self, area: Rect, cw: u16, ch: u16, cells: &mut Vec<Cell>) -> Vec<Candidate<'static>> {
        let wm = self.wm;
        if cells.len() != usize::from(area.width) * usize::from(area.height) {
            return Vec::new();
        }
        let ws = wm.shell_layout(area).workspace;
        let mut buf = Buffer::empty(area);
        buf.content = std::mem::take(cells);
        let mut surface = crate::ui::renderer::GuiFrameSurface::default();
        let tick = wm.drawer().spinner_tick() as u64;
        crate::ui::agents_gui::push_agents_gui_textures(wm, ws, area, cw, ch, &mut buf, &mut surface, tick);
        *cells = buf.content;
        let (cw32, ch32) = (u32::from(cw.max(1)), u32::from(ch.max(1)));
        let mut out = Vec::new();
        for img in surface.images {
            let Some(off) = img.id.checked_sub(crate::ui::agents_gui::GRAPH_TEXTURE_ID) else { continue };
            let (col, row) = (img.x_px / cw32, img.y_px / ch32);
            let (cols, rows) = ((img.x_px + img.width_px).div_ceil(cw32) - col, (img.y_px + img.height_px).div_ceil(ch32) - row);
            let (Ok(c), Ok(r), Ok(cs), Ok(rs)) = (u16::try_from(col), u16::try_from(row), u16::try_from(cols), u16::try_from(rows)) else { continue };
            if cs == 0 || rs == 0 || u32::from(c) + u32::from(cs) > u32::from(area.width) || u32::from(r) + u32::from(rs) > u32::from(area.height) {
                continue;
            }
            let Some((w, h, rgba)) = pad_to_cells(&img, col * cw32, row * ch32, cols * cw32, rows * ch32) else { continue };
            out.push(Candidate {
                id: GUI_TOP_ID_BASE + off,
                col: c,
                row: r,
                cols: cs,
                rows: rs,
                src_key: pixel_rev(w, h, &rgba),
                media: true,
                pixels: Box::new(move || fit(w, h, rgba)),
            });
        }
        out
    }
}

/// Places a pixel-positioned texture into a transparent canvas covering whole cells (origin
/// `(x0, y0)`, size `w` x `h` px), nearest-neighbour scaled from its source size. `None` when a
/// side would not fit a `u16`.
fn pad_to_cells(img: &crate::ui::renderer::GuiImageTexture, x0: u32, y0: u32, w: u32, h: u32) -> Option<(u16, u16, Vec<u8>)> {
    let (sw, sh) = (u32::from(img.pixel_width), u32::from(img.pixel_height));
    if sw == 0 || sh == 0 || img.rgba_bytes.len() < (sw * sh * 4) as usize || img.width_px == 0 || img.height_px == 0 {
        return None;
    }
    let (w16, h16) = (u16::try_from(w).ok()?, u16::try_from(h).ok()?);
    if u64::from(w) * u64::from(h) * 4 > (64 << 20) {
        return None;
    }
    let mut out = vec![0u8; (w * h * 4) as usize];
    let (dx, dy) = (img.x_px - x0, img.y_px - y0);
    for y in 0..img.height_px.min(h - dy) {
        let sy = y * sh / img.height_px;
        for x in 0..img.width_px.min(w - dx) {
            let sx = x * sw / img.width_px;
            let s = ((sy * sw + sx) * 4) as usize;
            let d = (((dy + y) * w + dx + x) * 4) as usize;
            out[d..d + 4].copy_from_slice(&img.rgba_bytes[s..s + 4]);
        }
    }
    Some((w16, h16, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scene_px_fits_the_surface_caps_and_keeps_small_panes_native() {
        assert_eq!(scene_px_per_cell(20, 10, 9, 18), (9, 18), "180x180 px fits as is");
        assert_eq!(scene_px_per_cell(80, 24, 9, 18), (9, 18), "a typical pane renders at the client's cell px");
        // Full-screen pane on a 4K display at 2x: 3840x2160 backing px (e.g. 240x60 cells of 16x36).
        assert_eq!(scene_px_per_cell(240, 60, 16, 36), (16, 36), "4K at 2x full screen stays native");
        for (cols, rows, cw, ch) in [(80, 24, 9, 18), (200, 60, 9, 18), (500, 200, 9, 18), (241, 61, 16, 36), (500, 200, 32, 64)] {
            let (pcw, pch) = scene_px_per_cell(cols, rows, cw, ch);
            let (w, h) = (u32::from(cols) * pcw, u32::from(rows) * pch);
            assert!(w <= u32::from(LIM.surface_px) && h <= u32::from(LIM.surface_px), "{cols}x{rows}: {w}x{h}");
            assert!((w as usize * h as usize * 4) <= LIM.surface_bytes, "{cols}x{rows}: {w}x{h}");
            assert!(pcw >= 1 && pch >= 1);
        }
        assert!(scene_px_per_cell(241, 61, 16, 36).0 < 16, "just past 4K at 2x: scaled down to fit");
    }

    #[test]
    fn pad_places_the_texture_at_its_pixel_offset_inside_whole_cells() {
        let img = crate::ui::renderer::GuiImageTexture { id: 1, x_px: 3, y_px: 2, width_px: 2, height_px: 1, pixel_width: 2, pixel_height: 1, rgba_bytes: vec![1, 2, 3, 255, 4, 5, 6, 255] };
        let (w, h, px) = pad_to_cells(&img, 0, 0, 8, 4).unwrap();
        assert_eq!((w, h), (8, 4));
        let at = |x: usize, y: usize| &px[(y * 8 + x) * 4..(y * 8 + x) * 4 + 4];
        assert_eq!(at(3, 2), &[1, 2, 3, 255]);
        assert_eq!(at(4, 2), &[4, 5, 6, 255]);
        assert_eq!(at(0, 0), &[0, 0, 0, 0], "padding is transparent");
    }
}
