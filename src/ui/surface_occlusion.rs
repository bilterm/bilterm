//! Per-surface occlusion & RGBA sub-rectangle cropping (`BW2`, `milestone-browser-window.md` 3.6).
//!
//! Replaces the all-or-nothing `has_blocking_overlay` rule: a browser/video surface ships whenever
//! its uncovered area is at least 50% of its full rectangle, clipped to the largest uncovered
//! sub-rectangle. Rectless global modals still block all surfaces.

use ratatui::layout::Rect;

use crate::pane::PaneId;
use crate::wm::overlays::Overlay;
use crate::wm::{Modal, WindowManager};

/// Captures the active overlay rectangles and pane z-order for a frame.
#[derive(Clone, Debug, Default)]
pub struct OcclusionContext {
    pub global_blocked: bool,
    pub overlays: Vec<(Overlay, Rect)>,
    pub panes: Vec<(PaneId, Rect)>,
}

impl OcclusionContext {
    /// Captures occlusion state from `wm` at host `screen` viewport.
    pub fn capture(wm: &WindowManager, screen: Rect) -> Self {
        let ws = wm.shell_layout(screen).workspace;
        let global_blocked = (!matches!(wm.modal(), Modal::None) && wm.active_modal_rect(ws).is_none())
            || wm.exit_guard_state().is_some()
            || wm.active_pane().prompt().history_popup_open
            || wm.active_pane().pending_unsafe_paste().is_some();
        let overlays = Overlay::ALL
            .iter()
            .filter_map(|&o| o.drawn_rect(wm, screen).map(|r| (o, r)))
            .collect();
        let panes = wm.compute_workspace_rects(ws);
        Self {
            global_blocked,
            overlays,
            panes,
        }
    }

    /// Returns the largest uncovered sub-rectangle of `media_rect` for `pane_id` (or `None` when
    /// blocked or less than 50% uncovered).
    pub fn visible_rect_for(
        &self,
        pane_id: PaneId,
        media_rect: Rect,
        include_overlays: bool,
    ) -> Option<Rect> {
        if include_overlays && self.global_blocked {
            return None;
        }
        let mut occluders = Vec::new();
        if let Some(idx) = self.panes.iter().position(|(id, _)| *id == pane_id) {
            occluders.extend(self.panes[idx + 1..].iter().map(|(_, r)| *r));
            if include_overlays {
                occluders.extend(self.overlays.iter().map(|(_, r)| *r));
            }
        } else if include_overlays {
            // Quick terminal or detached pane: only overlays strictly above QuickTerminal occlude it.
            occluders.extend(
                self.overlays
                    .iter()
                    .filter(|(o, _)| *o as u8 > Overlay::QuickTerminal as u8)
                    .map(|(_, r)| *r),
            );
        }
        largest_uncovered_rect(media_rect, &occluders)
    }
}

