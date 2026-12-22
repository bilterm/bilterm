//! Host-side collection of pixel surfaces for thin clients (thin-client plan PR 9): the Kitty
//! Graphics / Sixel placements a pane's child drew (already decoded by the VT to RGBA) and the
//! visible browser/video canvases, positioned on the composed screen. The cells of the composed
//! frame still carry the half-block rendering of the same pixels, so a client that cannot paint
//! pixels (or a surface that is dropped) degrades to exactly what in-process half-block mode shows.
//!
//! Overlays hide pixels the same way as in the in-process true-pixel path
//! (`tui_media_gfx::has_blocking_overlay`): while any modal, drawer, floating panel or stacked
//! layout is up, no surface is produced.

use ratatui::layout::Rect;

use super::host_compose::{ComposedFrame, MAX_COMPOSE_COLS, MAX_COMPOSE_ROWS};
use super::host_view::HostView;
use crate::attach::limits::{MAX_SURFACE_PX, MAX_SURFACE_RGBA_BYTES};
use crate::attach::sideband::{pixel_rev, Candidate};
use crate::ui::tui_media_gfx;

/// Id space of VT graphics placements (media canvases use `tui_media_gfx`'s browser/video ranges).
const VT_ID_BASE: u32 = 0x4000_0000;

/// Nearest-neighbour downscale so `w * h * 4 <= max_bytes` (and each side <= `MAX_SURFACE_PX`),
/// keeping the aspect ratio. Returns the input unchanged when it already fits.
pub fn fit_rgba(w: u16, h: u16, rgba: Vec<u8>, max_bytes: usize) -> Option<(u16, u16, Vec<u8>)> {
    fit_rgba_within(w, h, rgba, max_bytes, MAX_SURFACE_PX)
}

/// [`fit_rgba`] with an explicit side cap (the `gui_pixels` scenes use `MAX_GUI_SURFACE_PX`).
pub fn fit_rgba_within(w: u16, h: u16, rgba: Vec<u8>, max_bytes: usize, max_side: u16) -> Option<(u16, u16, Vec<u8>)> {
    let (sw, sh) = (usize::from(w), usize::from(h));
    if sw == 0 || sh == 0 || rgba.len() < sw * sh * 4 {
        return None;
    }
    let side_cap = usize::from(max_side);
    if sw * sh * 4 <= max_bytes && sw <= side_cap && sh <= side_cap {
        let mut rgba = rgba;
        rgba.truncate(sw * sh * 4);
        return Some((w, h, rgba));
    }
    let by_bytes = ((max_bytes / 4) as f64 / (sw * sh) as f64).sqrt();
    let by_side = (side_cap as f64 / sw.max(sh) as f64).min(1.0);
    let k = by_bytes.min(by_side).min(1.0);
    let (nw, nh) = (((sw as f64 * k) as usize).max(1), ((sh as f64 * k) as usize).max(1));
    let mut out = Vec::with_capacity(nw * nh * 4);
    for y in 0..nh {
        let sy = y * sh / nh;
        for x in 0..nw {
            let sx = x * sw / nw;
            let o = (sy * sw + sx) * 4;
            out.extend_from_slice(&rgba[o..o + 4]);
        }
    }
    Some((nw as u16, nh as u16, out))
}

impl<'a> HostView<'a> {
    /// Composes `cols` x `rows` and, when `surfaces` is set, also returns the pixel placements
    /// drawn on it. Does not resize panes (see [`HostView::compose`]).
    pub fn compose_with_surfaces(&self, cols: u16, rows: u16, surfaces: bool) -> (ComposedFrame, Vec<Candidate<'a>>) {
        self.compose_with_surfaces_for(cols, rows, surfaces, super::host_compose::ComposeSurface::Tui)
    }

    /// [`HostView::compose_with_surfaces`] for one client surface kind (see [`HostView::compose_for`]).
    pub fn compose_with_surfaces_for(
        &self,
        cols: u16,
        rows: u16,
        surfaces: bool,
        kind: super::host_compose::ComposeSurface,
    ) -> (ComposedFrame, Vec<Candidate<'a>>) {
        if !surfaces {
            return (self.compose_for(cols, rows, kind), Vec::new());
        }
        let (frame, cands, blocked) = self.compose_collect(cols, rows, kind, false);
        (frame, if blocked { Vec::new() } else { cands })
    }

