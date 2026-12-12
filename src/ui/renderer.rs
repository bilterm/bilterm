//! Abstract UI & Window Layer Renderer Seam (`ARCH-03`).
//!
//! Decouples Bilterm's window manager (`WindowManager`, `SplitTree`, `ZStack`, `QuickTerminal`)
//! and virtual terminal core (`libghostty-vt` / `VtParser` -> [`GridSnapshot`]) from the concrete
//! GUI/TUI toolkit so the same state can drive:
//! - **Ratatui + Crossterm** (in-terminal TUI mode)
//! - **Native OS GUI (`bilterm --gui`)** (`src/ui/gui_window.rs` + `src/ui/bitmap_font.rs`)
//! - **GPUI / `winit` + `egui`** (immediate-mode or retained native desktop GUI)

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier};
use ratatui::widgets::Widget;

use crate::pane::PaneId;
use crate::ui::WorkspaceWidget;
use crate::vt::TerminalGraphicPlacement;
use crate::vt::snapshot::GridSnapshot;
use crate::wm::{WindowManager, WorkspaceLayoutMode};

/// Point-in-time frame snapshot of a single [`CompositePane`](crate::pane::CompositePane) for GPU/GUI renderers (`GPUI` / `egui`).
#[derive(Clone, Debug)]
pub struct PaneFrameSnapshot {
    pub id: PaneId,
    pub title: String,
    pub outer_rect: Rect,
    pub canvas_rect: Rect,
    pub prompt_rect: Option<Rect>,
    pub status_bar_rect: Rect,
    pub active: bool,
    pub z_rank: Option<(usize, usize)>,
    pub font_family: String,
    pub font_size_pt: u16,
    pub font_scale_pct: u16,
    pub subcell_scroll_offset_px: f32,
    pub grid: GridSnapshot,
    pub graphics: Vec<TerminalGraphicPlacement>,
}

/// Complete point-in-time workspace frame snapshot consumed by external UI layers (`GPUI`, `egui`, or headless tests).
#[derive(Clone, Debug)]
pub struct WorkspaceFrameSnapshot {
    pub viewport: Rect,
    pub layout_mode: WorkspaceLayoutMode,
    pub panes: Vec<PaneFrameSnapshot>,
    pub quick_terminal: Option<PaneFrameSnapshot>,
    pub drawer_rect: Option<Rect>,
    pub help_visible: bool,
}

impl WorkspaceFrameSnapshot {
    /// Captures a complete point-in-time [`WorkspaceFrameSnapshot`] from `wm` at `viewport`.
    pub fn capture(wm: &WindowManager, viewport: Rect) -> Self {
        let shell = wm.shell_layout(viewport);
        let workspace_area = shell.workspace;
        let framed = wm.is_framed();

        let rects = wm.compute_workspace_rects(workspace_area);
        let top_id = wm.z_stack().top();
        let qt_visible = wm.is_quick_terminal_visible();

        let mut panes = Vec::with_capacity(rects.len());
        for (id, outer) in rects {
            let Some(pane) = wm.pane(id) else {
                continue;
            };
            let active = !qt_visible && top_id == Some(id);
            let inner = if framed { crate::wm::inset_window_frame(outer) } else { outer };
            let canvas_rect = pane.canvas_rect(inner);
            let prompt_rect = pane.is_prompt_visible().then(|| pane.prompt_rect(inner));
            let status_bar_rect = pane.status_bar_rect(inner);
            panes.push(PaneFrameSnapshot {
                id,
                title: pane.title().to_string(),
                outer_rect: outer,
                canvas_rect,
                prompt_rect,
                status_bar_rect,
                active,
                z_rank: wm.z_stack().rank_of(id),
                font_family: pane.font_options().family.display_name().to_string(),
                font_size_pt: pane.font_options().effective_size_pt(wm.config()),
                font_scale_pct: pane.font_options().effective_scale_pct(wm.config()),
                subcell_scroll_offset_px: pane.scroll_state().subcell_offset_px(16),
                grid: pane.vt().snapshot(),
                graphics: pane.vt().graphic_placements().to_vec(),
            });
        }

        let quick_terminal = if qt_visible {
            let qt_outer = wm.quick_terminal().overlay_rect(workspace_area);
            let qt_pane = &wm.quick_terminal().pane;
            Some(PaneFrameSnapshot {
                id: qt_pane.id(),
                title: qt_pane.title().to_string(),
                outer_rect: qt_outer,
                canvas_rect: qt_pane.canvas_rect(qt_outer),
                prompt_rect: qt_pane
                    .is_prompt_visible()
                    .then(|| qt_pane.prompt_rect(qt_outer)),
                status_bar_rect: qt_pane.status_bar_rect(qt_outer),
                active: true,
                z_rank: None,
                font_family: qt_pane.font_options().family.display_name().to_string(),
                font_size_pt: qt_pane.font_options().effective_size_pt(wm.config()),
                font_scale_pct: qt_pane.font_options().effective_scale_pct(wm.config()),
                subcell_scroll_offset_px: qt_pane.scroll_state().subcell_offset_px(16),
                grid: qt_pane.vt().snapshot(),
                graphics: qt_pane.vt().graphic_placements().to_vec(),
            })
        } else {
            None
        };

        Self {
            viewport,
            layout_mode: wm.layout_mode(),
            panes,
            quick_terminal,
            drawer_rect: wm.drawer_rect(workspace_area),
            help_visible: wm.is_help_visible(),
        }
    }
}

/// Trait implemented by any UI/Window rendering backend (`Ratatui`, `GPUI`, `winit + egui`).
pub trait WorkspaceFrameRenderer {
    type Surface;

    /// Renders the current state of `wm` onto `surface` within `viewport`.
    fn render_workspace(&mut self, wm: &WindowManager, viewport: Rect, surface: &mut Self::Surface);
}

/// Default immediate-mode TUI renderer backed by `ratatui::buffer::Buffer`.
#[derive(Debug, Default)]
pub struct RatatuiWorkspaceRenderer;

impl WorkspaceFrameRenderer for RatatuiWorkspaceRenderer {
    type Surface = Buffer;

    fn render_workspace(&mut self, wm: &WindowManager, viewport: Rect, surface: &mut Self::Surface) {
        WorkspaceWidget::new(wm).render(viewport, surface);
    }
}