/// Returns the largest axis-aligned sub-rectangle of `target` not covered by any rect in
/// `occluders`, or `None` if `target` is empty or the best uncovered area is `< 50%` of `target`.
pub fn largest_uncovered_rect(target: Rect, occluders: &[Rect]) -> Option<Rect> {
    if target.width == 0 || target.height == 0 {
        return None;
    }
    let clipped: Vec<Rect> = occluders
        .iter()
        .filter_map(|&r| {
            let x0 = r.x.max(target.x);
            let y0 = r.y.max(target.y);
            let x1 = r.right().min(target.right());
            let y1 = r.bottom().min(target.bottom());
            (x1 > x0 && y1 > y0).then(|| Rect::new(x0, y0, x1 - x0, y1 - y0))
        })
        .collect();
    if clipped.is_empty() {
        return Some(target);
    }

    let mut xs = Vec::with_capacity(clipped.len() * 2 + 2);
    let mut ys = Vec::with_capacity(clipped.len() * 2 + 2);
    xs.push(target.x);
    xs.push(target.right());
    ys.push(target.y);
    ys.push(target.bottom());
    for &r in &clipped {
        xs.push(r.x);
        xs.push(r.right());
        ys.push(r.y);
        ys.push(r.bottom());
    }
    xs.sort_unstable();
    xs.dedup();
    ys.sort_unstable();
    ys.dedup();

    let nx = xs.len().saturating_sub(1);
    let ny = ys.len().saturating_sub(1);
    if nx == 0 || ny == 0 {
        return None;
    }

    let mut blocked = vec![false; nx * ny];
    for iy in 0..ny {
        let (y0, y1) = (ys[iy], ys[iy + 1]);
        for ix in 0..nx {
            let (x0, x1) = (xs[ix], xs[ix + 1]);
            if clipped
                .iter()
                .any(|r| r.x <= x0 && r.right() >= x1 && r.y <= y0 && r.bottom() >= y1)
            {
                blocked[iy * nx + ix] = true;
            }
        }
    }

    let mut best_area: u32 = 0;
    let mut best: Option<Rect> = None;
    for y0_idx in 0..ny {
        let mut row_ok = vec![true; nx];
        for y1_idx in (y0_idx + 1)..=ny {
            let h = u32::from(ys[y1_idx] - ys[y0_idx]);
            for ix in 0..nx {
                if blocked[(y1_idx - 1) * nx + ix] {
                    row_ok[ix] = false;
                }
            }
            let mut run_start: Option<usize> = None;
            for ix in 0..=nx {
                let ok = ix < nx && row_ok[ix];
                match (ok, run_start) {
                    (true, None) => run_start = Some(ix),
                    (false, Some(s)) => {
                        let w = u32::from(xs[ix] - xs[s]);
                        let area = w * h;
                        if area > best_area {
                            best_area = area;
                            best = Some(Rect::new(
                                xs[s],
                                ys[y0_idx],
                                xs[ix] - xs[s],
                                ys[y1_idx] - ys[y0_idx],
                            ));
                        }
                        run_start = None;
                    }
                    _ => {}
                }
            }
        }
    }

    let orig_area = u32::from(target.width) * u32::from(target.height);
    best.filter(|_| best_area > 0 && best_area * 2 >= orig_area)
}

/// Crops an RGBA buffer (`src_w` x `src_h`) representing `full` down to `sub`.
pub fn crop_rgba_to_subrect(
    src: &[u8],
    src_w: u16,
    src_h: u16,
    full: Rect,
    sub: Rect,
) -> (u16, u16, Vec<u8>) {
    let raw_len = usize::from(src_w) * usize::from(src_h) * 4;
    if src_w == 0 || src_h == 0 || src.len() < raw_len {
        return (0, 0, Vec::new());
    }
    if full == sub || full.width == 0 || full.height == 0 {
        return (src_w, src_h, src[..raw_len].to_vec());
    }
    let sw = u32::from(src_w);
    let sh = u32::from(src_h);
    let fw = u32::from(full.width);
    let fh = u32::from(full.height);
    let rx0 = u32::from(sub.x.saturating_sub(full.x)).min(fw);
    let ry0 = u32::from(sub.y.saturating_sub(full.y)).min(fh);
    let rx1 = u32::from(sub.right().saturating_sub(full.x)).clamp(rx0, fw);
    let ry1 = u32::from(sub.bottom().saturating_sub(full.y)).clamp(ry0, fh);

    let sx0 = ((rx0 * sw) / fw).min(sw.saturating_sub(1)) as usize;
    let sy0 = ((ry0 * sh) / fh).min(sh.saturating_sub(1)) as usize;
    let sx1 = ((rx1 * sw) / fw).clamp((sx0 + 1) as u32, sw) as usize;
    let sy1 = ((ry1 * sh) / fh).clamp((sy0 + 1) as u32, sh) as usize;
    let cw = sx1 - sx0;
    let ch = sy1 - sy0;
    let stride = usize::from(src_w) * 4;
    let mut out = Vec::with_capacity(cw * ch * 4);
    for y in sy0..sy1 {
        let start = y * stride + sx0 * 4;
        out.extend_from_slice(&src[start..start + cw * 4]);
    }
    (cw as u16, ch as u16, out)
}