    /// Composes and collects every pixel placement. `unblocked` (a GUI pixel client is attached,
    /// 11d) collects them even while an overlay is up; the returned flag says whether the PR 9
    /// hide-all rule applies to this frame (the caller drops the candidates for other clients).
    pub fn compose_collect(&self, cols: u16, rows: u16, kind: super::host_compose::ComposeSurface, unblocked: bool) -> (ComposedFrame, Vec<Candidate<'a>>, bool) {
        let (c, r) = (cols.clamp(1, MAX_COMPOSE_COLS), rows.clamp(1, MAX_COMPOSE_ROWS));
        let area = Rect::new(0, 0, c, r);
        let (guard, pre_blocked) = if unblocked { tui_media_gfx::begin_collect_unblocked(self.wm, area) } else { (tui_media_gfx::begin_collect(self.wm, area), false) };
        let frame = self.compose_for(cols, rows, kind);
        let media = tui_media_gfx::take_collected();
        let ctx = tui_media_gfx::current_occlusion_context();
        let blocked = pre_blocked || tui_media_gfx::collect_blocked();
        drop(guard);
        if blocked && !unblocked {
            return (frame, Vec::new(), true);
        }
        let include_overlays = !unblocked;
        let mut out = self.vt_graphics(area, &ctx, include_overlays);
        out.extend(self.media_candidates(media, &ctx, include_overlays));
        (frame, out, blocked)
    }

