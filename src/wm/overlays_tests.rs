//! The registry stays complete: every side window and everything the workspace renderer draws is
//! claimed by an [`Overlay`].

use super::Overlay;
use crate::wm::keyboard_focus::KeyboardOwner;

/// The renderer entry points of each overlay. Exhaustive: a new variant does not compile without one.
const fn renderers(overlay: Overlay) -> &'static [&'static str] {
    match overlay {
        Overlay::Drawer => &["render_workspace_drawer"],
        Overlay::DrawerPreview => &["render_drawer_preview_overlay"],
        Overlay::TrayStrip => &["render_tray"],
        Overlay::QuickTerminal => &["render_quick_terminal"],
        Overlay::MenubarDropdown => &["render_menubar_dropdown"],
        Overlay::AgentsWindow => &["render_agents_window"],
        Overlay::AgentsList => &["render_agents_list"],
        Overlay::SessionMap => &["render_session_map"],
        Overlay::Fonts => &["render_fonts_window"],
        Overlay::Daemon => &["render_daemon_window"],
        Overlay::CommandWindow => &["render_command_window"],
        Overlay::Clipboard => &["render_clipboard_window"],
        Overlay::Wall => &["render_wall_window"],
        Overlay::WallNotice => &["render_wall_notice"],
        Overlay::TrafficMonitor => &["render_traffic_monitor"],
        Overlay::GroupView => &["render_group_view"],
        Overlay::ScriptStudio => &["render_script_studio"],
        Overlay::AgentsHud => &["render_agents_hud"],
        Overlay::Director => &["render_director_window"],
        Overlay::Modal => &[
            "render_inspector_modal",
            "render_version_modal",
            "render_help_modal",
            "render_palette_modal",
            "render_find_modal",
            "render_session_list_modal",
            "render_prompt_popup",
            "render_tmux_manager",
            "render_exit_guard_modal",
            "render_director_console",
        ],
        Overlay::WhichKey => &["render_which_key"],
        Overlay::McpConsole => &["render_mcp_console_overlay"],
        Overlay::ContextMenu => &["render_standalone_context_menu"],
        Overlay::RenameDialog => &["render_rename_dialog"],
        Overlay::LinkMenu => &["render_link_menu"],
    }
}

/// Drawn by the workspace renderer but not an overlay over the panes.
const CHROME: [&str; 16] = [
    "render_tab_bar",                // tab strip chrome, its own mouse handler
    "render_left_attention_beacon",  // decoration, takes no input
    "render_window_drag",            // drop zones; the running window drag owns the pointer
    "render_navigator",              // top bar, outside the workspace
    "render_top_menubar",            // top bar, outside the workspace
    "render_dos_fkey_bar",           // bottom bar, outside the workspace
    "render_qt_pw_badge",            // bottom bar status badge for quick-terminal password prompt
    "render_oia_qt_pw_badge",        // pane OIA status badge for quick-terminal password prompt
    "render_top_bar",                // workspace top bar chrome
    "render_pane_frame_base",        // a pane's own frame, as are the next three
    "render_grip",
    "render_coord_badge_after",
    "render_pane_scrollbar",
    "render_liquid_ambient_halo",    // shadow/halo behind a pane
    "render_drop_shadow_styled",
    "render_lightcycles",            // decoration, takes no input
];

/// The `render_*` / `*Widget` names in the body of `WorkspaceWidget::render`, in source order.
fn drawn_by_the_workspace() -> Vec<&'static str> {
    let source = include_str!("../ui/mod.rs");
    let body = source.split_once("impl Widget for WorkspaceWidget").expect("workspace renderer").1;
    let body = body.split_once("\n}\n").expect("end of impl").0;
    body.lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .flat_map(|l| l.split(|c: char| !c.is_ascii_alphanumeric() && c != '_'))
        .filter(|w| w.starts_with("render_") || w.ends_with("Widget"))
        // The pane widget draws the panes themselves; `WorkspaceWidget` is the impl header.
        .filter(|w| !matches!(*w, "CompositePaneWidget" | "Widget"))
        .collect()
}