/// GPU/GUI quad primitive (cell backgrounds, drop shadows, cursor carets, underlines) for `GPUI` / `winit + egui` (`GPU-01`).
#[derive(Clone, Debug, PartialEq)]
pub struct GuiQuadPrimitive {
    pub x_px: f32,
    pub y_px: f32,
    pub width_px: f32,
    pub height_px: f32,
    pub rgba: [u8; 4],
}

/// Positioned glyph run for GPU text shaping (`GPUI` `ShapedLine` / `egui` `Galley`, `GPU-01`).
#[derive(Clone, Debug, PartialEq)]
pub struct GuiGlyphRun {
    pub row: u16,
    pub col: u16,
    pub x_px: f32,
    pub y_px: f32,
    pub cell_width_px: u16,
    pub cell_height_px: u16,
    pub font_size_pt: u16,
    pub text: String,
    pub fg_rgba: [u8; 4],
    pub bold: bool,
    pub italic: bool,
    pub underlined: bool,
}

/// Full-resolution RGBA image texture quad for Kitty Graphics (`APC G`) and DEC Sixel (`DCS q`) (`GPU-01`, `GFX-01`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuiImageTexture {
    pub id: u32,
    pub x_px: u32,
    pub y_px: u32,
    pub width_px: u32,
    pub height_px: u32,
    pub pixel_width: u16,
    pub pixel_height: u16,
    pub rgba_bytes: Vec<u8>,
}

/// Hardware-accelerated GUI/GPU scene surface consumed by `GPUI` or `winit + egui` (`GPU-01`, `FONT-01`).
#[derive(Clone, Debug, Default)]
pub struct GuiFrameSurface {
    pub viewport_cells: Rect,
    pub cell_width_px: u16,
    pub cell_height_px: u16,
    pub font_size_pt: u16,
    pub font_scale_pct: u16,
    pub crt_scanlines: bool,
    pub quads: Vec<GuiQuadPrimitive>,
    pub glyphs: Vec<GuiGlyphRun>,
    pub images: Vec<GuiImageTexture>,
}

impl GuiFrameSurface {
    pub fn new(cell_width_px: u16, cell_height_px: u16) -> Self {
        Self {
            viewport_cells: Rect::default(),
            cell_width_px: cell_width_px.max(4),
            cell_height_px: cell_height_px.max(8),
            font_size_pt: 14,
            font_scale_pct: 100,
            crt_scanlines: false,
            quads: Vec::new(),
            glyphs: Vec::new(),
            images: Vec::new(),
        }
    }

    pub fn pixel_dimensions(&self) -> (u32, u32) {
        (
            u32::from(self.viewport_cells.width) * u32::from(self.cell_width_px.max(1)),
            u32::from(self.viewport_cells.height) * u32::from(self.cell_height_px.max(1)),
        )
    }

    /// Software-rasterizes all GPU quads, glyph bitmaps, and Kitty/Sixel RGBA image textures into a
    /// contiguous `width * height * 4` RGBA pixel framebuffer for deterministic verification and screenshots (`GPU-01`).
    pub fn rasterize_rgba(&self) -> (u32, u32, Vec<u8>) {
        let (w_px, h_px) = self.pixel_dimensions();
        if w_px == 0 || h_px == 0 {
            return (0, 0, Vec::new());
        }
        let mut fb = vec![0u8; (w_px * h_px * 4) as usize];

        // Pass 1: Background & decoration quads
        for q in &self.quads {
            let x0 = (q.x_px.max(0.0) as u32).min(w_px);
            let y0 = (q.y_px.max(0.0) as u32).min(h_px);
            let x1 = ((q.x_px + q.width_px).max(0.0) as u32).min(w_px);
            let y1 = ((q.y_px + q.height_px).max(0.0) as u32).min(h_px);
            for py in y0..y1 {
                for px in x0..x1 {
                    let idx = ((py * w_px + px) * 4) as usize;
                    fb[idx..idx + 4].copy_from_slice(&q.rgba);
                }
            }
        }

        // Pass 2: Full-resolution Kitty/Sixel RGBA image textures
        for img in &self.images {
            let src_w = u32::from(img.pixel_width.max(1));
            let src_h = u32::from(img.pixel_height.max(1));
            let dst_w = img.width_px.max(1);
            let dst_h = img.height_px.max(1);
            for dy in 0..dst_h {
                let py = img.y_px + dy;
                if py >= h_px {
                    break;
                }
                let sy = ((dy * src_h) / dst_h).min(src_h - 1);
                for dx in 0..dst_w {
                    let px = img.x_px + dx;
                    if px >= w_px {
                        break;
                    }
                    let sx = ((dx * src_w) / dst_w).min(src_w - 1);
                    let s_off = ((sy * src_w + sx) * 4) as usize;
                    if s_off + 3 < img.rgba_bytes.len() && img.rgba_bytes[s_off + 3] > 0 {
                        let d_off = ((py * w_px + px) * 4) as usize;
                        fb[d_off..d_off + 4].copy_from_slice(&img.rgba_bytes[s_off..s_off + 4]);
                    }
                }
            }
        }

        // Pass 3: Foreground glyph strokes (IBM VGA / CP437 5x7 font + exact box-drawing/block rasterizer)
        let cw = u32::from(self.cell_width_px.max(4));
        let ch = u32::from(self.cell_height_px.max(8));
        for g in &self.glyphs {
            if g.text.trim().is_empty() {
                continue;
            }
            let x0 = (g.x_px.max(0.0) as u32).min(w_px);
            let y0 = (g.y_px.max(0.0) as u32).min(h_px);
            let g_cw = u32::from(g.cell_width_px.max(4)).max(cw.min(4));
            let g_ch = u32::from(g.cell_height_px.max(8)).max(ch.min(8));
            let glyph = g.text.chars().next().unwrap_or(' ');
            crate::ui::bitmap_font::rasterize_glyph_cell(
                &mut fb, w_px, h_px, x0, y0, g_cw, g_ch, glyph, g.fg_rgba, g.bold,
            );
        }

        // Pass 4: Optional CRT phosphor scanline attenuation on odd pixel rows (v0.6.0)
        if self.crt_scanlines {
            for py in (1..h_px).step_by(2) {
                for px in 0..w_px {
                    let idx = ((py * w_px + px) * 4) as usize;
                    fb[idx] = ((u16::from(fb[idx]) * 3) / 4) as u8;
                    fb[idx + 1] = ((u16::from(fb[idx + 1]) * 3) / 4) as u8;
                    fb[idx + 2] = ((u16::from(fb[idx + 2]) * 3) / 4) as u8;
                }
            }
        }

        (w_px, h_px, fb)
    }

