//! GUI thin-client paint prep (PR 11 spike, `docs/plans/gui-thin-client-spike.md`): turns the
//! host's composed cell stream ([`Screen`]) plus the `Surfaces` pixel sideband into the same
//! [`GuiFrameSurface`] (quads, glyph runs, image textures) the in-process GUI hands to its X11 /
//! GDI / CoreText canvases. Pure and window-free, so it is tested headlessly; option A of the
//! thin-client plan (cell-only fidelity + pixel surfaces).

use std::collections::BTreeMap;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Modifier;

use super::screen::Screen;
use crate::attach::client::ui::paint;
use crate::attach::gui_layer::{is_top_layer, validate_gui_layer, CellRect, ScrollHint};
use crate::attach::limits::SurfaceLimits;
use crate::attach::sideband::{validate_surfaces_with, SurfaceItem};
use crate::ui::renderer::{ratatui_color_to_rgba, GuiFrameSurface, GuiGlyphRun, GuiImageTexture, GuiQuadPrimitive};
use crate::vt::snapshot::GridSnapshot;

/// Colours for cells the host left at the terminal default (`Color::Reset`); the in-process GUI
/// uses the same two palette slots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GuiDefaults {
    pub fg: [u8; 4],
    pub bg: [u8; 4],
}

impl GuiDefaults {
    pub fn from_config(cfg: &crate::config::BiltermConfig) -> Self {
        let pal = cfg.palette();
        Self { fg: ratatui_color_to_rgba(pal.title_fg, [255, 255, 255, 255]), bg: ratatui_color_to_rgba(pal.window_frame_bg, [0, 0, 0x84, 255]) }
    }
}

impl Default for GuiDefaults {
    fn default() -> Self {
        Self { fg: [255, 255, 255, 255], bg: [0, 0, 0x84, 255] }
    }
}

struct Pixels {
    rev: u64,
    w: u16,
    h: u16,
    rgba: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Placement {
    id: u32,
    rect: (u16, u16, u16, u16),
}

/// Client-side copy of the host's pixel surfaces, drawn as GPU textures instead of Kitty escapes.
/// Same rules as the TUI [`super::surfaces::SurfaceView`]: a malformed frame is refused whole,
/// only listed ids stay cached (bounded by the per-frame caps). With the 11d `GuiLayer` it also
/// hides pane pixels per cell under the host's overlay rects and offsets smooth-scrolling rows.
#[derive(Default)]
pub struct GuiSurfaces {
    cache: BTreeMap<u32, Pixels>,
    placed: Vec<Placement>,
    overlays: Vec<CellRect>,
    scroll: Vec<ScrollHint>,
}

impl GuiSurfaces {
    /// Applies one complete placement list. The session already validated it under the link's
    /// negotiated caps; this re-checks against the largest caps a GUI client ever accepts.
    pub fn apply(&mut self, screen_cols: u16, screen_rows: u16, items: &[SurfaceItem]) -> Result<(), String> {
        let lim = SurfaceLimits::GUI;
        validate_surfaces_with(screen_cols, screen_rows, items, &lim).map_err(|e| e.to_string())?;
        let mut decoded = Vec::new();
        for it in items {
            if let Some(rgba) = it.decode_rgba_with(&lim).map_err(|e| e.to_string())? {
                decoded.push((it.id, Pixels { rev: it.rev, w: it.px_w, h: it.px_h, rgba }));
            }
        }
        self.cache.extend(decoded);
        let placed: Vec<Placement> = items
            .iter()
            .filter(|it| self.cache.get(&it.id).is_some_and(|p| p.rev == it.rev && (p.w, p.h) == (it.px_w, it.px_h)))
            .map(|it| Placement { id: it.id, rect: (it.col, it.row, it.cols, it.rows) })
            .collect();
        self.cache.retain(|id, _| placed.iter().any(|p| p.id == *id));
        self.placed = placed;
        Ok(())
    }

    /// Applies one `GuiLayer` (the complete current one). A malformed one is refused whole and
    /// the previous layer stays.
    pub fn apply_layer(&mut self, screen_cols: u16, screen_rows: u16, overlays: &[CellRect], scroll: &[ScrollHint]) -> Result<(), String> {
        validate_gui_layer(screen_cols, screen_rows, overlays, scroll).map_err(|e| e.to_string())?;
        self.overlays = overlays.to_vec();
        self.scroll = scroll.to_vec();
        Ok(())
    }

    fn in_overlay(&self, col: u16, row: u16) -> bool {
        self.overlays.iter().any(|o| o.contains(col, row))
    }

