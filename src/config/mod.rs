pub mod agents;
pub mod api_settable;
pub mod protected;
pub mod hosts;
pub mod tools;
pub mod director;
pub use director::DirectorConfig;
pub mod director_auto;
pub mod browser;
pub use browser::BrowserConfig;
pub mod links;
pub use links::LinksConfig;
pub mod quick_terminal;
pub use quick_terminal::{QuickScope, QuickTerminalConfig};
pub mod ui;
pub use ui::UiConfig;
pub mod windows;
pub use windows::{FloatMode, WindowsConfig};
pub mod dotted;
pub mod keys;
pub mod coords;
pub mod restore;
pub mod tray;
pub mod session_empty;
pub use session_empty::SessionOnEmpty;
pub mod clipboard;
pub mod traffic;
pub use dotted::ApiConfig;
pub use crate::stt::SttConfig;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::pane::history_store::{
    DEFAULT_HISTORY_LOAD_LIMIT, DEFAULT_HISTORY_MAX_ENTRIES, DEFAULT_HISTORY_SESSION,
    HistorySettings,
};
use crate::pane::{ExitProtectionPolicy, PromptAnchor};
use crate::remote::RemoteHostProfile;
use crate::ui::chrome::{OutlineStyle, ShadowStyle};
use crate::ui::cursor::{CaretStyle, CursorBlinkMode, SpotlightMode};
use crate::ui::glyphs::{GlyphPack, GlyphSet};
use crate::ui::theme::{parse_hex_color, ThemePalette, ThemePreset};
use crate::ui::visual_style::RawFkeyMode;
use crate::vt::scrollback::{PaneScrollMode, ScrollbackConfig};
use crate::wm::DrawerConfig;

/// `[wall]` settings.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct WallConfig {
    /// Minutes a waiting delivery is kept before it fails as expired (`1..=1440`).
    pub expire_minutes: u32,
}

impl Default for WallConfig {
    fn default() -> Self {
        Self { expire_minutes: 60 }
    }
}