    /// Exports the rasterized GPU framebuffer as a binary Netpbm `P6` `.ppm` image (`GPU-01`).
    pub fn export_ppm(&self) -> Vec<u8> {
        let (w, h, rgba) = self.rasterize_rgba();
        let header = format!("P6\n{w} {h}\n255\n");
        let mut out = Vec::with_capacity(header.len() + (w * h * 3) as usize);
        out.extend_from_slice(header.as_bytes());
        for px in rgba.as_chunks::<4>().0 {
            out.push(px[0]);
            out.push(px[1]);
            out.push(px[2]);
        }
        out
    }

    /// Exports the rendered workspace as a crisp vector SVG document with monospace typography,
    /// full 24-bit cell backgrounds, underlines, and optional CRT scanlines.
    pub fn export_svg(&self, title: &str) -> String {
        use std::fmt::Write;
        let ch = f32::from(self.cell_height_px.max(16));
        let (w_px, h_px) = self.pixel_dimensions();
        let bezel_pad = 16u32;
        let header_h = 34u32;
        let total_w = w_px + bezel_pad * 2;
        let total_h = h_px + bezel_pad * 2 + header_h;

        let mut svg = String::with_capacity(128 * 1024);
        let _ = writeln!(
            svg,
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="{total_w}" height="{total_h}" viewBox="0 0 {total_w} {total_h}">"##
        );
        let _ = writeln!(
            svg,
            r##"  <rect x="0" y="0" width="{total_w}" height="{total_h}" rx="10" fill="#090c14" stroke="#2a3550" stroke-width="2"/>"##
        );
        // Retro CRT / Borland window header bar
        let _ = writeln!(
            svg,
            r##"  <circle cx="28" cy="24" r="6" fill="#ff5f56"/><circle cx="48" cy="24" r="6" fill="#ffbd2e"/><circle cx="68" cy="24" r="6" fill="#27c93f"/>"##
        );
        let esc_title = xml_escape(title);
        let _ = writeln!(
            svg,
            r##"  <text x="{}" y="29" text-anchor="middle" font-family="'DejaVu Sans Mono','Liberation Mono',monospace" font-size="13" font-weight="bold" fill="#8be9fd">{esc_title}</text>"##,
            total_w / 2
        );
        let ox = bezel_pad as f32;
        let oy = (bezel_pad + header_h) as f32;

        // Pass 1: Background & underline quads
        for q in &self.quads {
            let [r, g, b, _] = q.rgba;
            let _ = writeln!(
                svg,
                r#"  <rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" fill="rgb({r},{g},{b})" shape-rendering="crispEdges"/>"#,
                ox + q.x_px,
                oy + q.y_px,
                q.width_px + 0.4,
                q.height_px + 0.4
            );
        }

        // Pass 2: Glyph runs
        let font_size = if self.font_size_pt > 0 {
            f32::from(self.font_size_pt).max((ch * 0.78).round())
        } else {
            (ch * 0.78).round()
        };
        let baseline_offset = (ch * 0.78).round();
        for g in &self.glyphs {
            let [r, gr, b, _] = g.fg_rgba;
            let weight = if g.bold { "bold" } else { "normal" };
            let style = if g.italic { "italic" } else { "normal" };
            let g_font_size = if g.font_size_pt > 0 {
                f32::from(g.font_size_pt)
            } else {
                font_size
            };
            let g_baseline = if g.cell_height_px > 0 {
                (f32::from(g.cell_height_px) * 0.78).round()
            } else {
                baseline_offset
            };
            let escaped = xml_escape(&g.text);
            let _ = writeln!(
                svg,
                r#"  <text x="{:.1}" y="{:.1}" font-family="'DejaVu Sans Mono','Droid Sans Mono for Powerline',monospace" font-size="{g_font_size}" font-weight="{weight}" font-style="{style}" fill="rgb({r},{gr},{b})">{escaped}</text>"#,
                ox + g.x_px + 0.5,
                oy + g.y_px + g_baseline
            );
        }

        // Pass 3: Optional CRT scanline overlay
        if self.crt_scanlines {
            for py in (1..h_px).step_by(2) {
                let _ = writeln!(
                    svg,
                    r#"  <rect x="{ox:.1}" y="{:.1}" width="{w_px}" height="1" fill="rgba(0,0,0,0.24)" shape-rendering="crispEdges"/>"#,
                    oy + py as f32
                );
            }
        }

        let _ = writeln!(svg, "</svg>");
        svg
    }
}

fn xml_escape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for c in raw.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

/// Native GPU/GUI workspace renderer (`GPUI` / `winit + egui` backend) implementing [`WorkspaceFrameRenderer`] (`GPU-01`).
#[derive(Clone, Debug)]
pub struct GuiWorkspaceRenderer {
    pub cell_width_px: u16,
    pub cell_height_px: u16,
}

impl Default for GuiWorkspaceRenderer {
    fn default() -> Self {
        Self {
            cell_width_px: 8,
            cell_height_px: 16,
        }
    }
}

impl GuiWorkspaceRenderer {
    pub fn new(cell_width_px: u16, cell_height_px: u16) -> Self {
        Self {
            cell_width_px: cell_width_px.max(4),
            cell_height_px: cell_height_px.max(8),
        }
    }

    /// Computes the effective scaled `(cell_width_px, cell_height_px)` for `wm`'s current `font_scale_pct` (`FONT-01`).
    pub fn scaled_cell_dimensions(&self, wm: &WindowManager) -> (u16, u16) {
        let scale = u32::from(wm.config().font_scale_pct.clamp(50, 300));
        let base_w = u32::from(self.cell_width_px.max(4));
        let base_h = u32::from(self.cell_height_px.max(8));
        let eff_cw = ((base_w * scale + 50) / 100).clamp(4, 64) as u16;
        let eff_ch = ((base_h * scale + 50) / 100).clamp(8, 128) as u16;
        (eff_cw, eff_ch)
    }

