//! PRISM Terminal - Real 2-Pass wgpu Vulkan + glyphon 0.5 Implementation
//!
//! Pure Rust native Linux/Wayland terminal with 3D beveled glass slab UI.
//! 2-pass wgpu renderer: Pass 1 (offscreen 2D terminal), Pass 2 (3D scene with Fresnel glass + HUD).
//! Full PTY, keyboard/mouse input, animated carousel layouts (Orbit3D, Flip3D, Grid).
//!
//! Stage 1 foundation modules: i18n, config, touch, selection.
//! Stage 2 will wire these into Pass 1, Pass 2, and main.rs.

pub mod config;
pub mod hud;
pub mod i18n;
pub mod layout;
pub mod mesh;
pub mod panel_cache;
pub mod panel_pass;
pub mod picking;
pub mod pty;
pub mod scene_pass;
pub mod selection;
pub mod settings_panel;
pub mod theme;
pub mod touch;
pub mod workspace;

pub use config::{parse_cli_args, CliArgs, PrismConfig};
pub use i18n::{detect_language, detect_system_language, help_rows, tr, Lang, TextKey};
pub use layout::{compute_focus_transform, LayoutEngine, PanelTransform, ViewMode};
pub use mesh::{build_beveled_slab, Vertex};
pub use panel_pass::{
    compute_terminal_grid, compute_terminal_grid_with_line_height, default_cell_metrics,
    default_cell_metrics_with_line_height, PanelHeaderInfo, PanelOverlay, PanelRenderCache,
    PanelRenderer, PanelThemeStyle,
};
pub use pty::{SearchMatch, TerminalCell, TerminalSession, TerminalSnapshot};
pub use scene_pass::{
    context_menu_rect, hud_buttons_for_viewport, panel_model_matrix, pick_context_menu_index,
    pick_context_menu_item, pick_hud_button_in_viewport, pick_panel, pick_panel_uv, pick_tab_index,
    pick_tab_index_for_size, ContextMenuAction, ContextMenuView, GlassUniforms, HudAction,
    HudButton, HudInfo, PanelDrawItem, ScenePass, SearchBarView,
};
pub use selection::{
    extract_selected_text, select_line_at, select_word_at, shell_quote_path, url_at_cell,
    uv_to_cell, CellMetrics, GridPoint, TextSelection,
};
pub use settings_panel::{
    append_settings_panel_overlay, discover_monospace_fonts, font_family_options,
    is_point_in_settings_panel, pick_settings_action, pick_settings_slider_drag,
    settings_panel_rect, SettingsAction, SettingsPanelView,
};
pub use theme::{
    accent_rgb_f32, accent_rgb_u8, default_themes_dir, format_hex_rgb, hex_to_rgb_f32,
    list_available_themes, load_theme_from_path, parse_hex_rgb, parse_theme_toml, resolve_theme,
    rgb_u8_to_f32, save_theme_to_path, AnsiPalette, AnsiPalettePatch, ColorSchemeMode,
    GlassSettings, GlassSettingsPatch, ThemePatch, ThemeProfile, UiColors, UiColorsPatch,
    BUILTIN_THEME_NAMES,
};
pub use touch::{OrbitInertia, TouchGesture, TouchManager};
pub use workspace::{Panel, Tab, Workspace};
