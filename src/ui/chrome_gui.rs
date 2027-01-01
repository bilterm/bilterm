//! GUI vector layers of the minimize tray (`TR1`) and the GROUPS window (`AV0`): the shared entry
//! the in-process renderer and the thin-GUI host both reach through
//! [`push_agents_gui_textures`](super::agents_gui::push_agents_gui_textures).
//!
//! The GUI presenters paint cell quads, then textures (copy where alpha > 0), then box drawing and
//! glyphs. These textures are therefore backdrops: the cells under them are NOT cleared, labels and
//! borders stay cell text. Pixels under a window drawn above the layer are made transparent here
//! (a texture would otherwise paint over it). Both layers are drawn at 100 percent (the tray and
//! the GROUPS window have no panel scale); windows that sit above them at their own scale are
//! masked through [`scaled_panel_real_rect`].

use ratatui::layout::Rect;

use crate::ui::renderer::GuiImageTexture;
use crate::ui::typography::{PanelTarget, scaled_panel_real_rect};
use crate::wm::WindowManager;

/// Pushes the tray strip and GROUPS textures that apply to this frame.
pub fn push_chrome_gui_textures(
    wm: &WindowManager,
    ws: Rect,
    viewport: Rect,
    cell_w: u16,
    cell_h: u16,
    images: &mut Vec<GuiImageTexture>,
) {
    if let Some(mut t) = crate::ui::tray_gui::draw_tray_vector(wm, ws, viewport, cell_w, cell_h)
        && clip_under(&mut t, viewport, cell_w, cell_h, &above_tray(wm, ws))
    {
        images.push(t);
    }
    if let Some(mut t) = crate::ui::group_view_gui::draw_group_view_vector(wm, ws, viewport, cell_w, cell_h)
        && clip_under(&mut t, viewport, cell_w, cell_h, &above_groups(wm, ws))
    {
        images.push(t);
    }
}

/// Real cells of a panel drawn at its own scale (`at` builds the rect in the panel's virtual grid).
fn real(wm: &WindowManager, ws: Rect, target: PanelTarget, at: &dyn Fn(Rect) -> Option<Rect>) -> Option<Rect> {
    let scale = wm.scale_pct(target);
    if scale == 100 {
        return at(ws);
    }
    at(wm.panel_virtual_area(ws, target)).map(|v| scaled_panel_real_rect(ws, v, scale))
}

/// Windows painted above the GROUPS window (see the order in `WorkspaceWidget::render`).
fn above_groups(wm: &WindowManager, ws: Rect) -> Vec<Rect> {
    [
        wm.script_studio_rect(ws),
        wm.agents_hud_rect(ws),
        wm.active_modal_rect(ws),
        real(wm, ws, PanelTarget::Mcp, &|a| wm.mcp_console().panel_rect(a)),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Everything painted after the tray strip: the drawer, quick terminal, menu dropdown, every
/// floating window, the modals and the `:mcp` console.
fn above_tray(wm: &WindowManager, ws: Rect) -> Vec<Rect> {
    let mut out = above_groups(wm, ws);
    out.extend(
        [
            real(wm, ws, PanelTarget::Drawer, &|a| wm.drawer_rect(a)),
            wm.drawer_preview_rect(ws),
            wm.is_quick_terminal_visible().then(|| wm.quick_terminal().overlay_rect(ws)),
            wm.menubar_state().map(|(cat, _)| crate::ui::modals::menubar_dropdown_rect(cat, ws)),
            real(wm, ws, PanelTarget::Agents, &|a| wm.agents_window_rect(a)),
            real(wm, ws, PanelTarget::AgentsList, &|a| wm.agents_list_rect(a)),
            real(wm, ws, PanelTarget::SessionMap, &|a| wm.session_map_rect(a)),
            real(wm, ws, PanelTarget::Clipboard, &|a| wm.clipboard_window_rect(a)),
            wm.wall_window_rect(ws),
            wm.wall_notice_rect(ws),
            real(wm, ws, PanelTarget::Traffic, &|a| wm.traffic_monitor_rect(a)),
            wm.group_view_rect(ws),
            wm.fonts_window_rect(ws),
            wm.command_window_rect(ws),
            wm.daemon_window_rect(ws),
            wm.director_window_rect(ws),
        ]
        .into_iter()
        .flatten(),
    );
    out
}

/// Makes the texture pixels under `rects` (real cells) transparent. `false` when nothing visible
/// is left (the texture is then not pushed at all).
fn clip_under(t: &mut GuiImageTexture, viewport: Rect, cw: u16, ch: u16, rects: &[Rect]) -> bool {
    let (w, h) = (t.width_px as i64, t.height_px as i64);
    if t.pixel_width as i64 != w || t.pixel_height as i64 != h || t.rgba_bytes.len() < (w * h * 4) as usize {
        return false;
    }
    for r in rects {
        let x0 = (i64::from(r.x) - i64::from(viewport.x)) * i64::from(cw) - i64::from(t.x_px);
        let y0 = (i64::from(r.y) - i64::from(viewport.y)) * i64::from(ch) - i64::from(t.y_px);
        let x1 = x0 + i64::from(r.width) * i64::from(cw);
        let y1 = y0 + i64::from(r.height) * i64::from(ch);
        for y in y0.clamp(0, h)..y1.clamp(0, h) {
            for x in x0.clamp(0, w)..x1.clamp(0, w) {
                t.rgba_bytes[((y * w + x) * 4 + 3) as usize] = 0;
            }
        }
    }
    t.rgba_bytes.as_chunks::<4>().0.iter().any(|p| p[3] > 0)
}