    /// Computes the character-cell viewport `Rect(0, 0, cols, rows)` that fits inside a pixel window
    /// of `(width_px, height_px)` at the current `font_scale_pct` (`FONT-01`).
    pub fn viewport_for_pixel_window(
        &self,
        wm: &WindowManager,
        width_px: u32,
        height_px: u32,
    ) -> Rect {
        let (eff_cw, eff_ch) = self.scaled_cell_dimensions(wm);
        let cols = (width_px / u32::from(eff_cw.max(1))).clamp(20, 500) as u16;
        let rows = (height_px / u32::from(eff_ch.max(1))).clamp(6, 200) as u16;
        Rect::new(0, 0, cols, rows)
    }

    /// Recalculates the character-cell viewport for `(width_px, height_px)` at the current `font_scale_pct`
    /// and resizes all workspace panes accordingly (`FONT-01`).
    pub fn resize_workspace_for_pixel_window(
        &mut self,
        wm: &mut WindowManager,
        width_px: u32,
        height_px: u32,
    ) -> crate::error::Result<Rect> {
        let vp = self.viewport_for_pixel_window(wm, width_px, height_px);
        wm.set_viewport_scale_pct(wm.config().font_scale_pct);
        wm.set_gui_surface(true);
        wm.resize_all(vp)?;
        Ok(vp)
    }