#[test]
fn everything_the_workspace_draws_is_a_registered_overlay_or_named_chrome() {
    let drawn = drawn_by_the_workspace();
    assert!(drawn.len() > 20, "the renderer was not parsed: {drawn:?}");
    let unclaimed: Vec<_> = drawn
        .iter()
        .filter(|name| !CHROME.contains(name) && !Overlay::ALL.iter().any(|&o| renderers(o).contains(name)))
        .collect();
    assert!(unclaimed.is_empty(), "drawn above the panes but not in the overlay registry: {unclaimed:?}");
}

#[test]
fn the_registry_order_is_the_draw_order() {
    let drawn = drawn_by_the_workspace();
    let at: Vec<(Overlay, usize)> = Overlay::ALL
        .iter()
        .map(|&o| {
            let first = renderers(o).iter().filter_map(|n| drawn.iter().position(|d| d == n)).min();
            (o, first.unwrap_or_else(|| panic!("{o:?} is registered but never drawn")))
        })
        .collect();
    assert!(at.windows(2).all(|w| w[0].1 < w[1].1), "registry order differs from draw order: {at:?}");
}

#[test]
fn every_keyboard_window_is_an_overlay() {
    for owner in KeyboardOwner::WINDOWS {
        assert!(Overlay::for_owner(owner).is_some(), "{owner:?}");
    }
    assert!(Overlay::for_owner(KeyboardOwner::Pane).is_none());
}