    /// Shifts the quads and glyphs of smooth-scrolling pane rows by their sub-cell phase (the
    /// in-process GUI's `subcell_offset_px`); cells under an overlay stay put.
    pub fn apply_scroll(&self, surface: &mut GuiFrameSurface) {
        if self.scroll.is_empty() {
            return;
        }
        let (cw, ch) = (f32::from(surface.cell_width_px.max(1)), surface.cell_height_px.max(1));
        let offset = |col: u16, row: u16| -> f32 {
            if self.in_overlay(col, row) {
                return 0.0;
            }
            self.scroll.iter().find(|s| s.rect.contains(col, row)).map_or(0.0, |s| f32::from(s.phase_milli) * f32::from(ch) / 1000.0)
        };
        for q in &mut surface.quads {
            let (col, row) = ((q.x_px / cw).floor() as u16, (q.y_px / f32::from(ch)).floor() as u16);
            q.y_px += offset(col, row);
        }
        for g in &mut surface.glyphs {
            g.y_px += offset(g.col, g.row);
        }
    }

    pub fn len(&self) -> usize {
        self.placed.len()
    }

    pub fn is_empty(&self) -> bool {
        self.placed.is_empty()
    }

    /// Pushes one texture per placement at its cell rect scaled to `(cw, ch)` pixels per cell.
    /// The pixels are cloned per frame (the canvas API owns its textures); see the spike report.
    /// Pane pixels under an overlay rect are made transparent cell by cell (top-layer ids, the
    /// agents textures, are drawn inside an overlay and are never clipped).
    pub fn push_textures(&self, cw: u16, ch: u16, out: &mut Vec<GuiImageTexture>) {
        for p in &self.placed {
            let Some(px) = self.cache.get(&p.id) else { continue };
            let (col, row, cols, rows) = p.rect;
            let rgba_bytes = if is_top_layer(p.id) { px.rgba.clone() } else { clip_under(px, p.rect, &self.overlays) };
            if rgba_bytes.as_chunks::<4>().0.iter().all(|c| c[3] == 0) && !px.rgba.as_chunks::<4>().0.iter().all(|c| c[3] == 0) {
                continue; // wholly under overlays
            }
            out.push(GuiImageTexture {
                id: p.id,
                x_px: u32::from(col) * u32::from(cw),
                y_px: u32::from(row) * u32::from(ch),
                width_px: u32::from(cols) * u32::from(cw),
                height_px: u32::from(rows) * u32::from(ch),
                pixel_width: px.w,
                pixel_height: px.h,
                rgba_bytes,
            });
        }
    }
}

/// `px` (placed over the cell rect `rect`) with the pixels under every overlay cell made fully
/// transparent (the canvases copy only pixels with alpha > 0).
fn clip_under(px: &Pixels, rect: (u16, u16, u16, u16), overlays: &[CellRect]) -> Vec<u8> {
    let mut out = px.rgba.clone();
    let (col, row, cols, rows) = rect;
    let (w, h) = (u32::from(px.w), u32::from(px.h));
    let (cols32, rows32) = (u32::from(cols.max(1)), u32::from(rows.max(1)));
    for o in overlays {
        let (c0, c1) = (o.col.max(col), (u32::from(o.col) + u32::from(o.cols)).min(u32::from(col) + u32::from(cols)));
        let (r0, r1) = (o.row.max(row), (u32::from(o.row) + u32::from(o.rows)).min(u32::from(row) + u32::from(rows)));
        if u32::from(c0) >= c1 || u32::from(r0) >= r1 {
            continue;
        }
        let x0 = u32::from(c0 - col) * w / cols32;
        let x1 = ((c1 - u32::from(col)) * w).div_ceil(cols32).min(w);
        let y0 = u32::from(r0 - row) * h / rows32;
        let y1 = ((r1 - u32::from(row)) * h).div_ceil(rows32).min(h);
        for y in y0..y1 {
            for x in x0..x1 {
                out[((y * w + x) * 4 + 3) as usize] = 0;
            }
        }
    }
    out
}

/// Converts a decoded composed grid into quads and glyph runs at `(cw, ch)` pixels per cell. The
/// cell -> primitive rule is the in-process GUI's (`render_workspace_with_cell_size`): one bg quad
/// per cell (fg/bg swapped under reverse), a 1 px underline quad, one glyph run per non-blank cell.
/// The tail of a wide glyph keeps its own background (the TUI blit skips it; a GUI must not).
pub fn grid_to_surface(snap: &GridSnapshot, cw: u16, ch: u16, font_pt: u16, defaults: GuiDefaults, surface: &mut GuiFrameSurface) {
    let (cw, ch) = (cw.max(4), ch.max(8));
    let area = Rect::new(0, 0, snap.cols, snap.rows);
    let mut buf = Buffer::empty(area);
    paint(&mut buf, area, snap);
    surface.viewport_cells = area;
    surface.cell_width_px = cw;
    surface.cell_height_px = ch;
    surface.font_size_pt = font_pt;
    surface.quads.clear();
    surface.glyphs.clear();
    surface.images.clear();
    let (w_f, h_f) = (f32::from(cw), f32::from(ch));
    for (y, row) in snap.grid_rows.iter().enumerate().take(usize::from(snap.rows)) {
        let mut prev_bg = defaults.bg;
        for (x, sc) in row.cells.iter().enumerate().take(usize::from(snap.cols)) {
            let (xu, yu) = (x as u16, y as u16);
            let (x_px, y_px) = (f32::from(xu) * w_f, f32::from(yu) * h_f);
            if sc.width == 0 {
                surface.quads.push(GuiQuadPrimitive { x_px, y_px, width_px: w_f, height_px: h_f, rgba: prev_bg });
                continue;
            }
            let cell = &buf[(xu, yu)];
            let mut fg = ratatui_color_to_rgba(cell.fg, defaults.fg);
            let mut bg = ratatui_color_to_rgba(cell.bg, defaults.bg);
            if cell.modifier.contains(Modifier::REVERSED) {
                std::mem::swap(&mut fg, &mut bg);
            }
            if cell.modifier.contains(Modifier::DIM) {
                fg = crate::ui::focus_dim::dim_fg_rgba(fg, bg);
            }
            prev_bg = bg;
            surface.quads.push(GuiQuadPrimitive { x_px, y_px, width_px: w_f, height_px: h_f, rgba: bg });
            let underlined = cell.modifier.contains(Modifier::UNDERLINED);
            if underlined {
                // Underline colour/style (curly, double) are dropped, as in the in-process GUI.
                surface.quads.push(GuiQuadPrimitive { x_px, y_px: y_px + h_f - 2.0, width_px: w_f, height_px: 1.0, rgba: fg });
            }
            let sym = cell.symbol();
            if !sym.is_empty() && sym != " " {
                surface.glyphs.push(GuiGlyphRun {
                    row: yu,
                    col: xu,
                    x_px,
                    y_px,
                    cell_width_px: cw,
                    cell_height_px: ch,
                    font_size_pt: font_pt,
                    text: sym.to_string(),
                    fg_rgba: fg,
                    bold: cell.modifier.contains(Modifier::BOLD),
                    italic: cell.modifier.contains(Modifier::ITALIC),
                    underlined,
                });
            }
        }
    }
}

/// One GUI frame from the thin-client state: composed cells, then surfaces as textures on top.
/// `false` (surface untouched) before the first host frame.
pub fn prepare_frame(screen: &mut Screen, surfaces: &GuiSurfaces, cw: u16, ch: u16, font_pt: u16, defaults: GuiDefaults, surface: &mut GuiFrameSurface) -> bool {
    let Some(snap) = screen.snapshot() else { return false };
    grid_to_surface(snap, cw, ch, font_pt, defaults, surface);
    surfaces.push_textures(surface.cell_width_px, surface.cell_height_px, &mut surface.images);
    surfaces.apply_scroll(surface);
    true
}

/// Most bottom rows a notice may cover (as in the terminal client).
const MAX_NOTICE_LINES: usize = 4;

/// Draws `text` as reversed lines on the bottom rows of an already prepared frame (host
/// restarting, transient messages), like the terminal client's notice line. Glyphs under it are
/// dropped and pixel surfaces are hidden while it shows (the terminal client's rule).
pub fn overlay_notice(surface: &mut GuiFrameSurface, text: &str, defaults: GuiDefaults) {
    let (cols, rows) = (surface.viewport_cells.width, surface.viewport_cells.height);
    if cols == 0 || rows == 0 {
        return;
    }
    let lines = super::blit::wrap_notice(text, usize::from(cols).saturating_sub(2), MAX_NOTICE_LINES.min(usize::from(rows)));
    let top = rows - u16::try_from(lines.len()).unwrap_or(1).min(rows);
    let (cw, ch) = (surface.cell_width_px, surface.cell_height_px);
    let (w_f, h_f) = (f32::from(cw), f32::from(ch));
    surface.glyphs.retain(|g| g.row < top);
    surface.images.clear();
    for (i, line) in lines.iter().enumerate() {
        let row = top + u16::try_from(i).unwrap_or(0);
        let y_px = f32::from(row) * h_f;
        surface.quads.push(GuiQuadPrimitive { x_px: 0.0, y_px, width_px: f32::from(cols) * w_f, height_px: h_f, rgba: defaults.fg });
        for (x, c) in format!(" {line}").chars().enumerate().take(usize::from(cols)) {
            if c == ' ' {
                continue;
            }
            let col = x as u16;
            surface.glyphs.push(GuiGlyphRun {
                row,
                col,
                x_px: f32::from(col) * w_f,
                y_px,
                cell_width_px: cw,
                cell_height_px: ch,
                font_size_pt: surface.font_size_pt,
                text: c.to_string(),
                fg_rgba: defaults.bg,
                bold: false,
                italic: false,
                underlined: false,
            });
        }
    }
}

#[cfg(test)]
#[path = "gui_paint_tests.rs"]
mod tests;