    /// Renders `wm` onto `surface` using exact pre-measured TrueType cell pixel dimensions `(eff_cw, eff_ch)`.
    pub fn render_workspace_with_cell_size(
        &mut self,
        wm: &WindowManager,
        viewport: Rect,
        eff_cw: u16,
        eff_ch: u16,
        surface: &mut GuiFrameSurface,
    ) {
        let eff_cw = eff_cw.max(4);
        let eff_ch = eff_ch.max(8);
        let vp_scale = wm.viewport_scale_pct().clamp(50, 300);
        let base_pt = wm.config().font_size_pt.clamp(6, 72);
        surface.viewport_cells = viewport;
        surface.cell_width_px = eff_cw;
        surface.cell_height_px = eff_ch;
        surface.font_size_pt = ((u32::from(base_pt) * u32::from(vp_scale) + 50) / 100).clamp(6, 72) as u16;
        surface.font_scale_pct = wm.config().font_scale_pct;
        surface.crt_scanlines = wm.config().crt_scanlines;
        surface.quads.clear();
        surface.glyphs.clear();
        surface.images.clear();

        let mut cell_buf = Buffer::empty(viewport);
        WorkspaceWidget::new(wm).render(viewport, &mut cell_buf);

        let cw = f32::from(eff_cw);
        let ch = f32::from(eff_ch);
        let palette = wm.config().palette();
        let default_bg = ratatui_color_to_rgba(palette.window_frame_bg, [0, 0, 0x84, 255]);
        let default_fg = ratatui_color_to_rgba(palette.title_fg, [255, 255, 255, 255]);

        let shell = wm.shell_layout(viewport);
        let ws_area = shell.workspace;
        let pane_rects = wm.compute_workspace_rects(ws_area);
        let vp_scale = wm.viewport_scale_pct();
        let framed = wm.is_framed();
        // Panel scales first: a scaled panel owns the real cells under the pixels it paints (its rect
        // lives in a virtual grid), and its unscaled copy is not rendered into the cell buffer.
        let drawer_scale = wm.scale_pct(crate::ui::typography::PanelTarget::Drawer);
        let mcp_scale = wm.scale_pct(crate::ui::typography::PanelTarget::Mcp);
        let agents_scale = wm.scale_pct(crate::ui::typography::PanelTarget::Agents);
        let real_rect = |target: crate::ui::typography::PanelTarget, scale: u16, at: &dyn Fn(Rect) -> Option<Rect>| {
            if scale == 100 {
                at(ws_area)
            } else {
                let vws = wm.panel_virtual_area(ws_area, target);
                at(vws).map(|vr| crate::ui::typography::scaled_panel_real_rect(ws_area, vr, scale))
            }
        };
        let drawer_rect = real_rect(crate::ui::typography::PanelTarget::Drawer, drawer_scale, &|a| wm.drawer_rect(a));
        let mcp_rect = real_rect(crate::ui::typography::PanelTarget::Mcp, mcp_scale, &|a| wm.mcp_console().panel_rect(a));
        let modal_rect = wm.active_modal_rect(ws_area);
        let dropdown_rect = wm
            .menubar_state()
            .map(|(cat, _)| crate::ui::modals::menubar_dropdown_rect(cat, ws_area));
        let qt_rect = wm
            .is_quick_terminal_visible()
            .then(|| wm.quick_terminal().overlay_rect(ws_area));
        // The traffic window floats above panes: a pane drawn at its own font scale must not paint
        // over its cells (they would show through as a frameless, see-through window).
        let agents_overlay_rect = real_rect(crate::ui::typography::PanelTarget::Agents, agents_scale, &|a| wm.agents_window_rect(a));
        // The AGENTS list floats above the traffic window; same masking rules (51-06).
        let list_scale = wm.scale_pct(crate::ui::typography::PanelTarget::AgentsList);
        let list_overlay_rect = real_rect(crate::ui::typography::PanelTarget::AgentsList, list_scale, &|a| wm.agents_list_rect(a));
        let clip_scale = wm.scale_pct(crate::ui::typography::PanelTarget::Clipboard);
        let clip_overlay_rect = real_rect(crate::ui::typography::PanelTarget::Clipboard, clip_scale, &|a| wm.clipboard_window_rect(a));
        let traffic_scale = wm.scale_pct(crate::ui::typography::PanelTarget::Traffic);
        let traffic_overlay_rect = real_rect(crate::ui::typography::PanelTarget::Traffic, traffic_scale, &|a| wm.traffic_monitor_rect(a));
        let group_overlay_rect = wm.group_view_rect(ws_area);
        let fonts_overlay_rect = wm.fonts_window_rect(ws_area);
        let cmd_overlay_rect = wm.command_window_rect(ws_area);
        let daemon_overlay_rect = wm.daemon_window_rect(ws_area);
        let script_overlay_rect = wm.script_studio_rect(ws_area);
        let drawer_preview_overlay_rect = wm.drawer_preview_rect(ws_area);

        // GUI-only textures (agents graph, Navigator icons): they clear the cells they cover, so they
        // run before cells become quads and glyphs.
        let gui_tick = wm.drawer().spinner_tick() as u64;
        crate::ui::agents_gui::push_agents_gui_textures(wm, ws_area, viewport, eff_cw, eff_ch, &mut cell_buf, surface, gui_tick);

        let is_overlay_cell = |abs_c: u16, abs_r: u16| -> bool {
            !crate::wm::rect_contains(ws_area, abs_c, abs_r)
                || drawer_rect.is_some_and(|r| crate::wm::rect_contains(r, abs_c, abs_r))
                || drawer_preview_overlay_rect.is_some_and(|r| crate::wm::rect_contains(r, abs_c, abs_r))
                || mcp_rect.is_some_and(|r| crate::wm::rect_contains(r, abs_c, abs_r))
                || modal_rect.is_some_and(|r| crate::wm::rect_contains(r, abs_c, abs_r))
                || dropdown_rect.is_some_and(|r| crate::wm::rect_contains(r, abs_c, abs_r))
                || qt_rect.is_some_and(|r| crate::wm::rect_contains(r, abs_c, abs_r))
                || agents_overlay_rect.is_some_and(|r| crate::wm::rect_contains(r, abs_c, abs_r))
                || list_overlay_rect.is_some_and(|r| crate::wm::rect_contains(r, abs_c, abs_r))
                || clip_overlay_rect.is_some_and(|r| crate::wm::rect_contains(r, abs_c, abs_r))
                || traffic_overlay_rect.is_some_and(|r| crate::wm::rect_contains(r, abs_c, abs_r))
                || group_overlay_rect.is_some_and(|r| crate::wm::rect_contains(r, abs_c, abs_r))
                || fonts_overlay_rect.is_some_and(|r| crate::wm::rect_contains(r, abs_c, abs_r))
                || cmd_overlay_rect.is_some_and(|r| crate::wm::rect_contains(r, abs_c, abs_r))
                || daemon_overlay_rect.is_some_and(|r| crate::wm::rect_contains(r, abs_c, abs_r))
                || script_overlay_rect.is_some_and(|r| crate::wm::rect_contains(r, abs_c, abs_r))
        };

        let cell_in_scaled_pane = |abs_c: u16, abs_r: u16| -> bool {
            if is_overlay_cell(abs_c, abs_r) {
                return false;
            }
            for &(id, outer) in pane_rects.iter().rev() {
                if crate::wm::rect_contains(outer, abs_c, abs_r) {
                    let inner = if framed {
                        crate::wm::inset_window_frame(outer)
                    } else {
                        outer
                    };
                    return crate::wm::rect_contains(inner, abs_c, abs_r)
                        && wm.pane_effective_scale_pct(id) != vp_scale;
                }
            }
            false
        };

        // Drawer / :mcp panels drawn at their own font scale (46-04d); identity (never true) at 100%.
        let agents_rect = (agents_scale != 100).then_some(agents_overlay_rect).flatten();
        let list_rect = (list_scale != 100).then_some(list_overlay_rect).flatten();
        let clip_rect = (clip_scale != 100).then_some(clip_overlay_rect).flatten();
        let traffic_rect = (traffic_scale != 100).then_some(traffic_overlay_rect).flatten();
        let cell_in_scaled_panel = |abs_c: u16, abs_r: u16| -> bool {
            (drawer_scale != 100 && drawer_rect.is_some_and(|r| crate::wm::rect_contains(r, abs_c, abs_r))
                || mcp_scale != 100 && mcp_rect.is_some_and(|r| crate::wm::rect_contains(r, abs_c, abs_r))
                || agents_rect.is_some_and(|r| crate::wm::rect_contains(r, abs_c, abs_r))
                || list_rect.is_some_and(|r| crate::wm::rect_contains(r, abs_c, abs_r))
                || clip_rect.is_some_and(|r| crate::wm::rect_contains(r, abs_c, abs_r))
                || traffic_rect.is_some_and(|r| crate::wm::rect_contains(r, abs_c, abs_r)))
                && !(modal_rect.is_some_and(|r| crate::wm::rect_contains(r, abs_c, abs_r))
                    || dropdown_rect.is_some_and(|r| crate::wm::rect_contains(r, abs_c, abs_r))
                    || qt_rect.is_some_and(|r| crate::wm::rect_contains(r, abs_c, abs_r)))
        };

        let mut push_cell = |cell: &ratatui::buffer::Cell, r: u16, c: u16, x_px: f32, y_px: f32, w_f: f32, h_f: f32, cw_u: u16, ch_u: u16, pt: u16| {
            let mut fg = ratatui_color_to_rgba(cell.fg, default_fg);
            let mut bg = ratatui_color_to_rgba(cell.bg, default_bg);
            if cell.modifier.contains(Modifier::REVERSED) {
                std::mem::swap(&mut fg, &mut bg);
            }
            surface.quads.push(GuiQuadPrimitive { x_px, y_px, width_px: w_f, height_px: h_f, rgba: bg });
            let underlined = cell.modifier.contains(Modifier::UNDERLINED);
            if underlined {
                surface.quads.push(GuiQuadPrimitive { x_px, y_px: y_px + h_f - 2.0, width_px: w_f, height_px: 1.0, rgba: fg });
            }
            let sym = cell.symbol();
            if !sym.is_empty() && sym != " " {
                surface.glyphs.push(GuiGlyphRun {
                    row: r, col: c, x_px, y_px, cell_width_px: cw_u, cell_height_px: ch_u, font_size_pt: pt,
                    text: sym.to_string(), fg_rgba: fg, bold: cell.modifier.contains(Modifier::BOLD),
                    italic: cell.modifier.contains(Modifier::ITALIC), underlined,
                });
            }
        };

        let subcell_y_offset = |abs_c: u16, abs_r: u16| -> f32 {
            if is_overlay_cell(abs_c, abs_r) {
                return 0.0;
            }
            for &(id, outer) in pane_rects.iter().rev() {
                if crate::wm::rect_contains(outer, abs_c, abs_r) {
                    let Some(pane) = wm.pane(id) else { return 0.0 };
                    let inner = if framed { crate::wm::inset_window_frame(outer) } else { outer };
                    let canvas = pane.canvas_rect(inner);
                    if !crate::wm::rect_contains(canvas, abs_c, abs_r) {
                        return 0.0;
                    }
                    if pane.is_prompt_visible() && crate::wm::rect_contains(pane.prompt_rect(inner), abs_c, abs_r) {
                        return 0.0;
                    }
                    return pane.scroll_state().subcell_offset_px(eff_ch);
                }
            }
            0.0
        };

        for r in 0..viewport.height {
            for c in 0..viewport.width {
                let (abs_c, abs_r) = (viewport.x + c, viewport.y + r);
                if cell_in_scaled_pane(abs_c, abs_r) || cell_in_scaled_panel(abs_c, abs_r) {
                    continue;
                }
                if let Some(cell) = cell_buf.cell((abs_c, abs_r)) {
                    let y_off = subcell_y_offset(abs_c, abs_r);
                    push_cell(cell, r, c, f32::from(c) * cw, f32::from(r) * ch + y_off, cw, ch, eff_cw, eff_ch, surface.font_size_pt);
                }
            }
        }

        let top_id = wm.z_stack().top();
        for (idx, &(id, outer)) in pane_rects.iter().enumerate() {
            let pane_scale = wm.pane_effective_scale_pct(id);
            if pane_scale == vp_scale {
                continue;
            }
            let Some(pane) = wm.pane(id) else { continue };
            let inner = if framed {
                crate::wm::inset_window_frame(outer)
            } else {
                outer
            };
            if inner.width == 0 || inner.height == 0 {
                continue;
            }
            let scaled_inner = wm.pane_scaled_inner_rect(id, inner);
            let local_inner = Rect::new(0, 0, scaled_inner.width.max(1), scaled_inner.height.max(1));
            let mut pane_buf = Buffer::empty(local_inner);
            let kbd_owner = if top_id == Some(id) { wm.keyboard_owner_shown() } else { crate::wm::keyboard_focus::KeyboardOwner::Pane };
            let is_active = top_id == Some(id) && kbd_owner.is_pane();
            let (pane_cfg, pane_pal) = wm.pane_chrome(id).resolve_config_and_palette(wm.config());
            crate::ui::CompositePaneWidget::with_config(pane, is_active, &pane_cfg)
                .with_palette(Some(pane_pal.clone()))
                .with_surface_badge(wm.is_gui_surface())
                .with_keyboard_owner(kbd_owner)
                .render(local_inner, &mut pane_buf);
            if wm.config().ui.dim_inactive_panes && pane_rects.len() > 1 && !is_active {
                crate::ui::focus_dim::dim_rect(&mut pane_buf, local_inner, wm.config().ui.dim_strength, pane_pal.window_frame_bg);
            }
            let pane_x0 = f32::from(inner.x.saturating_sub(viewport.x)) * cw;
            let pane_y0 = f32::from(inner.y.saturating_sub(viewport.y)) * ch;
            let pane_cw_f = (f32::from(inner.width) * cw) / f32::from(local_inner.width.max(1));
            let pane_ch_f = (f32::from(inner.height) * ch) / f32::from(local_inner.height.max(1));
            let (pane_cw_u16, pane_ch_u16) = (
                pane_cw_f.round().clamp(4.0, 64.0) as u16,
                pane_ch_f.round().clamp(8.0, 128.0) as u16,
            );
            let pane_pt = ((u32::from(wm.config().font_size_pt.clamp(6, 72)) * u32::from(pane_scale) + 50) / 100)
                .clamp(6, 72) as u16;
            for sr in 0..local_inner.height {
                for sc in 0..local_inner.width {
                    let (x_px, y_px) = (
                        pane_x0 + f32::from(sc) * pane_cw_f,
                        pane_y0 + f32::from(sr) * pane_ch_f,
                    );
                    let abs_c = viewport.x + ((x_px + pane_cw_f * 0.5) / cw) as u16;
                    let abs_r = viewport.y + ((y_px + pane_ch_f * 0.5) / ch) as u16;
                    if is_overlay_cell(abs_c, abs_r)
                        || pane_rects[idx + 1..]
                            .iter()
                            .any(|&(_, higher)| crate::wm::rect_contains(higher, abs_c, abs_r))
                    {
                        continue;
                    }
                    if let Some(cell) = pane_buf.cell((sc, sr)) {
                        push_cell(
                            cell,
                            sr,
                            sc,
                            x_px,
                            y_px,
                            pane_cw_f,
                            pane_ch_f,
                            pane_cw_u16,
                            pane_ch_u16,
                            pane_pt,
                        );
                    }
                }
            }
        }

        if drawer_scale != 100 || mcp_scale != 100 || agents_scale != 100 || list_scale != 100 || clip_scale != 100 || traffic_scale != 100 {
            let cfg = wm.config();
            let (pal, glyphs) = (cfg.palette(), cfg.glyph_set());
            let mut draw_panel = |scratch: &Buffer, vr: Rect, scale: u16| {
                let k = f32::from(scale) / 100.0;
                let (pcw, pch) = (cw * k, ch * k);
                let (pcw_u, pch_u) = (pcw.round().clamp(4.0, 128.0) as u16, pch.round().clamp(8.0, 256.0) as u16);
                let ppt = ((u32::from(surface.font_size_pt) * u32::from(scale) + 50) / 100).clamp(6, 72) as u16;
                for vr_row in vr.y..vr.y + vr.height {
                    for vr_col in vr.x..vr.x + vr.width {
                        let Some(cell) = scratch.cell((vr_col, vr_row)) else { continue };
                        let x_px = f32::from(ws_area.x.saturating_sub(viewport.x)) * cw + f32::from(vr_col - ws_area.x) * pcw;
                        let y_px = f32::from(ws_area.y.saturating_sub(viewport.y)) * ch + f32::from(vr_row - ws_area.y) * pch;
                        // Glyphs draw above every quad, so cells under a modal, menu or the quick terminal
                        // must not be pushed at all (they would show through as transparency).
                        let (abs_c, abs_r) = (
                            viewport.x + ((x_px + pcw * 0.5) / cw) as u16,
                            viewport.y + ((y_px + pch * 0.5) / ch) as u16,
                        );
                        if modal_rect.is_some_and(|r| crate::wm::rect_contains(r, abs_c, abs_r))
                            || dropdown_rect.is_some_and(|r| crate::wm::rect_contains(r, abs_c, abs_r))
                            || qt_rect.is_some_and(|r| crate::wm::rect_contains(r, abs_c, abs_r))
                        {
                            continue;
                        }
                        push_cell(cell, vr_row.saturating_sub(viewport.y), vr_col.saturating_sub(viewport.x), x_px, y_px, pcw, pch, pcw_u, pch_u, ppt);
                    }
                }
            };
            if drawer_scale != 100 {
                let vws = wm.panel_virtual_area(ws_area, crate::ui::typography::PanelTarget::Drawer);
                if let Some(vr) = wm.drawer_rect(vws) {
                    let mut scratch = Buffer::empty(vws);
                    crate::ui::render_workspace_drawer(wm, vws, cfg, &pal, &glyphs, &mut scratch);
                    crate::ui::agents_gui::push_scaled_navigator_icons(
                        wm, ws_area, vws, viewport, eff_cw, eff_ch, drawer_scale, &mut scratch, &mut surface.images, gui_tick,
                    );
                    draw_panel(&scratch, vr, drawer_scale);
                }
            }
            if mcp_scale != 100 {
                let vws = wm.panel_virtual_area(ws_area, crate::ui::typography::PanelTarget::Mcp);
                if let Some(vr) = wm.mcp_console().panel_rect(vws) {
                    let mut scratch = Buffer::empty(vws);
                    crate::ui::mcp_ui::render_mcp_console_overlay(wm, vws, cfg, &pal, &mut scratch);
                    draw_panel(&scratch, vr, mcp_scale);
                }
            }
            if agents_scale != 100 {
                let vws = wm.panel_virtual_area(ws_area, crate::ui::typography::PanelTarget::Agents);
                if let Some(vr) = wm.agents_window_rect(vws) {
                    let mut scratch = Buffer::empty(vws);
                    crate::ui::agents_ui::render_agents_window(wm, vws, cfg, &pal, &glyphs, &mut scratch);
                    crate::ui::agents_gui::push_scaled_agents_graph(
                        wm, ws_area, vws, viewport, eff_cw, eff_ch, agents_scale, &mut scratch, &mut surface.images, gui_tick,
                    );
                    draw_panel(&scratch, vr, agents_scale);
                }
            }
            if clip_scale != 100 {
                let vws = wm.panel_virtual_area(ws_area, crate::ui::typography::PanelTarget::Clipboard);
                if let Some(vr) = wm.clipboard_window_rect(vws) {
                    let mut scratch = Buffer::empty(vws);
                    crate::ui::clipboard_window_ui::render_clipboard_window(wm, vws, cfg, &pal, &glyphs, &mut scratch);
                    draw_panel(&scratch, vr, clip_scale);
                }
            }
            if traffic_scale != 100 {
                let vws = wm.panel_virtual_area(ws_area, crate::ui::typography::PanelTarget::Traffic);
                if let Some(vr) = wm.traffic_monitor_rect(vws) {
                    let mut scratch = Buffer::empty(vws);
                    crate::ui::traffic_monitor_ui::render_traffic_monitor(wm, vws, cfg, &pal, &glyphs, &mut scratch);
                    draw_panel(&scratch, vr, traffic_scale);
                }
            }
            if list_scale != 100 {
                let vws = wm.panel_virtual_area(ws_area, crate::ui::typography::PanelTarget::AgentsList);
                if let Some(vr) = wm.agents_list_rect(vws) {
                    let mut scratch = Buffer::empty(vws);
                    crate::ui::agents_list_ui::render_agents_list(wm, vws, cfg, &pal, &glyphs, &mut scratch);
                    draw_panel(&scratch, vr, list_scale);
                }
            } else if agents_scale != 100 && let Some(lr) = list_overlay_rect {
                // An unscaled list stays above the scaled traffic window: re-push its cells last.
                for (abs_r, abs_c) in (lr.y..lr.y + lr.height).flat_map(|y| (lr.x..lr.x + lr.width).map(move |x| (y, x))) {
                    let under_top = modal_rect.is_some_and(|m| crate::wm::rect_contains(m, abs_c, abs_r))
                        || dropdown_rect.is_some_and(|m| crate::wm::rect_contains(m, abs_c, abs_r))
                        || qt_rect.is_some_and(|m| crate::wm::rect_contains(m, abs_c, abs_r))
                        || cmd_overlay_rect.is_some_and(|m| crate::wm::rect_contains(m, abs_c, abs_r));
                    if let Some(cell) = cell_buf.cell((abs_c, abs_r)).filter(|_| !under_top && abs_c >= viewport.x && abs_r >= viewport.y) {
                        let (c, r) = (abs_c - viewport.x, abs_r - viewport.y);
                        push_cell(cell, r, c, f32::from(c) * cw, f32::from(r) * ch, cw, ch, eff_cw, eff_ch, surface.font_size_pt);
                    }
                }
            }
            if let Some(sr) = script_overlay_rect {
                for (abs_r, abs_c) in (sr.y..sr.y + sr.height).flat_map(|y| (sr.x..sr.x + sr.width).map(move |x| (y, x))) {
                    let under_top = modal_rect.is_some_and(|m| crate::wm::rect_contains(m, abs_c, abs_r))
                        || dropdown_rect.is_some_and(|m| crate::wm::rect_contains(m, abs_c, abs_r))
                        || qt_rect.is_some_and(|m| crate::wm::rect_contains(m, abs_c, abs_r));
                    if let Some(cell) = cell_buf.cell((abs_c, abs_r)).filter(|_| !under_top && abs_c >= viewport.x && abs_r >= viewport.y) {
                        let (c, r) = (abs_c - viewport.x, abs_r - viewport.y);
                        push_cell(cell, r, c, f32::from(c) * cw, f32::from(r) * ch, cw, ch, eff_cw, eff_ch, surface.font_size_pt);
                    }
                }
            }
            // Modals, menus and the quick terminal stay above the scaled panels.
            for r in 0..viewport.height {
                for c in 0..viewport.width {
                    let (abs_c, abs_r) = (viewport.x + c, viewport.y + r);
                    let top = modal_rect.is_some_and(|m| crate::wm::rect_contains(m, abs_c, abs_r))
                        || dropdown_rect.is_some_and(|m| crate::wm::rect_contains(m, abs_c, abs_r))
                        || qt_rect.is_some_and(|m| crate::wm::rect_contains(m, abs_c, abs_r))
                        || fonts_overlay_rect.is_some_and(|m| crate::wm::rect_contains(m, abs_c, abs_r))
                        || daemon_overlay_rect.is_some_and(|m| crate::wm::rect_contains(m, abs_c, abs_r))
                        || cmd_overlay_rect.is_some_and(|m| crate::wm::rect_contains(m, abs_c, abs_r));
                    if top && let Some(cell) = cell_buf.cell((abs_c, abs_r)) {
                        push_cell(cell, r, c, f32::from(c) * cw, f32::from(r) * ch, cw, ch, eff_cw, eff_ch, surface.font_size_pt);
                    }
                }
            }
        }

        // Attach full-resolution Kitty / Sixel textures and high-res PixelCanvasBuffer scenes from each visible pane
        let snap = WorkspaceFrameSnapshot::capture(wm, viewport);
        for pane_snap in snap.panes.iter().chain(snap.quick_terminal.iter()) {
            let pane_ref = wm
                .pane(pane_snap.id)
                .or_else(|| (wm.quick_terminal().pane.id() == pane_snap.id).then_some(&wm.quick_terminal().pane));
            if let Some(pane) = pane_ref
                && (pane.canvas_scene().has_visible_content()
                    || pane.vt().tektronix().has_visible_content())
            {
                let mut pix = crate::ui::pixel_canvas::PixelCanvasBuffer::render_pane_scene(
                    pane,
                    wm.config(),
                    pane_snap.canvas_rect.width,
                    pane_snap.canvas_rect.height,
                    u32::from(eff_cw),
                    u32::from(eff_ch),
                );
                if let Some(pr) = pane_snap.prompt_rect {
                    let ox = u32::from(pr.x.saturating_sub(pane_snap.canvas_rect.x)) * u32::from(eff_cw);
                    let oy = u32::from(pr.y.saturating_sub(pane_snap.canvas_rect.y)) * u32::from(eff_ch);
                    let ow = u32::from(pr.width) * u32::from(eff_cw);
                    let oh = u32::from(pr.height) * u32::from(eff_ch);
                    for py in oy..(oy + oh).min(pix.height) {
                        for px in ox..(ox + ow).min(pix.width) {
                            let idx = ((py * pix.width + px) as usize) * 4;
                            pix.rgba[idx..idx + 4].copy_from_slice(&[0, 0, 0, 0]);
                        }
                    }
                }
                surface.images.push(GuiImageTexture {
                    id: 900_000 + (pane_snap.id as u32),
                    x_px: u32::from(pane_snap.canvas_rect.x) * u32::from(eff_cw),
                    y_px: u32::from(pane_snap.canvas_rect.y) * u32::from(eff_ch),
                    width_px: pix.width,
                    height_px: pix.height,
                    pixel_width: pix.width.min(u32::from(u16::MAX)) as u16,
                    pixel_height: pix.height.min(u32::from(u16::MAX)) as u16,
                    rgba_bytes: pix.rgba,
                });
            }
            if let Some(pane) = pane_ref {
                super::media_canvas_gui::render_media_canvas_textures(
                    pane,
                    pane_snap.canvas_rect,
                    pane_snap.prompt_rect,
                    pane_snap.id,
                    eff_cw,
                    eff_ch,
                    &mut surface.images,
                );
            }
            for gfx in &pane_snap.graphics {
                let x_cell = pane_snap.canvas_rect.x.saturating_add(gfx.col);
                let y_cell = pane_snap.canvas_rect.y.saturating_add(gfx.row);
                surface.images.push(GuiImageTexture {
                    id: gfx.id,
                    x_px: u32::from(x_cell) * u32::from(eff_cw),
                    y_px: u32::from(y_cell) * u32::from(eff_ch),
                    width_px: u32::from(gfx.cols.max(1)) * u32::from(eff_cw),
                    height_px: u32::from(gfx.rows.max(1)) * u32::from(eff_ch),
                    pixel_width: gfx.pixel_width,
                    pixel_height: gfx.pixel_height,
                    rgba_bytes: gfx.rgba_bytes.clone(),
                });
            }
        }
        // Agents textures stay above pane canvases (stable: relative order is kept).
        surface.images.sort_by_key(|img| crate::ui::agents_gui::is_agents_texture(img.id));
    }
}