/// Declarative Bilterm configuration loaded from `~/.config/bilterm/config.toml` (`CFG-01`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BiltermConfig {
    pub theme: ThemePreset,
    pub glyphs: GlyphPack,
    pub cursor_style: CaretStyle,
    /// Custom character glyph when `cursor_style = "custom-char"` (default `"◆"`).
    pub cursor_custom_char: String,
    /// Cursor blink behavior (`"auto"`, `"solid"`, `"blink"`, `"rapid-blink"`).
    pub cursor_blink: CursorBlinkMode,
    /// Optional custom cursor color (`"#RRGGBB"` or named color such as `"green"`, `"amber"`, `"cyan"`).
    pub cursor_color: Option<String>,
    /// Optional foreground/text color inside the cursor cell (`"#RRGGBB"` or named color).
    pub cursor_text_color: Option<String>,
    /// Outline border style for multi-pane windows (`double`, `solid`, `rounded`, `thick`, `dotted`, `dashed`, `quadruple`, `ascii`).
    pub window_outline: OutlineStyle,
    /// Renders window outline frames in bold (`:outline bold [on|off]`).
    pub window_outline_bold: bool,
    /// Outline border style for the command prompt pane (`double`, `solid`, `rounded`, `thick`, `dotted`, `dashed`, `quadruple`, `ascii`).
    pub prompt_outline: OutlineStyle,
    /// DOS-style drop-shadow mode (`none`, `translucent`, `theme-tinted`, `solid-half-block`).
    pub shadow_style: ShadowStyle,
    /// Enables the IBM 3270 cross-hair cursor ruler (`UI-05`).
    pub crosshair_cursor: bool,
    /// When `true`, the IBM 3270 cross-hair cursor spans the entire terminal screen rather than just the active pane.
    pub crosshair_fullscreen: bool,
    /// Toggleable focal spotlight shape (`off`, `circle`, `ellipse`).
    pub spotlight_mode: SpotlightMode,
    /// Horizontal radius in columns for the focal spotlight (`4..=120`, default `22`).
    pub spotlight_rx: u16,
    /// Vertical radius in rows for the elliptical focal spotlight (`2..=60`, default `6`).
    pub spotlight_ry: u16,
    /// Fuzzy feather transition ring width as a percentage of radius (`5..=100`, default `45`).
    pub spotlight_feather_pct: u8,
    /// When `true`, quantizes the spotlight edge and falloff to discrete character-cell blocks (`▒`/`░`).
    pub spotlight_pixelated: bool,
    /// When `true`, casts the spotlight vignette across the entire workspace rather than just the active pane.
    pub spotlight_fullscreen: bool,
    /// Toggleable focal zoom (magnifying lens) shape (`off`, `circle`, `ellipse`).
    pub focal_zoom_mode: SpotlightMode,
    /// Peak magnification percentage for the focal zoom lens (`100..=400`, default `150` = `1.50x`).
    pub focal_zoom_pct: u16,
    /// Horizontal radius in columns for the focal zoom lens (`4..=120`, default `20`).
    pub focal_zoom_rx: u16,
    /// Vertical radius in rows for the elliptical focal zoom lens (`2..=60`, default `6`).
    pub focal_zoom_ry: u16,
    /// Fuzzy feather transition ring width for the focal zoom lens (`5..=100`, default `45`).
    pub focal_zoom_feather_pct: u8,
    /// When `true`, quantizes the focal zoom lens to discrete `2x1` character-cell blocks (`▒`/`░`).
    pub focal_zoom_pixelated: bool,
    /// When `true`, applies the focal zoom lens across the full screen area rather than clipping to the active pane.
    pub focal_zoom_fullscreen: bool,
    /// Enables Borland Turbo Vision 2-col right / 1-row bottom drop shadows (`UI-01`).
    pub drop_shadows: bool,
    /// Enables the bottom 1-row Borland DOS Function-Key bar (`UI-03`).
    pub show_dos_fkey_bar: bool,
    /// Enables the top 1-row Borland Turbo Vision Menu Bar (`≡ System  Window  Prompt  View  Theme  Tmux  Help`, `ECO-03`).
    pub show_top_menubar: bool,
    /// Displays the Bilterm version badge (`vX.Y.Z`) in the 3270 OIA status bar (`:version [on|off]`).
    pub show_version_badge: bool,
    /// Enables automatic command history persistence (`true` by default).
    pub history_enabled: bool,
    /// Maximum number of named history session directories to retain (default `25`).
    pub history_max_files: usize,
    /// Optional custom directory path for persisted session command history files.
    pub history_dir: Option<String>,
    /// Named persistent history session (`"default"`; overridden by `--session <name>`).
    pub history_session: String,
    /// Maximum entries kept in a session history file before compaction (default `100000`).
    pub history_max_entries: usize,
    /// Number of most recent session commands restored into a new pane's prompt history (default `10000`).
    pub history_load_limit: usize,
    /// Shell history entries each window keeps in a saved session / checkpoint, newest first kept (default `1000`; `0` saves none). Enforced on save and on load.
    pub session_history_limit: usize,
    /// Optional custom directory path for saved workspace session layout snapshots (`ECO-02`).
    pub session_dir: Option<String>,
    /// User-defined display and cycling order for workspace sessions (`:session move`, `:session reorder`).
    pub session_order: Vec<String>,
    /// Automatically relaunches each pane's saved running software/command when restoring or switching sessions (`false` by default: restore only recreates shell + cwd).
    pub session_restore_processes: bool,
    /// On startup, pull the live terminals of a background `kept-*` host (left by quitting) back into the UI instead of opening a fresh workspace (`true` by default; `bilterm --fresh` skips it once).
    pub auto_reattach: bool,
    /// Which UI a bare `bilterm` starts: `"thin"` (a thin client of the per-user supervised host `main`) or `"in-process"` (the UI owns the terminals; retained two releases). Empty (default) or unknown = the platform default: thin on Unix, in-process on Windows. `--thin` / `--in-process` override; docs/user-guide chapter 15.
    pub ui_mode: String,
    /// Which GUI a bare GUI launch (`-G`/`--gui` alone or with `-c FILE`, `BILTERM_GUI=1`, a desktop launcher) opens: `"thin"` (the thin GUI, a window that is a thin client of host `main`, like `--thin-gui`; Linux/X11 and macOS) or `"in-process"` (the GUI owns the terminals). Empty (default) or unknown = in-process (the default flips only after a soak). `--thin-gui` / `--in-process` override; docs/user-guide chapter 17.
    pub gui_ui_mode: String,
    /// Automatically saves pane/window layout changes to the active layout profile (`true` by default).
    pub layout_autosave: bool,
    /// Workspace layout a fresh start uses: `"tiled"` (default), `"stacked"` or `"tabbed"`. A restored session or layout profile keeps its own saved layout.
    pub default_layout_mode: String,
    /// Default layout profile loaded on startup and targeted by default saves (`"default"` by default).
    pub default_layout_profile: String,
    /// Currently active layout profile name at runtime (`"default"` by default).
    pub active_layout_profile: String,
    /// Default command prompt anchor (`"top"`, `"bottom"`, `"floating"`, `"split-top"`, or `"split-bottom"`).
    pub default_prompt_anchor: String,
    /// Default floating command prompt height in rows (`3..=12`).
    pub default_prompt_height: u16,
    /// Prompt mode of new windows: `"terminal"` (default: the shell's own prompt), `"float"` (the floating 3270-style command box) or `"fixed"` (that box docked). `F4` still switches per window, and a saved layout keeps what it saved.
    pub default_prompt_mode: String,
    /// Ask "are you sure?" before a key, menu, command, window close or desktop quit leaves or detaches (default `true`). RPC, `ctl`, signals and system shutdown never ask.
    pub confirm_quit: bool,
    /// Enables retro CRT phosphor scanline dimming (`:crt [on|off]`, `v0.6.0`).
    pub crt_scanlines: bool,
    /// Prefix/Leader key chord for Window Manager & Pane commands (`"Ctrl+X"` by default; supports `"Ctrl+A"`, `"Ctrl+B"`, etc.).
    pub leader_key: String,
    /// Automatically normalizes macOS `Option+<key>` Unicode symbols (`˙`, `√`, `∫`, `ƒ`, `†`, etc.) into `Alt+<key>` chords (`true` by default).
    pub macos_option_as_alt: bool,
    /// User-configurable key chord bindings (`"Ctrl+B" = ":split v"`, `v0.6.0`).
    pub keybindings: BTreeMap<String, String>,
    /// Per-OS key profiles, `Primary` modifier options, `keys.bind` and Window-mode overrides (`[keys]`, Phase 63).
    pub keys: keys::KeysConfig,
    /// Case-insensitive output highlight trigger patterns (`:trigger add <pat>`, `v0.7.0`).
    pub triggers: Vec<String>,
    /// Declarative remote SSH host profiles (`[remotes.<name>]`, `v1.4.0`).
    pub remotes: BTreeMap<String, RemoteHostProfile>,
    /// Swarm-of-swarms host links started with the session host (`[hosts] autoconnect`, SOS phase 2).
    #[serde(default, skip_serializing_if = "hosts::HostsConfig::is_empty")]
    pub hosts: hosts::HostsConfig,
    /// Optional agent recognition profiles (`[agents.<name>]`, Phase 50-03); empty by default and then not serialised.
    /// Also holds `[agents.watchdog]` (Phase 70, HUD-03).
    #[serde(default, skip_serializing_if = "agents::AgentsSection::is_empty")]
    pub agents: agents::AgentsSection,
    /// Optional tool registry overrides (`[tools.<name>]`).
    #[serde(default, skip_serializing_if = "tools::ToolsSection::is_empty")]
    pub tools: tools::ToolsSection,
    /// Director console and scanner settings (`[director]`).
    #[serde(default)]
    pub director: director::DirectorConfig,
    /// Agent traffic window settings (`[agents_window]`, e.g. `edge_fade_secs`).
    pub agents_window: agents::AgentsWindowConfig,
    /// `[wall]`: messages to every agent and terminal.
    #[serde(default)]
    pub wall: WallConfig,
    /// Terminal traffic monitor settings (`[traffic]`, Phase 64).
    pub traffic: traffic::TrafficConfig,
    /// Clipboard image paste settings (`[clipboard.images]`).
    pub clipboard: clipboard::ClipboardConfig,
    /// Hierarchical coordinate badge settings (`[coords]`, Phase 71).
    pub coords: coords::CoordsConfig,
    /// Minimize tray inside the session window (`[tray]`, TR1).
    pub tray: tray::TrayConfig,
    /// Session restore pacing (`[restore]`, R1).
    pub restore: restore::RestoreConfig,
    /// Dynamic, memory-aware scrollback sizing (`[scrollback]`).
    pub scrollback: ScrollbackConfig,
    /// Recording memory cap (`[recording] max_bytes`).
    pub recording: crate::vt::recording::RecordingConfig,
    /// Default per-pane scrolling discipline (`"smooth"`, `"page"` / `"block"`, or `"instant"`, `SCRL-01..02`).
    pub scroll_mode: PaneScrollMode,
    /// Policy for accidental `exit`/`logout`/`Ctrl+D` on the final pane or root session (`"guard"`, `"respawn"`, `"detach"`, `"off"`, `SAFE-01`).
    pub exit_protection: ExitProtectionPolicy,
    /// What happens when the last window of a session exits or is closed (`"end"`, `"keep-last"` (default) or `"keep"`, `:session on-empty`).
    pub session_on_empty: SessionOnEmpty,
    /// Marks this workspace session as a protected Root Session (`SAFE-02`).
    pub is_root_session: bool,
    /// Navigator-style slide-out Sessions / Windows / Panes & Fleet drawer configuration (`[drawer]`, `DRW-01`).
    pub drawer: DrawerConfig,
    /// Primary GUI / terminal font family or preset (`"Cascadia Mono"`, `"Consolas"`, `"JetBrains Mono"`, `"IBM 3270"`, etc., `FONT-01`).
    pub font_family: String,
    /// Optional paths to custom `.ttf` / `.otf` / `.ttc` font files loaded automatically on GUI startup (`FONT-02`).
    pub font_files: Vec<String>,
    /// Base terminal font size in points (`6..=72`, default `14`, `FONT-01`).
    pub font_size_pt: u16,
    /// Dynamic terminal font zoom scale percentage (`50..=300`, default `100`, `FONT-01`).
    pub font_scale_pct: u16,
    /// Base unscaled pixel width per character cell for `GuiWorkspaceRenderer` (`4..=32`, default `8`, `FONT-01`).
    pub cell_width_px: u16,
    /// Base unscaled pixel height per character cell for `GuiWorkspaceRenderer` (`8..=64`, default `16`, `FONT-01`).
    pub cell_height_px: u16,
    /// Emits `OSC 50` font-scaling passthrough sequences to the host terminal when `true` (`FONT-01`).
    pub host_font_passthrough: bool,
    /// Controls whether `F1..F12` in `RawPtyPassthrough` trigger Bilterm actions (`bilterm`, default),
    /// forward to the child application (`app`), or auto-switch on `DECSET ?1049` (`auto`).
    pub raw_fkeys: RawFkeyMode,
    /// Enables Navigator-style rich glyphs, icons, Braille spinners, and sparkline telemetry (`:snazzy`).
    pub snazzy_mode: bool,
    /// Enables frosted translucent glass visual style for overlaid panels and `--gui` mode (`:glass`).
    pub glass_mode: bool,
    /// Enables non-retro, clean modern minimal UI (rounded borders, obsidian slate palette, minimal headers/bars, `:modern`).
    pub modern_mode: bool,
    /// Enables Liquid Glass optical refraction mode (modern UI + specular edge refraction, chromatic dispersion & ambient glow, `:liquid`).
    pub liquid_glass: bool,
    /// Design-system appearance (`[appearance]`, Phase 45); defaults preserve legacy style behaviour.
    pub appearance: crate::ui::design::AppearanceConfig,
    /// Automation-plane policy (`[api]`, Phase 49-04); config writes over the API are off by default.
    pub api: ApiConfig,
    /// System-browser hand-off policy (`[browser]`).
    pub browser: BrowserConfig,
    /// Path links, editor and pager (`[links]`).
    pub links: LinksConfig,
    /// Quick (quake) terminal ownership scope (`[quick_terminal]`).
    pub quick_terminal: QuickTerminalConfig,
    /// `[ui]` pane-mail envelope toggles.
    pub ui: UiConfig,
    /// `[windows]` per-window float vs session-wide Stacked (`BW2`).
    pub windows: WindowsConfig,
    /// When `false`, mouse selection/drag only highlights text and requires an explicit copy (`Enter`/`y`/`Ctrl+C`/`:copy yank`). Default `true`.
    pub copy_on_select: bool,
    /// Pane scrollbar: `auto` (default, shown while the pane has scrollback), `on`, `off` (`:set scrollbar`).
    pub scrollbar: crate::ui::pane_scrollbar::ScrollbarMode,
    /// Modifier override policy for mouse selection over child applications with mouse tracking (`shift_alt`, `shift`, `alt`, `off`).
    pub mouse_select_override: String,
    /// Persists the cut-and-paste yank buffer history uniquely per Bilterm session (`true` by default, `:clipboard persist [on|off]`).
    pub clipboard_history_persist: bool,
    /// Intercepts `Ctrl+V` in `RawPtyPassthrough` / `ALT_SCREEN` to paste text via bracketed paste unless image/video media is on the system clipboard (`true` by default, `CLIP-01`).
    pub smart_ctrl_v_paste: bool,
    /// Optional custom INI/TOML hex overrides for `ThemePalette`.
    #[serde(skip)]
    pub custom_palette_override: Option<ThemePalette>,
    /// Runtime software blink phase (`true` when the cursor is in the hidden `OFF` blink phase).
    #[serde(skip)]
    pub cursor_blink_hidden: bool,
    /// Speech-to-Text subsystem configuration (`[stt]` in `config.toml`).
    pub stt: SttConfig,
}