    fn vt_graphics(
        &self,
        viewport: Rect,
        ctx: &crate::ui::surface_occlusion::OcclusionContext,
        include_overlays: bool,
    ) -> Vec<Candidate<'a>> {
        if include_overlays
            && ctx
                .overlays
                .iter()
                .any(|(o, _)| matches!(o, crate::wm::overlays::Overlay::Modal))
        {
            return Vec::new();
        }
        let wm = self.wm;
        let shell = wm.shell_layout(viewport);
        let framed = wm.is_framed();
        let mut out = Vec::new();
        for (id, outer) in wm.compute_workspace_rects(shell.workspace) {
            let Some(pane) = wm.pane(id) else { continue };
            let inner = if framed { crate::wm::inset_window_frame(outer) } else { outer };
            let canvas = pane.canvas_rect(inner);
            let (vt_rows, vt_cols) = pane.vt().size();
            let (render_rows, render_cols) = (canvas.height.min(vt_rows), canvas.width.min(vt_cols));
            for g in pane.vt().graphic_placements() {
                let (cols, rows) = (g.cols.max(1), g.rows.max(1));
                // A placement the pane clips would be scaled wrongly as pixels: leave it to the half-block cells.
                if u32::from(g.col) + u32::from(cols) > u32::from(render_cols) || u32::from(g.row) + u32::from(rows) > u32::from(render_rows) {
                    continue;
                }
                let (pw, ph) = (g.pixel_width.max(1), g.pixel_height.max(1));
                if g.rgba_bytes.len() != usize::from(pw) * usize::from(ph) * 4 {
                    continue;
                }
                let full_rect = Rect::new(canvas.x + g.col, canvas.y + g.row, cols, rows);
                let Some(vis) = ctx.visible_rect_for(id, full_rect, include_overlays) else {
                    continue;
                };
                let sid = VT_ID_BASE | ((u32::try_from(id).unwrap_or(0) & 0x3fff) << 16) | (g.id & 0xffff);
                let rgba = &g.rgba_bytes;
                let (cw, ch, src_key, cropped) = if vis != full_rect {
                    let (cw, ch, buf) = crate::ui::surface_occlusion::crop_rgba_to_subrect(rgba, pw, ph, full_rect, vis);
                    let key = pixel_rev(cw, ch, &buf);
                    (cw, ch, key, Some(buf))
                } else {
                    (pw, ph, pixel_rev(pw, ph, rgba), None)
                };
                out.push(Candidate {
                    id: sid,
                    col: vis.x,
                    row: vis.y,
                    cols: vis.width,
                    rows: vis.height,
                    src_key,
                    media: false,
                    pixels: Box::new(move || {
                        let bytes = cropped.unwrap_or_else(|| rgba.clone());
                        fit_rgba(cw, ch, bytes, MAX_SURFACE_RGBA_BYTES)
                    }),
                });
            }
        }
        out
    }

    fn media_candidates(
        &self,
        placements: Vec<(usize, bool, Rect, Option<tui_media_gfx::PageThemeRgb>)>,
        ctx: &crate::ui::surface_occlusion::OcclusionContext,
        include_overlays: bool,
    ) -> Vec<Candidate<'a>> {
        let mut out = Vec::new();
        for (pane_id, is_video, rect, theme) in placements {
            let Some(vis) = ctx.visible_rect_for(pane_id, rect, include_overlays) else {
                continue;
            };
            let Some(pane) = self.wm.pane(pane_id) else { continue };
            let frame = if is_video { pane.video_canvas().and_then(|v| v.cached_frame()) } else { pane.browser_canvas().and_then(|b| b.cached_frame()) };
            let Some(f) = frame else { continue };
            let Some(sid) = tui_media_gfx::encode::image_id(is_video, pane_id) else { continue };
            let (w, h, seq, data) = (f.width_px, f.height_px, f.seq, f.rgba.clone());
            if usize::from(w) * usize::from(h) * 4 == 0 || data.len() < usize::from(w) * usize::from(h) * 4 || vis.width == 0 || vis.height == 0 {
                continue;
            }
            let src_key = if seq != 0 {
                seq ^ (u64::from(w) << 40) ^ (u64::from(h) << 24) ^ (u64::from(vis.x) << 12) ^ u64::from(vis.y)
            } else {
                pixel_rev(w, h, &data) ^ (u64::from(vis.x) << 12) ^ u64::from(vis.y)
            };
            out.push(Candidate {
                id: sid,
                col: vis.x,
                row: vis.y,
                cols: vis.width,
                rows: vis.height,
                src_key,
                media: true,
                pixels: Box::new(move || {
                    let raw = usize::from(w) * usize::from(h) * 4;
                    let themed = tui_media_gfx::apply_theme_rgba(w, h, &data[..raw], theme).into_owned();
                    if vis != rect {
                        let (cw, ch, cropped) = crate::ui::surface_occlusion::crop_rgba_to_subrect(&themed, w, h, rect, vis);
                        fit_rgba(cw, ch, cropped, MAX_SURFACE_RGBA_BYTES)
                    } else {
                        fit_rgba(w, h, themed, MAX_SURFACE_RGBA_BYTES)
                    }
                }),
            });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_keeps_small_images_and_downscales_big_ones_within_the_cap() {
        let small = vec![7u8; 4 * 4 * 4];
        assert_eq!(fit_rgba(4, 4, small.clone(), 1 << 20), Some((4, 4, small)));
        let big = vec![9u8; 1200 * 800 * 4];
        let (w, h, d) = fit_rgba(1200, 800, big, MAX_SURFACE_RGBA_BYTES).unwrap();
        assert!(d.len() == usize::from(w) * usize::from(h) * 4 && d.len() <= MAX_SURFACE_RGBA_BYTES);
        assert!((f64::from(w) / f64::from(h) - 1.5).abs() < 0.05, "aspect kept: {w}x{h}");
        assert!(d.iter().all(|b| *b == 9));
        assert_eq!(fit_rgba(0, 4, vec![], 100), None);
        assert_eq!(fit_rgba(4, 4, vec![0; 8], 100), None, "short buffer refused");
        let (w, _, d) = fit_rgba(4000, 1, vec![1u8; 4000 * 4], usize::MAX).unwrap();
        assert!(w <= MAX_SURFACE_PX && d.len() == usize::from(w) * 4, "side cap applies");
    }
}