impl WorkspaceFrameRenderer for GuiWorkspaceRenderer {
    type Surface = GuiFrameSurface;

    fn render_workspace(&mut self, wm: &WindowManager, viewport: Rect, surface: &mut Self::Surface) {
        let (eff_cw, eff_ch) = self.scaled_cell_dimensions(wm);
        self.render_workspace_with_cell_size(wm, viewport, eff_cw, eff_ch, surface);
    }
}

pub(crate) fn ratatui_color_to_rgba(color: Color, fallback: [u8; 4]) -> [u8; 4] {
    match color {
        Color::Reset => fallback,
        Color::Black => [0, 0, 0, 255],
        Color::Red => [170, 0, 0, 255],
        Color::Green => [0, 170, 0, 255],
        Color::Yellow => [170, 85, 0, 255],
        Color::Blue => [0, 0, 170, 255],
        Color::Magenta => [170, 0, 170, 255],
        Color::Cyan => [0, 170, 170, 255],
        Color::Gray => [170, 170, 170, 255],
        Color::DarkGray => [85, 85, 85, 255],
        Color::LightRed => [255, 85, 85, 255],
        Color::LightGreen => [85, 255, 85, 255],
        Color::LightYellow => [255, 255, 85, 255],
        Color::LightBlue => [85, 85, 255, 255],
        Color::LightMagenta => [255, 85, 255, 255],
        Color::LightCyan => [85, 255, 255, 255],
        Color::White => [255, 255, 255, 255],
        Color::Rgb(r, g, b) => [r, g, b, 255],
        Color::Indexed(idx) => {
            let (r, g, b) = match idx {
                0 => (0, 0, 0),
                1 => (170, 0, 0),
                2 => (0, 170, 0),
                3 => (170, 85, 0),
                4 => (0, 0, 170),
                5 => (170, 0, 170),
                6 => (0, 170, 170),
                7 => (170, 170, 170),
                _ => (200, 200, 200),
            };
            [r, g, b, 255]
        }
    }
}