impl Default for BiltermConfig {
    fn default() -> Self {
        Self {
            theme: ThemePreset::TurboBlue,
            glyphs: GlyphPack::Unicode,
            cursor_style: CaretStyle::SolidBlock,
            cursor_custom_char: "◆".to_string(),
            cursor_blink: CursorBlinkMode::Auto,
            cursor_color: None,
            cursor_text_color: None,
            window_outline: OutlineStyle::Double,
            window_outline_bold: false,
            prompt_outline: OutlineStyle::Double,
            shadow_style: ShadowStyle::Translucent,
            crosshair_cursor: false,
            crosshair_fullscreen: false,
            spotlight_mode: SpotlightMode::Off,
            spotlight_rx: 22,
            spotlight_ry: 6,
            spotlight_feather_pct: 45,
            spotlight_pixelated: false,
            spotlight_fullscreen: true,
            focal_zoom_mode: SpotlightMode::Off,
            focal_zoom_pct: 150,
            focal_zoom_rx: 20,
            focal_zoom_ry: 6,
            focal_zoom_feather_pct: 45,
            focal_zoom_pixelated: false,
            focal_zoom_fullscreen: true,
            drop_shadows: false,
            show_dos_fkey_bar: false,
            show_top_menubar: false,
            show_version_badge: true,
            history_enabled: true,
            history_max_files: 25,
            history_dir: None,
            history_session: DEFAULT_HISTORY_SESSION.to_string(),
            history_max_entries: DEFAULT_HISTORY_MAX_ENTRIES,
            history_load_limit: DEFAULT_HISTORY_LOAD_LIMIT,
            session_history_limit: 1000,
            session_dir: None,
            session_order: Vec::new(),
            session_restore_processes: false,
            auto_reattach: true,
            ui_mode: String::new(),
            gui_ui_mode: String::new(),
            layout_autosave: true,
            default_layout_mode: "tiled".to_string(),
            default_layout_profile: DEFAULT_HISTORY_SESSION.to_string(),
            active_layout_profile: DEFAULT_HISTORY_SESSION.to_string(),
            default_prompt_anchor: "top".to_string(),
            default_prompt_height: 3,
            default_prompt_mode: "terminal".to_string(),
            confirm_quit: true,
            crt_scanlines: false,
            leader_key: "Ctrl+X".to_string(),
            macos_option_as_alt: true,
            keybindings: BTreeMap::new(),
            keys: keys::KeysConfig::default(),
            triggers: Vec::new(),
            remotes: BTreeMap::new(),
            hosts: hosts::HostsConfig::default(),
            agents: agents::AgentsSection::default(),
            tools: tools::ToolsSection::default(),
            director: director::DirectorConfig::default(),
            agents_window: agents::AgentsWindowConfig::default(),
            wall: WallConfig::default(),
            traffic: traffic::TrafficConfig::default(),
            clipboard: clipboard::ClipboardConfig::default(),
            coords: coords::CoordsConfig::default(),
            tray: tray::TrayConfig::default(),
            restore: restore::RestoreConfig::default(),
            scrollback: ScrollbackConfig::default(),
            recording: Default::default(),
            scroll_mode: PaneScrollMode::Smooth,
            exit_protection: ExitProtectionPolicy::Guard,
            session_on_empty: SessionOnEmpty::default(),
            is_root_session: false,
            drawer: DrawerConfig::default(),
            font_family: "Cascadia Mono".to_string(),
            font_files: Vec::new(),
            font_size_pt: 14,
            font_scale_pct: 100,
            cell_width_px: 8,
            cell_height_px: 16,
            host_font_passthrough: true,
            raw_fkeys: RawFkeyMode::Auto,
            snazzy_mode: false,
            glass_mode: false,
            modern_mode: false,
            liquid_glass: false,
            appearance: crate::ui::design::AppearanceConfig::default(),
            api: ApiConfig::default(),
            browser: BrowserConfig::default(),
            links: LinksConfig::default(),
            quick_terminal: QuickTerminalConfig::default(),
            ui: UiConfig::default(),
            windows: WindowsConfig::default(),
            copy_on_select: true,
            scrollbar: crate::ui::pane_scrollbar::ScrollbarMode::Auto,
            mouse_select_override: "shift_alt".to_string(),
            clipboard_history_persist: true,
            smart_ctrl_v_paste: true,
            custom_palette_override: None,
            cursor_blink_hidden: false,
            stt: SttConfig::default(),
        }
    }
}