/// GUI: a pane drawn at its own font scale (and a scaled panel) must not paint over any overlay.
#[test]
fn the_gui_renderer_paints_nothing_scaled_over_an_overlay() {
    use crate::ui::renderer::{GuiFrameSurface, GuiWorkspaceRenderer};
    use crate::ui::typography::PanelTarget;
    use crate::wm::{WindowManager, rect_contains};
    use ratatui::layout::Rect;

    let screen = Rect::new(0, 0, 160, 48);
    let (cw, ch) = (8u16, 16u16);
    let run = |wm: &mut WindowManager, c: &str| {
        let action = crate::colon_command::parse_colon_command(c).expect(c).unwrap();
        wm.apply(action).unwrap();
    };
    let cases: [(&str, Overlay); 4] = [
        ("session map", Overlay::SessionMap),
        ("hud", Overlay::AgentsHud),
        ("context menu", Overlay::ContextMenu),
        ("rename", Overlay::RenameDialog),
    ];
    let mut failures = Vec::new();
    for scaled_drawer in [false, true] {
        for (name, overlay) in cases {
            let mut wm = WindowManager::new_headless(screen.width, screen.height);
            wm.set_gui_surface(true);
            wm.resize_all(screen).unwrap();
            wm.active_pane_mut().font_options_mut().scale_pct = Some(200);
            for _ in 0..100 {
                wm.active_pane_mut().process_pty_output(format!("{}\r\n", "x".repeat(150)).as_bytes());
            }
            if scaled_drawer {
                wm.set_scale(PanelTarget::Drawer, 150);
                wm.toggle_drawer();
            }
            match overlay {
                Overlay::SessionMap => wm.open_session_map(),
                Overlay::AgentsHud => run(&mut wm, ":agents hud"),
                Overlay::ContextMenu => wm.open_context_menu_at(20, 10),
                _ => wm.open_window_rename_dialog(None),
            }
            let rect = match overlay {
                Overlay::RenameDialog => crate::ui::rename_dialog_ui::rename_dialog_rect(screen, wm.rename_dialog().unwrap()),
                o => o.rect(&wm, screen).unwrap_or_else(|| panic!("{name} did not open")),
            };
            let mut surface = GuiFrameSurface::default();
            GuiWorkspaceRenderer::new(cw, ch).render_workspace_with_cell_size(&wm, screen, cw, ch, &mut surface);
            let base_pt = surface.font_size_pt;
            assert!(surface.glyphs.iter().any(|g| g.font_size_pt > base_pt), "nothing scaled was drawn");
            let over = surface
                .glyphs
                .iter()
                .filter(|g| g.font_size_pt != base_pt)
                .filter(|g| {
                    let x = g.x_px + f32::from(g.cell_width_px) / 2.0;
                    let y = g.y_px + f32::from(g.cell_height_px) / 2.0;
                    rect_contains(rect, (x / f32::from(cw)) as u16, (y / f32::from(ch)) as u16)
                })
                .count();
            if over > 0 {
                failures.push(format!("{name} (scaled drawer {scaled_drawer}): {over} scaled glyphs on top"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// GUI: a scaled session map takes input where it is drawn, so it must be drawn.
#[test]
fn the_gui_renderer_draws_a_scaled_session_map() {
    use crate::ui::renderer::{GuiFrameSurface, GuiWorkspaceRenderer};
    use crate::ui::typography::PanelTarget;
    use crate::wm::{WindowManager, rect_contains};
    use ratatui::layout::Rect;

    let screen = Rect::new(0, 0, 160, 48);
    let (cw, ch) = (8u16, 16u16);
    for scale in [75, 150] {
        let mut wm = WindowManager::new_headless(screen.width, screen.height);
        wm.set_gui_surface(true);
        wm.resize_all(screen).unwrap();
        wm.set_scale(PanelTarget::SessionMap, scale);
        wm.open_session_map();
        let rect = Overlay::SessionMap.rect(&wm, screen).expect("session map did not open");
        assert_eq!(Overlay::SessionMap.drawn_rect(&wm, screen), Some(rect), "{scale}%");
        let mut surface = GuiFrameSurface::default();
        GuiWorkspaceRenderer::new(cw, ch).render_workspace_with_cell_size(&wm, screen, cw, ch, &mut surface);
        let base_pt = surface.font_size_pt;
        let drawn = surface.glyphs.iter().filter(|g| g.font_size_pt != base_pt).any(|g| {
            let x = g.x_px + f32::from(g.cell_width_px) / 2.0;
            let y = g.y_px + f32::from(g.cell_height_px) / 2.0;
            rect_contains(rect, (x / f32::from(cw)) as u16, (y / f32::from(ch)) as u16)
        });
        assert!(drawn, "{scale}%: nothing drawn in the session map's cells");
    }
}

/// GUI: a scaled panel stays under every window the registry draws above it, at any scale of that
/// window.
#[test]
fn a_scaled_panel_stays_under_the_windows_above_it() {
    use crate::ui::renderer::{GuiFrameSurface, GuiWorkspaceRenderer};
    use crate::ui::typography::PanelTarget;
    use crate::wm::{WindowManager, rect_contains};
    use ratatui::layout::Rect;

    let screen = Rect::new(0, 0, 160, 48);
    let (cw, ch) = (8u16, 16u16);
    let run = |wm: &mut WindowManager, c: &str| {
        let action = crate::colon_command::parse_colon_command(c).expect(c).unwrap();
        wm.apply(action).unwrap();
    };
    let open = |wm: &mut WindowManager, o: Overlay| match o {
        Overlay::Drawer => wm.toggle_drawer(),
        Overlay::AgentsWindow => wm.open_agents_window(None),
        Overlay::AgentsList => wm.open_agents_list(),
        Overlay::SessionMap => wm.open_session_map(),
        Overlay::Clipboard => run(wm, ":clipboard window"),
        Overlay::Wall => run(wm, ":wall open"),
        Overlay::WallNotice => {
            wm.config_mut().api.allow_config_write = true;
            wm.set_api_origin(true);
            run(wm, ":wall hello");
            wm.set_api_origin(false);
        }
        Overlay::TrafficMonitor => run(wm, ":traffic"),
        _ => run(wm, ":mcp"),
    };
    let below = [
        (Overlay::Drawer, PanelTarget::Drawer),
        (Overlay::AgentsWindow, PanelTarget::Agents),
        (Overlay::AgentsList, PanelTarget::AgentsList),
        (Overlay::SessionMap, PanelTarget::SessionMap),
        (Overlay::Clipboard, PanelTarget::Clipboard),
        (Overlay::TrafficMonitor, PanelTarget::Traffic),
    ];
    let above = [
        (Overlay::AgentsList, PanelTarget::AgentsList),
        (Overlay::SessionMap, PanelTarget::SessionMap),
        (Overlay::Clipboard, PanelTarget::Clipboard),
        (Overlay::TrafficMonitor, PanelTarget::Traffic),
        (Overlay::McpConsole, PanelTarget::Mcp),
    ];
    let order = |o| Overlay::ALL.iter().position(|&x| x == o).unwrap();
    let (mut failures, mut overlapping) = (Vec::new(), 0);
    for (low, low_target) in below {
        for (high, high_target) in above.into_iter().filter(|&(high, _)| order(high) > order(low)) {
            for high_scale in [100, 125] {
                let mut wm = WindowManager::new_headless(screen.width, screen.height);
                wm.set_gui_surface(true);
                wm.resize_all(screen).unwrap();
                wm.set_scale(low_target, 150);
                wm.set_scale(high_target, high_scale);
                open(&mut wm, low);
                open(&mut wm, high);
                let (Some(l), Some(h)) = (low.rect(&wm, screen), high.rect(&wm, screen)) else {
                    panic!("{low:?} or {high:?} did not open");
                };
                if l.intersection(h).area() == 0 {
                    continue;
                }
                overlapping += 1;
                let mut surface = GuiFrameSurface::default();
                GuiWorkspaceRenderer::new(cw, ch).render_workspace_with_cell_size(&wm, screen, cw, ch, &mut surface);
                let pt = |pct: u16| (u32::from(surface.font_size_pt) * u32::from(pct) + 50) / 100;
                let shared = surface
                    .glyphs
                    .iter()
                    .filter(|g| u32::from(g.font_size_pt) == pt(150))
                    .filter(|g| {
                        let x = g.x_px + f32::from(g.cell_width_px) / 2.0;
                        let y = g.y_px + f32::from(g.cell_height_px) / 2.0;
                        rect_contains(h, (x / f32::from(cw)) as u16, (y / f32::from(ch)) as u16)
                    })
                    .count();
                if shared > 0 {
                    failures.push(format!("scaled {low:?} over {high:?} at {high_scale}%: {shared} glyphs"));
                }
            }
        }
    }
    assert!(overlapping >= 8, "only {overlapping} overlapping pairs were exercised");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// GUI: the agents graph texture is not painted over a window above the agents window.
#[test]
fn the_agents_graph_texture_stays_under_the_windows_above_it() {
    use crate::ui::agents_gui::GRAPH_TEXTURE_ID;
    use crate::ui::renderer::{GuiFrameSurface, GuiWorkspaceRenderer};
    use crate::ui::typography::PanelTarget;
    use crate::wm::WindowManager;
    use ratatui::layout::Rect;

    let screen = Rect::new(0, 0, 160, 48);
    let (cw, ch) = (8u16, 16u16);
    let mut overlapping = 0;
    for scale in [100, 150] {
        for command in [":clipboard window", ":traffic"] {
            let mut wm = WindowManager::new_headless(screen.width, screen.height);
            wm.set_gui_surface(true);
            wm.resize_all(screen).unwrap();
            wm.set_scale(PanelTarget::Agents, scale);
            wm.open_agents_window(None);
            let render = |wm: &WindowManager| {
                let mut surface = GuiFrameSurface::default();
                GuiWorkspaceRenderer::new(cw, ch).render_workspace_with_cell_size(wm, screen, cw, ch, &mut surface);
                surface.images.into_iter().find(|i| i.id == GRAPH_TEXTURE_ID)
            };
            let graph = render(&wm).expect("graph texture");
            let action = crate::colon_command::parse_colon_command(command).expect(command).unwrap();
            wm.apply(action).unwrap();
            let over = if command == ":traffic" { Overlay::TrafficMonitor } else { Overlay::Clipboard };
            let r = over.rect(&wm, screen).unwrap();
            let (x0, y0) = (u32::from(r.x * cw), u32::from(r.y * ch));
            let (x1, y1) = (u32::from(r.right() * cw), u32::from(r.bottom() * ch));
            if graph.x_px < x1 && x0 < graph.x_px + graph.width_px && graph.y_px < y1 && y0 < graph.y_px + graph.height_px {
                overlapping += 1;
                assert!(render(&wm).is_none(), "graph texture painted over {command} at {scale}%");
            }
        }
    }
    assert!(overlapping > 0, "no window overlapped the graph");
}