impl BiltermConfig {
    /// `true` when the minimize tray is active: `[tray] enabled` if set, else on in the explicit
    /// modern appearance profiles and off in the Legacy / classic looks (`TR1`).
    pub const fn tray_enabled(&self) -> bool {
        match self.tray.enabled {
            Some(v) => v,
            None => self.explicit_new_look(),
        }
    }

    /// Resolved float-zone behaviour (`BW2`): `[windows] float_mode` if set, else `"window"` in
    /// explicit modern profiles and `"session"` in Legacy.
    pub const fn effective_float_mode(&self) -> FloatMode {
        match self.windows.float_mode {
            Some(m) => m,
            None => {
                if self.explicit_new_look() {
                    FloatMode::Window
                } else {
                    FloatMode::Session
                }
            }
        }
    }

    /// Returns `true` when non-retro Modern Minimal or Liquid Glass UI mode is active.
    pub const fn is_modern(&self) -> bool {
        self.modern_mode || self.liquid_glass || self.explicit_new_look()
    }

    /// `true` when `[appearance].profile` (or `:appearance`) explicitly selects a non-Legacy look.
    pub const fn explicit_new_look(&self) -> bool {
        use crate::ui::design::AppearanceProfile as P;
        matches!(
            self.appearance.profile,
            Some(
                P::Obsidian
                    | P::Midnight
                    | P::Arctic
                    | P::Liquid
                    | P::Amber
                    | P::Synthwave
                    | P::Solarized
                    | P::Tron
            )
        )
    }

    /// Returns `true` when Frosted Glass or Liquid Glass optical mode is active.
    pub const fn is_glass(&self) -> bool {
        self.glass_mode || self.liquid_glass || matches!(self.appearance.profile, Some(crate::ui::design::AppearanceProfile::Liquid))
    }

    /// Parses a TOML configuration string into `BiltermConfig`.
    pub fn from_toml_str(toml_text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(toml_text)
    }

    /// Resolves `$XDG_CONFIG_HOME/bilterm/config.toml`, falling back to `~/.config/bilterm/config.toml`.
    pub fn default_path() -> Option<PathBuf> {
        config_path_from_env(
            std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from),
            std::env::var_os("HOME").map(PathBuf::from),
        )
    }

    /// Loads `BiltermConfig` from `path`: `Ok(None)` if the file does not exist, `Err` if it
    /// cannot be read or parsed (so callers can surface the problem instead of silently ignoring it).
    pub fn load(path: &Path) -> std::result::Result<Option<Self>, String> {
        let raw = match std::fs::read_to_string(path) {
            Ok(raw) => raw,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
        };
        let cfg = Self::from_toml_str(&raw).map_err(|e| format!("invalid {}: {e}", path.display()))?;
        cfg.keys.validate().map_err(|e| format!("invalid {}: {e}", path.display()))?;
        cfg.api.validate().map_err(|e| format!("invalid {}: {e}", path.display()))?;
        cfg.agents.watchdog.validate().map_err(|e| format!("invalid {}: {e}", path.display()))?;
        cfg.director.validate().map_err(|e| format!("invalid {}: {e}", path.display()))?;
        Ok(Some(cfg))
    }

    /// Config for a machine with no config file yet: the defaults plus the Obsidian profile.
    /// `Default` stays Legacy so existing configs and tests without `[appearance]` are unchanged.
    pub fn fresh_install() -> Self {
        let mut cfg = Self::default();
        cfg.appearance.profile = Some(crate::ui::design::AppearanceProfile::Obsidian);
        cfg
    }

    /// Loads `BiltermConfig` from `path` if it exists, or returns `BiltermConfig::default()`.
    pub fn load_or_default(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|s| Self::from_toml_str(&s).ok())
            .unwrap_or_default()
    }

    /// Builds the per-pane history persistence settings.
    pub fn history_settings(&self) -> HistorySettings {
        HistorySettings {
            enabled: self.history_enabled,
            clipboard_persist: self.clipboard_history_persist,
            max_files: self.history_max_files,
            max_entries: self.history_max_entries,
            load_limit: self.history_load_limit,
            dir: self.history_dir.clone(),
            session: self.history_session.clone(),
        }
    }

    /// Resolves the active `ThemePalette` (applying any INI/custom override if present, or
    /// the clean Modern Obsidian / Liquid Glass slate palette when `is_modern()` is active
    /// and the user has not chosen a non-default theme).
    pub fn palette(&self) -> ThemePalette {
        if let Some(custom) = &self.custom_palette_override {
            return custom.clone();
        }
        if self.explicit_new_look() && self.theme == ThemePreset::TurboBlue {
            use crate::ui::design::AppearanceProfile as P;
            let profile = self.appearance.profile.unwrap_or(P::Obsidian);
            return crate::ui::visual_style::profile_palette(profile)
                .unwrap_or_else(|| crate::ui::visual_style::modern_obsidian_palette(profile == P::Liquid));
        }
        if self.is_modern() && self.theme == ThemePreset::TurboBlue {
            return crate::ui::visual_style::modern_obsidian_palette(self.liquid_glass);
        }
        self.theme.palette()
    }

    /// Resolves the active `GlyphSet`.
    pub fn glyph_set(&self) -> GlyphSet {
        if self.is_modern() && self.glyphs == GlyphPack::Unicode {
            return crate::ui::visual_style::modern_glyph_set();
        }
        self.glyphs.glyphs()
    }

    /// Resolves the configured default `PromptAnchor`.
    pub fn resolved_prompt_anchor(&self) -> PromptAnchor {
        match self.default_prompt_anchor.trim().to_ascii_lowercase().as_str() {
            "bottom" | "bot" => PromptAnchor::Bottom,
            "float" | "floating" => PromptAnchor::Floating { y_offset: 4 },
            "split-top" | "split_top" | "splittop" | "split" => PromptAnchor::SplitTop,
            "split-bottom" | "split_bottom" | "splitbottom" | "split-bot" => {
                PromptAnchor::SplitBottom
            }
            _ => PromptAnchor::Top,
        }
    }

    /// Cycles the focal spotlight through:
    /// `Circle (Fuzzy)` -> `Ellipse (Fuzzy)` -> `Circle (Pixelated)` -> `Ellipse (Pixelated)` -> `Off`.
    pub fn cycle_spotlight(&mut self) -> &'static str {
        match (self.spotlight_mode, self.spotlight_pixelated) {
            (SpotlightMode::Off, _) => {
                self.spotlight_mode = SpotlightMode::Circle;
                self.spotlight_pixelated = false;
            }
            (SpotlightMode::Circle, false) => {
                self.spotlight_mode = SpotlightMode::Ellipse;
                self.spotlight_pixelated = false;
            }
            (SpotlightMode::Ellipse, false) => {
                self.spotlight_mode = SpotlightMode::Circle;
                self.spotlight_pixelated = true;
            }
            (SpotlightMode::Circle, true) => {
                self.spotlight_mode = SpotlightMode::Ellipse;
                self.spotlight_pixelated = true;
            }
            (SpotlightMode::Ellipse, true) => {
                self.spotlight_mode = SpotlightMode::Off;
                self.spotlight_pixelated = false;
            }
        }
        self.spotlight_mode.label(self.spotlight_pixelated)
    }

    /// Resizes the focal spotlight horizontal and vertical radii (`Alt+Shift+]` / `Alt+Shift+[` or `:spotlight +|-`).
    pub fn resize_spotlight(&mut self, delta_rx: i16, delta_ry: i16) {
        let next_rx = (i32::from(self.spotlight_rx) + i32::from(delta_rx)).clamp(4, 120) as u16;
        let next_ry = (i32::from(self.spotlight_ry) + i32::from(delta_ry)).clamp(2, 60) as u16;
        self.spotlight_rx = next_rx;
        self.spotlight_ry = next_ry;
    }

    /// Formats a human-readable status label for the current Focal Zoom state.
    pub fn focal_zoom_label(&self) -> String {
        if self.focal_zoom_mode == SpotlightMode::Off || self.focal_zoom_pct <= 100 {
            "OFF".to_string()
        } else {
            let mag = f32::from(self.focal_zoom_pct) / 100.0;
            format!(
                "{:.2}x {}",
                mag,
                self.focal_zoom_mode.label(self.focal_zoom_pixelated)
            )
        }
    }

    /// Cycles the Focal Zoom magnifying lens across smooth magnification levels:
    /// `Off` -> `1.25x` -> `1.50x` -> `2.00x` -> `3.00x` -> `Off`.
    pub fn cycle_focal_zoom(&mut self) -> String {
        if self.focal_zoom_mode == SpotlightMode::Off {
            self.focal_zoom_mode = SpotlightMode::Ellipse;
            self.focal_zoom_pct = 125;
        } else if self.focal_zoom_pct < 140 {
            self.focal_zoom_pct = 150;
        } else if self.focal_zoom_pct < 185 {
            self.focal_zoom_pct = 200;
        } else if self.focal_zoom_pct < 260 {
            self.focal_zoom_pct = 300;
        } else {
            self.focal_zoom_mode = SpotlightMode::Off;
            self.focal_zoom_pct = 150;
        }
        self.focal_zoom_label()
    }

    /// Steps the Focal Zoom magnification factor up or down (e.g. `+25%` / `-25%`).
    pub fn step_focal_zoom_level(&mut self, delta_pct: i16) {
        if self.focal_zoom_mode == SpotlightMode::Off {
            if delta_pct > 0 {
                self.focal_zoom_mode = SpotlightMode::Ellipse;
                self.focal_zoom_pct = 125;
            }
            return;
        }
        let next = i32::from(self.focal_zoom_pct) + i32::from(delta_pct);
        if next <= 100 {
            self.focal_zoom_mode = SpotlightMode::Off;
            self.focal_zoom_pct = 100;
        } else {
            self.focal_zoom_pct = next.clamp(105, 400) as u16;
        }
    }

    /// Resizes the Focal Zoom horizontal and vertical lens radii (`:focalzoom grow|shrink`).
    pub fn resize_focal_zoom(&mut self, delta_rx: i16, delta_ry: i16) {
        let next_rx = (i32::from(self.focal_zoom_rx) + i32::from(delta_rx)).clamp(4, 120) as u16;
        let next_ry = (i32::from(self.focal_zoom_ry) + i32::from(delta_ry)).clamp(2, 60) as u16;
        self.focal_zoom_rx = next_rx;
        self.focal_zoom_ry = next_ry;
    }

    /// Computes the scaled character cell pixel dimensions `(cell_width_px, cell_height_px)`
    /// clamped to `4..=64` px wide and `8..=128` px high (`FONT-01`).
    pub fn scaled_cell_dimensions_px(&self) -> (u16, u16) {
        let scale = u32::from(self.font_scale_pct.clamp(50, 300));
        let base_w = u32::from(self.cell_width_px.clamp(4, 32));
        let base_h = u32::from(self.cell_height_px.clamp(8, 64));
        let w = ((base_w * scale + 50) / 100).clamp(4, 64) as u16;
        let h = ((base_h * scale + 50) / 100).clamp(8, 128) as u16;
        (w, h)
    }

    /// Computes the effective scaled font point size (`6..=72` pt) (`FONT-01`).
    pub fn scaled_font_size_pt(&self) -> u16 {
        let scale = u32::from(self.font_scale_pct.clamp(50, 300));
        let base_pt = u32::from(self.font_size_pt.clamp(6, 72));
        ((base_pt * scale + 50) / 100).clamp(6, 72) as u16
    }

    /// Steps the font zoom scale percentage by `delta_pct` (clamped to `50..=300%`) (`FONT-01`).
    pub fn step_font_scale(&mut self, delta_pct: i16) {
        let next = (i32::from(self.font_scale_pct) + i32::from(delta_pct)).clamp(50, 300) as u16;
        self.font_scale_pct = next;
    }

    /// Resets `font_scale_pct` to `100%` (`FONT-01`).
    pub fn reset_font_scale(&mut self) {
        self.font_scale_pct = 100;
    }

    /// Interprets `val` as a point size when `val < 50` (`6..=49` pt, updating `font_scale_pct`
    /// proportionally relative to `14pt` base or updating `font_size_pt`) or as a direct percentage
    /// when `val >= 50` (`50..=300%`) (`FONT-01`).
    pub fn set_font_size_or_scale(&mut self, val: u16) {
        if val < 50 {
            let pt = val.clamp(6, 49);
            let base = self.font_size_pt.clamp(6, 72);
            self.font_scale_pct =
                ((u32::from(pt) * 100 + u32::from(base) / 2) / u32::from(base)).clamp(50, 300) as u16;
        } else {
            self.font_scale_pct = val.clamp(50, 300);
        }
    }
}

/// Parses a classic `.ini` theme file (`[theme]` / `[colors]` `key = #RRGGBB`) into a `ThemePalette` (`CFG-01`).
pub fn parse_ini_theme(ini_text: &str) -> ThemePalette {
    let mut palette = ThemePreset::TurboBlue.palette();
    for raw_line in ini_text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') || line.starts_with('[')
        {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        let val = v.trim().trim_matches('"');
        match key.as_str() {
            "name" => palette.name = val.to_string(),
            "prompt_surface_bg" | "surface_bg" => {
                if let Some(c) = parse_hex_color(val) {
                    palette.prompt_surface_bg = c;
                }
            }
            "window_frame_bg" | "frame_bg" => {
                if let Some(c) = parse_hex_color(val) {
                    palette.window_frame_bg = c;
                }
            }
            "active_border_fg" => {
                if let Some(c) = parse_hex_color(val) {
                    palette.active_border_fg = c;
                }
            }
            "inactive_border_fg" => {
                if let Some(c) = parse_hex_color(val) {
                    palette.inactive_border_fg = c;
                }
            }
            "title_fg" => {
                if let Some(c) = parse_hex_color(val) {
                    palette.title_fg = c;
                }
            }
            "crosshair_bg" => {
                if let Some(c) = parse_hex_color(val) {
                    palette.crosshair_bg = c;
                }
            }
            "oia_bg" => {
                if let Some(c) = parse_hex_color(val) {
                    palette.oia_bg = c;
                }
            }
            "shadow_fg" => {
                if let Some(c) = parse_hex_color(val) {
                    palette.shadow_fg = c;
                }
            }
            "shadow_bg" => {
                if let Some(c) = parse_hex_color(val) {
                    palette.shadow_bg = c;
                }
            }
            _ => {}
        }
    }
    palette
}

fn config_path_from_env(xdg_config_home: Option<PathBuf>, home: Option<PathBuf>) -> Option<PathBuf> {
    let base = match xdg_config_home.filter(|p| !p.as_os_str().is_empty()) {
        Some(xdg) => xdg,
        None => home?.join(".config"),
    };
    Some(base.join("bilterm").join("config.toml"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::style::Color;

    #[test]
    fn resolves_xdg_config_path_with_home_fallback() {
        assert_eq!(
            config_path_from_env(Some("/xdg".into()), Some("/home/u".into())),
            Some(std::path::PathBuf::from("/xdg/bilterm/config.toml"))
        );
        assert_eq!(
            config_path_from_env(Some("".into()), Some("/home/u".into())),
            Some(std::path::PathBuf::from("/home/u/.config/bilterm/config.toml"))
        );
        assert_eq!(config_path_from_env(None, None), None);
    }

    #[test]
    fn fresh_install_is_obsidian_but_default_stays_legacy() {
        use crate::ui::design::AppearanceProfile;
        assert_eq!(AppearanceProfile::resolve(&BiltermConfig::default()), AppearanceProfile::Legacy);
        assert_eq!(AppearanceProfile::resolve(&BiltermConfig::fresh_install()), AppearanceProfile::Obsidian);
        let parsed = BiltermConfig::from_toml_str("leader_key = \"Ctrl+A\"").unwrap();
        assert_eq!(AppearanceProfile::resolve(&parsed), AppearanceProfile::Legacy);
    }

    #[test]
    fn load_distinguishes_missing_file_from_invalid_file() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("absent.toml");
        assert!(BiltermConfig::load(&missing).unwrap().is_none());

        let valid = dir.path().join("valid.toml");
        std::fs::write(&valid, "leader_key = \"Ctrl+A\"\n").unwrap();
        assert_eq!(BiltermConfig::load(&valid).unwrap().unwrap().leader_key, "Ctrl+A");

        let invalid = dir.path().join("invalid.toml");
        std::fs::write(&invalid, "leader_key = [\n").unwrap();
        assert!(BiltermConfig::load(&invalid).is_err());
    }

    #[test]
    fn parses_toml_config_and_ini_theme_overrides() {
        let toml_src = r#"
            theme = "ibm-3279-amber"
            glyphs = "cp437"
            cursor_style = "blinking-hollow-block"
            crosshair_cursor = true
            drop_shadows = true
            show_dos_fkey_bar = true
            default_prompt_anchor = "bottom"
            default_prompt_height = 5
        "#;
        let cfg = BiltermConfig::from_toml_str(toml_src).expect("valid toml");
        assert_eq!(cfg.theme, ThemePreset::Ibm3279Amber);
        assert_eq!(cfg.glyphs, GlyphPack::Cp437);
        assert_eq!(cfg.cursor_style, CaretStyle::BlinkingHollowBlock);
        assert!(cfg.crosshair_cursor);
        assert!(cfg.drop_shadows);
        assert!(cfg.show_dos_fkey_bar);
        assert_eq!(cfg.resolved_prompt_anchor(), PromptAnchor::Bottom);
        assert_eq!(cfg.default_prompt_height, 5);

        let ini_src = r#"
            [colors]
            name = CUSTOM-BORLAND
            surface_bg = #112233
            active_border_fg = #AABBCC
        "#;
        let pal = parse_ini_theme(ini_src);
        assert_eq!(pal.name, "CUSTOM-BORLAND");
        assert_eq!(pal.prompt_surface_bg, Color::Rgb(0x11, 0x22, 0x33));
        assert_eq!(pal.active_border_fg, Color::Rgb(0xAA, 0xBB, 0xCC));
    }

    #[test]
    fn scrollback_table_is_optional_and_parses_when_present() {
        let old = BiltermConfig::from_toml_str("theme = \"ibm-mono\"\n").expect("old config");
        assert_eq!(old.scrollback, ScrollbackConfig::default());

        let cfg = BiltermConfig::from_toml_str(
            "[scrollback]\nmemory_budget = \"25%\"\nmax_lines = 1000000\nlow_memory_pct = 5\n",
        )
        .expect("scrollback config");
        use crate::vt::scrollback::{LineLimit, MemoryBudget};
        assert_eq!(cfg.scrollback.memory_budget, MemoryBudget::Percent(25));
        assert_eq!(cfg.scrollback.max_lines, LineLimit::Fixed(1_000_000));
        assert_eq!(cfg.scrollback.low_memory_pct, 5);
        assert_eq!(cfg.scrollback.min_lines, 2_000);
    }
}
