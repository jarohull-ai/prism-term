//! Bottom HUD Bar, Help Modal, Search Bar & Frosted Glass Context Menu
//!
//! Layout calculation, hit-testing, quad generation, and glyphon 0.5 text preparation
//! for the 2D screen-space overlay rendered on top of the 3D glass scene.

use crate::i18n::{self, Lang, TextKey};
use crate::layout::ViewMode;
use crate::panel_pass::{push_quad, QuadVertex};
use crate::settings_panel::{
    append_settings_panel_overlay, settings_panel_rect, SettingsPanelView,
};
use crate::theme::{rgb_u8_to_f32, ColorSchemeMode, ThemeProfile};
use glyphon::{
    Attrs, Buffer as GlyphonBuffer, Color as GlyphonColor, Family, FontSystem, Metrics, Resolution,
    Shaping, SwashCache, TextArea, TextAtlas, TextBounds, TextRenderer, Wrap,
};

pub const HUD_BAR_HEIGHT: f32 = 36.0;
pub const HUD_BOTTOM_MARGIN: f32 = 8.0;
pub const HUD_SIDE_MARGIN: f32 = 12.0;
pub const HUD_TOUCH_HIT_HEIGHT: f32 = 44.0;
pub const CONTEXT_MENU_ROW_HEIGHT: f32 = 30.0;
pub const CONTEXT_MENU_PAD_Y: f32 = 8.0;
pub const SEARCH_BAR_HEIGHT: f32 = 34.0;

/// Clickable action triggered by a bottom HUD glass pill button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HudAction {
    Orbit,
    Flip,
    Grid,
    Focus,
    NewPanel,
    NewTab,
    CycleLanguage,
    ToggleHelp,
    ToggleSettings,
}

/// Screen-space geometry and label for one clickable HUD pill button.
#[derive(Debug, Clone, PartialEq)]
pub struct HudButton {
    pub action: HudAction,
    pub label: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Bottom HUD bar information rendered over the 3D scene.
pub struct HudInfo<'a> {
    pub view_mode: ViewMode,
    pub active_path: &'a str,
    pub git_branch: Option<&'a str>,
    pub glass_density: f32,
    pub font_size: f32,
    pub accent_rgb: [f32; 3],
    pub toast: Option<&'a str>,
    pub lang: Lang,
}

/// Action triggered by an item in the frosted glass RMB context menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextMenuAction {
    Copy,
    Paste,
    Search,
    NewTab,
    NewPanel,
    ToggleFocus,
    CloseTab,
}

/// View state for the frosted glass context menu overlay.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContextMenuView {
    pub x: f32,
    pub y: f32,
    pub hovered_idx: Option<usize>,
}

/// View state for the frosted glass scrollback search bar rendered above the bottom HUD.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchBarView<'a> {
    pub query: &'a str,
    pub match_count: usize,
    pub active_match: usize,
}

const CONTEXT_MENU_ITEMS: [(ContextMenuAction, TextKey); 7] = [
    (ContextMenuAction::Copy, TextKey::MenuCopy),
    (ContextMenuAction::Paste, TextKey::MenuPaste),
    (ContextMenuAction::Search, TextKey::MenuSearch),
    (ContextMenuAction::NewTab, TextKey::MenuNewTab),
    (ContextMenuAction::NewPanel, TextKey::MenuNewPanel),
    (ContextMenuAction::ToggleFocus, TextKey::MenuToggleFocus),
    (ContextMenuAction::CloseTab, TextKey::MenuCloseTab),
];

/// Compute the clamped screen-space rectangle `(x, y, w, h)` for the glass context menu.
pub fn context_menu_rect(
    anchor_x: f32,
    anchor_y: f32,
    viewport_w: u32,
    viewport_h: u32,
    lang: Lang,
) -> (f32, f32, f32, f32) {
    let vw = viewport_w.max(1) as f32;
    let vh = viewport_h.max(1) as f32;
    let max_chars = CONTEXT_MENU_ITEMS
        .iter()
        .map(|(_, key)| i18n::tr(lang, *key).chars().count())
        .max()
        .unwrap_or(14);
    let w = ((max_chars as f32) * 8.0 + 36.0)
        .clamp(184.0, 320.0)
        .min((vw - 16.0).max(120.0));
    let h = (CONTEXT_MENU_ITEMS.len() as f32) * CONTEXT_MENU_ROW_HEIGHT + 2.0 * CONTEXT_MENU_PAD_Y;
    let max_x = (vw - w - 8.0).max(8.0);
    let max_y = (vh - HUD_BAR_HEIGHT - HUD_BOTTOM_MARGIN - h - 6.0).max(8.0);
    let x = anchor_x.clamp(8.0, max_x);
    let y = anchor_y.clamp(8.0, max_y);
    (x, y, w, h)
}

/// Hit-test a screen-space coordinate `(x, y)` against the context menu rows, returning row index.
pub fn pick_context_menu_index(
    menu: &ContextMenuView,
    viewport_w: u32,
    viewport_h: u32,
    lang: Lang,
    x: f32,
    y: f32,
) -> Option<usize> {
    let (mx, my, mw, mh) = context_menu_rect(menu.x, menu.y, viewport_w, viewport_h, lang);
    if x < mx || x > mx + mw || y < my || y > my + mh {
        return None;
    }
    let rel_y = y - (my + CONTEXT_MENU_PAD_Y);
    if rel_y < 0.0 {
        return None;
    }
    let idx = (rel_y / CONTEXT_MENU_ROW_HEIGHT).floor() as usize;
    if idx < CONTEXT_MENU_ITEMS.len() {
        Some(idx)
    } else {
        None
    }
}

/// Hit-test a screen-space coordinate `(x, y)` against the glass context menu items.
pub fn pick_context_menu_item(
    menu: &ContextMenuView,
    viewport_w: u32,
    viewport_h: u32,
    lang: Lang,
    x: f32,
    y: f32,
) -> Option<ContextMenuAction> {
    pick_context_menu_index(menu, viewport_w, viewport_h, lang, x, y)
        .map(|idx| CONTEXT_MENU_ITEMS[idx].0)
}

/// Compute layout rectangles for all 9 localized clickable bottom HUD pill buttons.
/// Pill widths are computed dynamically from character count so EN/PL/DE/ES/FR labels never clip or overlap.
pub fn hud_buttons_for_viewport(viewport_w: u32, viewport_h: u32, lang: Lang) -> Vec<HudButton> {
    let vw_f = viewport_w.max(1) as f32;
    let vh_f = viewport_h.max(1) as f32;
    let hud_y = (vh_f - HUD_BAR_HEIGHT - HUD_BOTTOM_MARGIN).max(0.0);
    let hud_w = (vw_f - 2.0 * HUD_SIDE_MARGIN).max(120.0);

    let specs: [(HudAction, String); 9] = [
        (
            HudAction::Orbit,
            format!("F1 {}", i18n::tr(lang, TextKey::HudOrbit)),
        ),
        (
            HudAction::Flip,
            format!("F2 {}", i18n::tr(lang, TextKey::HudFlip)),
        ),
        (
            HudAction::Grid,
            format!("F3 {}", i18n::tr(lang, TextKey::HudGrid)),
        ),
        (
            HudAction::Focus,
            format!("F4 {}", i18n::tr(lang, TextKey::HudFocus)),
        ),
        (
            HudAction::NewPanel,
            format!("+ {}", i18n::tr(lang, TextKey::HudNewPanel)),
        ),
        (
            HudAction::NewTab,
            format!("+ {}", i18n::tr(lang, TextKey::HudNewTab)),
        ),
        (HudAction::CycleLanguage, format!("[{}]", lang.badge())),
        (
            HudAction::ToggleHelp,
            format!("? {}", i18n::tr(lang, TextKey::HudHelp)),
        ),
        (
            HudAction::ToggleSettings,
            i18n::tr(lang, TextKey::HudSettings).to_string(),
        ),
    ];

    let base_widths: Vec<f32> = specs
        .iter()
        .map(|(_, label)| ((label.chars().count() as f32) * 7.6 + 20.0).max(46.0))
        .collect();

    let gap = 6.0_f32;
    let group_gap = 6.0_f32;
    let pad_x = 8.0_f32;
    let total_gaps = gap * (specs.len() as f32 - 1.0) + 2.0 * group_gap;
    let base_total_w: f32 = base_widths.iter().sum();
    let avail_for_pills = (hud_w - 2.0 * pad_x - total_gaps).max(160.0);
    let scale = (avail_for_pills / base_total_w).min(1.0);

    let pill_h = 24.0_f32;
    let pill_y = hud_y + (HUD_BAR_HEIGHT - pill_h) * 0.5;
    let mut x = HUD_SIDE_MARGIN + pad_x;
    let mut buttons = Vec::with_capacity(specs.len());

    for (idx, ((action, label), base_w)) in specs.into_iter().zip(base_widths).enumerate() {
        if idx == 4 || idx == 6 {
            x += group_gap;
        }
        let w = (base_w * scale).max(18.0);
        buttons.push(HudButton {
            action,
            label,
            x,
            y: pill_y,
            w,
            h: pill_h,
        });
        x += w + gap;
    }
    buttons
}

/// Hit-test a screen-space pixel coordinate `(x, y)` against the bottom HUD pill buttons.
/// Uses a touch-friendly vertical hit zone (`>= 44.0px` from bottom viewport edge).
pub fn pick_hud_button_in_viewport(
    viewport_w: u32,
    viewport_h: u32,
    lang: Lang,
    x: f32,
    y: f32,
) -> Option<HudAction> {
    let vh_f = viewport_h.max(1) as f32;
    let touch_hit_top = (vh_f - HUD_TOUCH_HIT_HEIGHT).max(0.0);
    if y < touch_hit_top || y > vh_f {
        return None;
    }
    for btn in hud_buttons_for_viewport(viewport_w, viewport_h, lang) {
        if x >= btn.x && x <= btn.x + btn.w {
            return Some(btn.action);
        }
    }
    None
}

/// Compute the centered frosted-glass help modal rectangle `(x, y, w, h)` above the HUD bar,
/// sized dynamically from `i18n::help_rows(lang)` so German/Polish/French/Spanish rows never clip.
pub fn help_modal_rect(viewport_w: u32, viewport_h: u32, lang: Lang) -> (f32, f32, f32, f32) {
    let vw = viewport_w.max(1) as f32;
    let vh = viewport_h.max(1) as f32;
    let usable_h = (vh - HUD_BAR_HEIGHT - HUD_BOTTOM_MARGIN).max(160.0);

    let rows = i18n::help_rows(lang);
    let max_key_chars = rows
        .iter()
        .map(|(k, _)| k.chars().count())
        .max()
        .unwrap_or(18);
    let max_desc_chars = rows
        .iter()
        .map(|(_, d)| d.chars().count())
        .max()
        .unwrap_or(32);
    let key_col_chars = max_key_chars + 3;
    let total_chars = key_col_chars + max_desc_chars;
    let desired_w = ((total_chars as f32) * 7.8 + 56.0).clamp(660.0, 920.0);

    let row_h = 21.0_f32;
    let desired_h = (64.0 + (rows.len() as f32) * row_h + 14.0).clamp(380.0, 620.0);

    let w = desired_w.min((vw - 32.0).max(240.0));
    let h = desired_h.min((usable_h - 20.0).max(200.0));
    let x = ((vw - w) * 0.5).max(8.0);
    let y = ((usable_h - h) * 0.5).max(10.0);
    (x, y, w, h)
}

/// Compact a filesystem path for the bottom-right HUD status readout.
fn compact_path_label(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return "/".to_string();
    }
    let parts: Vec<&str> = trimmed.split('/').filter(|s| !s.is_empty()).collect();
    if parts.len() <= 2 {
        return path.to_string();
    }
    format!("…/{}/{}", parts[parts.len() - 2], parts[parts.len() - 1])
}

/// GPU overlay resources borrowed from `ScenePass` for preparing the 2D HUD & modal overlays.
pub(crate) struct HudOverlayGpu<'a> {
    pub quad_buffer: &'a mut wgpu::Buffer,
    pub quad_capacity: &'a mut usize,
    pub font_system: &'a mut FontSystem,
    pub swash_cache: &'a mut SwashCache,
    pub text_atlas: &'a mut TextAtlas,
    pub text_renderer: &'a mut TextRenderer,
}

/// Build all 2D overlay quads (help modal, search bar, settings panel, bottom HUD bar + 9 pills, toast, context menu),
/// upload the vertex buffer, and prepare glyphon 0.5 text buffers. Returns the vertex count to draw.
#[allow(clippy::too_many_arguments)]
pub(crate) fn prepare_hud_overlay(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    gpu: HudOverlayGpu<'_>,
    viewport_size: (u32, u32),
    theme: &ThemeProfile,
    window_opacity: f32,
    reduced_transparency: bool,
    hud: &HudInfo<'_>,
    show_help: bool,
    context_menu: Option<&ContextMenuView>,
    search_bar: Option<&SearchBarView<'_>>,
    settings_panel: Option<&SettingsPanelView<'_>>,
) -> Result<u32, String> {
    let (vw, vh) = viewport_size;
    let settings_open = settings_panel.is_some();
    let vw_f = vw as f32;
    let vh_f = vh as f32;
    let hud_y = (vh_f - HUD_BAR_HEIGHT - HUD_BOTTOM_MARGIN).max(0.0);
    let hud_w = (vw_f - 2.0 * HUD_SIDE_MARGIN).max(120.0);
    let accent = hud.accent_rgb;
    let lang = hud.lang;

    let win_opacity = if window_opacity.is_finite() {
        window_opacity.clamp(0.35, 1.0)
    } else {
        theme.glass.window_opacity.clamp(0.35, 1.0)
    };
    let surface_alpha = |base: f32| -> f32 {
        let opaque_adj = if reduced_transparency {
            base.max(0.95)
        } else {
            base
        };
        (opaque_adj * win_opacity).clamp(0.0, 1.0)
    };
    let line_alpha = |base: f32| -> f32 { (base * win_opacity).clamp(0.0, 1.0) };

    let is_light = theme.mode == ColorSchemeMode::Light;
    let bg_rgb = rgb_u8_to_f32(theme.ui.background);
    let fg_u8 = theme.ui.foreground;
    let bg_u8 = theme.ui.background;
    let border_boost = theme.glass.border_brightness.clamp(0.0, 2.0);
    let raw_active_border = rgb_u8_to_f32(theme.ui.active_panel_border);
    let raw_inactive_border = rgb_u8_to_f32(theme.ui.inactive_panel_border);
    let active_border = [
        (raw_active_border[0] * border_boost).min(1.0),
        (raw_active_border[1] * border_boost).min(1.0),
        (raw_active_border[2] * border_boost).min(1.0),
    ];
    let inactive_border = [
        (raw_inactive_border[0] * border_boost).min(1.0),
        (raw_inactive_border[1] * border_boost).min(1.0),
        (raw_inactive_border[2] * border_boost).min(1.0),
    ];
    let active_tab_rgb = rgb_u8_to_f32(theme.ui.active_tab);

    let card_bg = if is_light {
        [
            (bg_rgb[0] * 0.95).clamp(0.0, 1.0),
            (bg_rgb[1] * 0.95).clamp(0.0, 1.0),
            (bg_rgb[2] * 0.97).clamp(0.0, 1.0),
        ]
    } else {
        [
            (bg_rgb[0] * 0.85 + 0.010).clamp(0.0, 1.0),
            (bg_rgb[1] * 0.85 + 0.018).clamp(0.0, 1.0),
            (bg_rgb[2] * 0.85 + 0.032).clamp(0.0, 1.0),
        ]
    };

    let mut hud_quads: Vec<QuadVertex> = Vec::with_capacity(320);

    // Optional centered frosted dark-glass Shortcuts Help Modal
    let help_rows = i18n::help_rows(lang);
    let help_row_h = 21.0_f32;
    let modal_rect = if show_help {
        let (mx, my, mw, mh) = help_modal_rect(vw, vh, lang);

        // Dimmed backdrop over the 3D scene above the bottom HUD bar
        push_quad(
            &mut hud_quads,
            0.0,
            0.0,
            vw_f,
            hud_y,
            if is_light {
                [0.08, 0.11, 0.16, line_alpha(0.36)]
            } else {
                [0.006, 0.012, 0.022, line_alpha(0.62)]
            },
        );

        // Frosted glass modal card body
        push_quad(
            &mut hud_quads,
            mx,
            my,
            mw,
            mh,
            [card_bg[0], card_bg[1], card_bg[2], surface_alpha(0.94)],
        );

        // Crisp 2px top accent bar
        push_quad(
            &mut hud_quads,
            mx,
            my,
            mw,
            2.0,
            [accent[0], accent[1], accent[2], line_alpha(0.98)],
        );

        // Subtle 1px left, right, bottom glass border tinted by active_panel_border
        let border_col = [
            active_border[0],
            active_border[1],
            active_border[2],
            line_alpha(if reduced_transparency { 0.72 } else { 0.42 }),
        ];
        push_quad(&mut hud_quads, mx, my + 2.0, 1.0, mh - 2.0, border_col);
        push_quad(
            &mut hud_quads,
            mx + mw - 1.0,
            my + 2.0,
            1.0,
            mh - 2.0,
            border_col,
        );
        push_quad(&mut hud_quads, mx, my + mh - 1.0, mw, 1.0, border_col);

        // Header separator line
        push_quad(
            &mut hud_quads,
            mx + 16.0,
            my + 46.0,
            (mw - 32.0).max(20.0),
            1.0,
            [accent[0], accent[1], accent[2], line_alpha(0.35)],
        );

        // Subtle alternating row stripes for scannable localized shortcut table
        let stripe_col = if is_light {
            [
                (bg_rgb[0] * 0.88).clamp(0.0, 1.0),
                (bg_rgb[1] * 0.88).clamp(0.0, 1.0),
                (bg_rgb[2] * 0.90).clamp(0.0, 1.0),
                line_alpha(0.42),
            ]
        } else {
            [
                (card_bg[0] + 0.028).min(1.0),
                (card_bg[1] + 0.042).min(1.0),
                (card_bg[2] + 0.068).min(1.0),
                line_alpha(0.34),
            ]
        };
        for row_idx in (0..help_rows.len()).step_by(2) {
            let ry = my + 56.0 + (row_idx as f32) * help_row_h;
            if ry + help_row_h - 2.0 < my + mh - 8.0 {
                push_quad(
                    &mut hud_quads,
                    mx + 14.0,
                    ry,
                    (mw - 28.0).max(20.0),
                    help_row_h - 1.0,
                    stripe_col,
                );
            }
        }

        Some((mx, my, mw, mh))
    } else {
        None
    };

    // Optional Glass Search Bar right above bottom HUD
    let search_rect = search_bar.map(|_| {
        let sx = HUD_SIDE_MARGIN;
        let sy = (hud_y - SEARCH_BAR_HEIGHT - 6.0).max(8.0);
        let sw = hud_w;
        let sh = SEARCH_BAR_HEIGHT;

        push_quad(
            &mut hud_quads,
            sx,
            sy,
            sw,
            sh,
            [card_bg[0], card_bg[1], card_bg[2], surface_alpha(0.92)],
        );
        push_quad(
            &mut hud_quads,
            sx,
            sy,
            sw,
            2.0,
            [accent[0], accent[1], accent[2], line_alpha(0.95)],
        );
        let border_col = [
            active_border[0],
            active_border[1],
            active_border[2],
            line_alpha(if reduced_transparency { 0.68 } else { 0.40 }),
        ];
        push_quad(&mut hud_quads, sx, sy + 2.0, 1.0, sh - 2.0, border_col);
        push_quad(
            &mut hud_quads,
            sx + sw - 1.0,
            sy + 2.0,
            1.0,
            sh - 2.0,
            border_col,
        );
        push_quad(&mut hud_quads, sx, sy + sh - 1.0, sw, 1.0, border_col);
        (sx, sy, sw, sh)
    });

    // Optional Centered Frosted-Glass Settings Panel (dimmed backdrop + glass card + controls)
    let settings_texts = settings_panel.map(|sp_view| {
        append_settings_panel_overlay(
            &mut hud_quads,
            sp_view,
            vw,
            vh,
            accent,
            win_opacity,
            reduced_transparency,
        )
    });

    // Subtle translucent bottom HUD bar background (36px tall)
    push_quad(
        &mut hud_quads,
        HUD_SIDE_MARGIN,
        hud_y,
        hud_w,
        HUD_BAR_HEIGHT,
        [card_bg[0], card_bg[1], card_bg[2], surface_alpha(0.80)],
    );
    // Crisp 1.5px top border hairline on HUD bar matching active theme
    push_quad(
        &mut hud_quads,
        HUD_SIDE_MARGIN,
        hud_y,
        hud_w,
        1.5,
        [
            active_border[0],
            active_border[1],
            active_border[2],
            line_alpha(if reduced_transparency { 0.90 } else { 0.68 }),
        ],
    );

    // 9 localized clickable glass pill buttons
    let hud_buttons = hud_buttons_for_viewport(vw, vh, lang);
    for btn in &hud_buttons {
        let is_pill_active = match btn.action {
            HudAction::Orbit => hud.view_mode == ViewMode::Orbit3D,
            HudAction::Flip => hud.view_mode == ViewMode::Flip3D,
            HudAction::Grid => hud.view_mode == ViewMode::Grid,
            HudAction::Focus => hud.view_mode == ViewMode::Focus,
            HudAction::ToggleHelp => show_help,
            HudAction::ToggleSettings => settings_open,
            HudAction::NewPanel | HudAction::NewTab | HudAction::CycleLanguage => false,
        };

        if is_pill_active {
            // Active theme pill fill + bright 2px top border
            let pill_fill = if is_light {
                [
                    active_tab_rgb[0],
                    active_tab_rgb[1],
                    active_tab_rgb[2],
                    surface_alpha(0.28),
                ]
            } else {
                [
                    active_tab_rgb[0] * 0.36,
                    active_tab_rgb[1] * 0.36,
                    active_tab_rgb[2] * 0.36,
                    surface_alpha(0.78),
                ]
            };
            push_quad(&mut hud_quads, btn.x, btn.y, btn.w, btn.h, pill_fill);
            push_quad(
                &mut hud_quads,
                btn.x,
                btn.y,
                btn.w,
                2.0,
                [accent[0], accent[1], accent[2], line_alpha(0.98)],
            );
            push_quad(
                &mut hud_quads,
                btn.x,
                btn.y + btn.h - 1.0,
                btn.w,
                1.0,
                [
                    active_border[0] * 0.75,
                    active_border[1] * 0.75,
                    active_border[2] * 0.75,
                    line_alpha(0.50),
                ],
            );
        } else {
            // Translucent smoked glass pill + subtle inactive border top edge
            let inactive_fill = if is_light {
                [
                    (bg_rgb[0] * 0.88).clamp(0.0, 1.0),
                    (bg_rgb[1] * 0.88).clamp(0.0, 1.0),
                    (bg_rgb[2] * 0.90).clamp(0.0, 1.0),
                    surface_alpha(0.72),
                ]
            } else {
                [
                    (card_bg[0] + 0.045).min(1.0),
                    (card_bg[1] + 0.062).min(1.0),
                    (card_bg[2] + 0.095).min(1.0),
                    surface_alpha(0.58),
                ]
            };
            push_quad(&mut hud_quads, btn.x, btn.y, btn.w, btn.h, inactive_fill);
            push_quad(
                &mut hud_quads,
                btn.x,
                btn.y,
                btn.w,
                1.0,
                [
                    inactive_border[0],
                    inactive_border[1],
                    inactive_border[2],
                    line_alpha(if reduced_transparency { 0.65 } else { 0.36 }),
                ],
            );
        }
    }

    // Right-side compact status / temporary 2-second toast area
    let pills_right_x = hud_buttons
        .last()
        .map(|b| b.x + b.w)
        .unwrap_or(HUD_SIDE_MARGIN + 8.0);
    let status_left = pills_right_x + 14.0;
    let status_right = HUD_SIDE_MARGIN + hud_w - 16.0;
    let status_avail_w = (status_right - status_left).max(0.0);

    if let Some(toast_msg) = hud.toast {
        if status_avail_w > 60.0 {
            let toast_w = ((toast_msg.chars().count() as f32) * 7.8 + 22.0)
                .min(status_avail_w)
                .max(60.0);
            let toast_x = status_right - toast_w;
            let toast_y = hud_y + 6.0;
            push_quad(
                &mut hud_quads,
                toast_x,
                toast_y,
                toast_w,
                24.0,
                [
                    accent[0] * 0.34,
                    accent[1] * 0.34,
                    accent[2] * 0.34,
                    surface_alpha(0.78),
                ],
            );
            push_quad(
                &mut hud_quads,
                toast_x,
                toast_y,
                toast_w,
                1.5,
                [accent[0], accent[1], accent[2], line_alpha(0.95)],
            );
        }
    }

    // Optional Frosted Glass Context Menu (rendered on top of everything)
    let menu_rect = context_menu.map(|menu| {
        let (cx, cy, cw, ch) = context_menu_rect(menu.x, menu.y, vw, vh, lang);
        // Frosted glass card
        push_quad(
            &mut hud_quads,
            cx,
            cy,
            cw,
            ch,
            [card_bg[0], card_bg[1], card_bg[2], surface_alpha(0.95)],
        );
        // Crisp 2px accent top bar
        push_quad(
            &mut hud_quads,
            cx,
            cy,
            cw,
            2.0,
            [accent[0], accent[1], accent[2], line_alpha(0.98)],
        );
        // 1px glass border matching active_panel_border
        let border_col = [
            active_border[0],
            active_border[1],
            active_border[2],
            line_alpha(if reduced_transparency { 0.72 } else { 0.42 }),
        ];
        push_quad(&mut hud_quads, cx, cy + 2.0, 1.0, ch - 2.0, border_col);
        push_quad(
            &mut hud_quads,
            cx + cw - 1.0,
            cy + 2.0,
            1.0,
            ch - 2.0,
            border_col,
        );
        push_quad(&mut hud_quads, cx, cy + ch - 1.0, cw, 1.0, border_col);

        // Hovered row highlight
        if let Some(h_idx) = menu.hovered_idx {
            if h_idx < CONTEXT_MENU_ITEMS.len() {
                let ry = cy + CONTEXT_MENU_PAD_Y + (h_idx as f32) * CONTEXT_MENU_ROW_HEIGHT;
                push_quad(
                    &mut hud_quads,
                    cx + 4.0,
                    ry + 1.0,
                    (cw - 8.0).max(20.0),
                    CONTEXT_MENU_ROW_HEIGHT - 2.0,
                    [
                        accent[0] * 0.36,
                        accent[1] * 0.36,
                        accent[2] * 0.36,
                        surface_alpha(0.76),
                    ],
                );
            }
        }

        // Subtle section dividers (after Search and before CloseTab)
        for sep_idx in [3usize, 6usize] {
            let sy = cy + CONTEXT_MENU_PAD_Y + (sep_idx as f32) * CONTEXT_MENU_ROW_HEIGHT;
            push_quad(
                &mut hud_quads,
                cx + 10.0,
                sy,
                (cw - 20.0).max(16.0),
                1.0,
                [
                    inactive_border[0],
                    inactive_border[1],
                    inactive_border[2],
                    line_alpha(0.45),
                ],
            );
        }

        (cx, cy, cw, ch, menu.hovered_idx)
    });

    // Grow HUD quad buffer if needed and upload
    if hud_quads.len() > *gpu.quad_capacity {
        let new_cap = hud_quads.len().next_power_of_two();
        *gpu.quad_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("hud_quad_vertices"),
            size: (new_cap * std::mem::size_of::<QuadVertex>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        *gpu.quad_capacity = new_cap;
    }
    if !hud_quads.is_empty() {
        queue.write_buffer(gpu.quad_buffer, 0, bytemuck::cast_slice(&hud_quads));
    }

    // Prepare glyphon 0.5 text buffers for all pills, status/toast, search bar, help modal, and context menu
    let accent_glyphon = GlyphonColor::rgb(
        (accent[0].clamp(0.0, 1.0) * 255.0) as u8,
        (accent[1].clamp(0.0, 1.0) * 255.0) as u8,
        (accent[2].clamp(0.0, 1.0) * 255.0) as u8,
    );
    let fg_primary = GlyphonColor::rgb(fg_u8.0, fg_u8.1, fg_u8.2);
    let fg_muted = GlyphonColor::rgb(
        (fg_u8.0 as f32 * 0.80 + bg_u8.0 as f32 * 0.20).round() as u8,
        (fg_u8.1 as f32 * 0.80 + bg_u8.1 as f32 * 0.20).round() as u8,
        (fg_u8.2 as f32 * 0.80 + bg_u8.2 as f32 * 0.20).round() as u8,
    );
    let fg_subtle = GlyphonColor::rgb(
        (fg_u8.0 as f32 * 0.64 + bg_u8.0 as f32 * 0.36).round() as u8,
        (fg_u8.1 as f32 * 0.64 + bg_u8.1 as f32 * 0.36).round() as u8,
        (fg_u8.2 as f32 * 0.64 + bg_u8.2 as f32 * 0.36).round() as u8,
    );

    let mut pill_buffers: Vec<(GlyphonBuffer, HudButton)> = Vec::with_capacity(hud_buttons.len());
    for btn in &hud_buttons {
        let is_pill_active = match btn.action {
            HudAction::Orbit => hud.view_mode == ViewMode::Orbit3D,
            HudAction::Flip => hud.view_mode == ViewMode::Flip3D,
            HudAction::Grid => hud.view_mode == ViewMode::Grid,
            HudAction::Focus => hud.view_mode == ViewMode::Focus,
            HudAction::ToggleHelp => show_help,
            HudAction::ToggleSettings => settings_open,
            HudAction::NewPanel | HudAction::NewTab | HudAction::CycleLanguage => false,
        };
        let mut buf = GlyphonBuffer::new(gpu.font_system, Metrics::new(12.0, 16.0));
        buf.set_wrap(gpu.font_system, Wrap::None);
        buf.set_size(gpu.font_system, (btn.w - 6.0).max(16.0), 18.0);
        buf.set_text(
            gpu.font_system,
            &btn.label,
            Attrs::new()
                .family(Family::Monospace)
                .color(if is_pill_active { fg_primary } else { fg_muted }),
            Shaping::Advanced,
        );
        buf.shape_until_scroll(gpu.font_system);
        pill_buffers.push((buf, btn.clone()));
    }

    let status_buf_and_x = if status_avail_w > 60.0 {
        let (status_text, status_color, text_x) = if let Some(toast_msg) = hud.toast {
            let toast_w = ((toast_msg.chars().count() as f32) * 7.8 + 22.0)
                .min(status_avail_w)
                .max(60.0);
            let toast_x = status_right - toast_w + 10.0;
            (toast_msg.to_string(), fg_primary, toast_x)
        } else {
            let compact_dir = compact_path_label(hud.active_path);
            let branch_part = hud
                .git_branch
                .map(|b| format!(" · {}", b))
                .unwrap_or_default();
            let glass_pct = (hud.glass_density * 100.0).round() as u32;
            let font_str = if (hud.font_size - hud.font_size.round()).abs() < 0.05 {
                format!("{:.0}px", hud.font_size)
            } else {
                format!("{:.1}px", hud.font_size)
            };
            let text = format!(
                "{}{} · {}% · {}",
                compact_dir, branch_part, glass_pct, font_str
            );
            let est_w = (text.chars().count() as f32) * 7.4;
            let aligned_x = (status_right - est_w).max(status_left);
            (text, fg_muted, aligned_x)
        };

        let mut sbuf = GlyphonBuffer::new(gpu.font_system, Metrics::new(12.5, 17.0));
        sbuf.set_wrap(gpu.font_system, Wrap::None);
        sbuf.set_size(gpu.font_system, status_avail_w, 20.0);
        sbuf.set_text(
            gpu.font_system,
            &status_text,
            Attrs::new().family(Family::Monospace).color(status_color),
            Shaping::Advanced,
        );
        sbuf.shape_until_scroll(gpu.font_system);
        Some((sbuf, text_x))
    } else {
        None
    };

    // Optional localized Help modal text buffers
    let help_buffers = modal_rect.map(|(mx, my, mw, mh)| {
        let mut title_buf = GlyphonBuffer::new(gpu.font_system, Metrics::new(15.5, 22.0));
        title_buf.set_wrap(gpu.font_system, Wrap::None);
        title_buf.set_size(gpu.font_system, (mw - 36.0).max(80.0), 26.0);
        title_buf.set_text(
            gpu.font_system,
            i18n::tr(lang, TextKey::HelpTitle),
            Attrs::new().family(Family::Monospace).color(fg_primary),
            Shaping::Advanced,
        );
        title_buf.shape_until_scroll(gpu.font_system);

        let mut hint_buf = GlyphonBuffer::new(gpu.font_system, Metrics::new(11.5, 16.0));
        hint_buf.set_wrap(gpu.font_system, Wrap::None);
        hint_buf.set_size(gpu.font_system, (mw - 36.0).max(80.0), 20.0);
        hint_buf.set_text(
            gpu.font_system,
            i18n::tr(lang, TextKey::HelpCloseHint),
            Attrs::new().family(Family::Monospace).color(fg_subtle),
            Shaping::Advanced,
        );
        hint_buf.shape_until_scroll(gpu.font_system);

        let max_key_chars = help_rows
            .iter()
            .map(|(k, _)| k.chars().count())
            .max()
            .unwrap_or(18);
        let key_col_chars = max_key_chars + 3;

        let mut rich_spans: Vec<(String, GlyphonColor)> = Vec::with_capacity(help_rows.len() * 3);
        for (idx, &(keys, desc)) in help_rows.iter().enumerate() {
            if idx > 0 {
                rich_spans.push(("\n".to_string(), fg_primary));
            }
            let pad_len = key_col_chars.saturating_sub(keys.chars().count());
            let padded_key = format!("{}{}", keys, " ".repeat(pad_len));
            rich_spans.push((padded_key, accent_glyphon));
            rich_spans.push((desc.to_string(), fg_primary));
        }

        let mut body_buf = GlyphonBuffer::new(gpu.font_system, Metrics::new(12.5, help_row_h));
        body_buf.set_wrap(gpu.font_system, Wrap::None);
        body_buf.set_size(
            gpu.font_system,
            (mw - 36.0).max(80.0),
            (mh - 64.0).max(60.0),
        );
        let rich_iter = rich_spans.iter().map(|(text, color)| {
            (
                text.as_str(),
                Attrs::new().family(Family::Monospace).color(*color),
            )
        });
        body_buf.set_rich_text(gpu.font_system, rich_iter, Shaping::Advanced);
        body_buf.shape_until_scroll(gpu.font_system);

        (title_buf, hint_buf, body_buf, (mx, my, mw, mh))
    });

    // Optional Glass Search Bar text buffers
    let search_buffers = search_bar
        .zip(search_rect)
        .map(|(search, (sx, sy, sw, sh))| {
            let prompt = i18n::tr(lang, TextKey::SearchPrompt);
            let count_text = if search.query.is_empty() {
                String::new()
            } else if search.match_count == 0 {
                format!("  [{}]", i18n::tr(lang, TextKey::SearchNoMatches))
            } else {
                format!("  [{}/{}]", search.active_match + 1, search.match_count)
            };
            let left_str = format!("{}{}|{}", prompt, search.query, count_text);

            let mut left_buf = GlyphonBuffer::new(gpu.font_system, Metrics::new(13.0, 18.0));
            left_buf.set_wrap(gpu.font_system, Wrap::None);
            left_buf.set_size(gpu.font_system, (sw - 24.0).max(80.0), 22.0);
            left_buf.set_text(
                gpu.font_system,
                &left_str,
                Attrs::new().family(Family::Monospace).color(fg_primary),
                Shaping::Advanced,
            );
            left_buf.shape_until_scroll(gpu.font_system);

            let hints = i18n::tr(lang, TextKey::SearchHints);
            let hints_w = (hints.chars().count() as f32) * 7.2;
            let left_w = (left_str.chars().count() as f32) * 7.8;
            let hints_buf = if sw - left_w - 48.0 > hints_w.min(180.0) {
                let mut hbuf = GlyphonBuffer::new(gpu.font_system, Metrics::new(11.5, 16.0));
                hbuf.set_wrap(gpu.font_system, Wrap::None);
                hbuf.set_size(gpu.font_system, (sw - left_w - 36.0).max(60.0), 20.0);
                hbuf.set_text(
                    gpu.font_system,
                    hints,
                    Attrs::new().family(Family::Monospace).color(fg_subtle),
                    Shaping::Advanced,
                );
                hbuf.shape_until_scroll(gpu.font_system);
                let hx = (sx + sw - hints_w - 14.0).max(sx + left_w + 24.0);
                Some((hbuf, hx))
            } else {
                None
            };

            (left_buf, hints_buf, (sx, sy, sw, sh))
        });

    // Optional Frosted-Glass Settings Panel text buffers
    let settings_buffers = settings_texts.map(|items| {
        let (px, py, pw, ph) = settings_panel_rect(vw, vh);
        let mut bufs = Vec::with_capacity(items.len());
        for (text, x, y, max_w, font_size, color) in items {
            let line_h = (font_size * 1.35).ceil().max(font_size + 3.0);
            let mut buf = GlyphonBuffer::new(gpu.font_system, Metrics::new(font_size, line_h));
            buf.set_wrap(gpu.font_system, Wrap::None);
            buf.set_size(gpu.font_system, max_w.max(16.0), line_h + 6.0);
            buf.set_text(
                gpu.font_system,
                &text,
                Attrs::new().family(Family::Monospace).color(color),
                Shaping::Advanced,
            );
            buf.shape_until_scroll(gpu.font_system);
            bufs.push((buf, x, y, max_w, line_h, color));
        }
        (bufs, (px, py, pw, ph))
    });

    // Optional Glass Context Menu item text buffers
    let menu_buffers = menu_rect.map(|(cx, cy, cw, ch, hovered_idx)| {
        let mut item_bufs: Vec<(GlyphonBuffer, usize)> =
            Vec::with_capacity(CONTEXT_MENU_ITEMS.len());
        for (idx, &(_, key)) in CONTEXT_MENU_ITEMS.iter().enumerate() {
            let is_hovered = hovered_idx == Some(idx);
            let mut buf = GlyphonBuffer::new(gpu.font_system, Metrics::new(13.0, 18.0));
            buf.set_wrap(gpu.font_system, Wrap::None);
            buf.set_size(gpu.font_system, (cw - 24.0).max(60.0), 22.0);
            buf.set_text(
                gpu.font_system,
                i18n::tr(lang, key),
                Attrs::new().family(Family::Monospace).color(if is_hovered {
                    fg_primary
                } else {
                    fg_muted
                }),
                Shaping::Advanced,
            );
            buf.shape_until_scroll(gpu.font_system);
            item_bufs.push((buf, idx));
        }
        (item_bufs, (cx, cy, cw, ch))
    });

    // Assemble TextAreas
    let mut text_areas: Vec<TextArea<'_>> = Vec::with_capacity(pill_buffers.len() + 16);
    for (buf, btn) in &pill_buffers {
        let approx_text_w = (btn.label.chars().count() as f32) * 7.2;
        let text_left = btn.x + ((btn.w - approx_text_w) * 0.5).max(5.0);
        text_areas.push(TextArea {
            buffer: buf,
            left: text_left,
            top: btn.y + 4.0,
            scale: 1.0,
            bounds: TextBounds {
                left: btn.x as i32,
                top: btn.y as i32,
                right: (btn.x + btn.w - 2.0) as i32,
                bottom: (btn.y + btn.h) as i32,
            },
            default_color: fg_primary,
        });
    }

    if let Some((ref sbuf, text_x)) = status_buf_and_x {
        text_areas.push(TextArea {
            buffer: sbuf,
            left: text_x,
            top: hud_y + 9.0,
            scale: 1.0,
            bounds: TextBounds {
                left: status_left as i32,
                top: hud_y as i32,
                right: status_right as i32,
                bottom: (hud_y + HUD_BAR_HEIGHT) as i32,
            },
            default_color: fg_muted,
        });
    }

    if let Some((ref left_buf, ref hints_buf, (sx, sy, sw, sh))) = search_buffers {
        text_areas.push(TextArea {
            buffer: left_buf,
            left: sx + 14.0,
            top: sy + 8.0,
            scale: 1.0,
            bounds: TextBounds {
                left: (sx + 8.0) as i32,
                top: sy as i32,
                right: (sx + sw - 8.0) as i32,
                bottom: (sy + sh) as i32,
            },
            default_color: fg_primary,
        });
        if let Some((ref hbuf, hx)) = hints_buf {
            text_areas.push(TextArea {
                buffer: hbuf,
                left: *hx,
                top: sy + 9.0,
                scale: 1.0,
                bounds: TextBounds {
                    left: *hx as i32,
                    top: sy as i32,
                    right: (sx + sw - 10.0) as i32,
                    bottom: (sy + sh) as i32,
                },
                default_color: fg_subtle,
            });
        }
    }

    if let Some((ref title_buf, ref hint_buf, ref body_buf, (mx, my, mw, mh))) = help_buffers {
        text_areas.push(TextArea {
            buffer: title_buf,
            left: mx + 20.0,
            top: my + 10.0,
            scale: 1.0,
            bounds: TextBounds {
                left: (mx + 12.0) as i32,
                top: my as i32,
                right: (mx + mw - 12.0) as i32,
                bottom: (my + 44.0) as i32,
            },
            default_color: fg_primary,
        });
        text_areas.push(TextArea {
            buffer: hint_buf,
            left: mx + 20.0,
            top: my + 29.0,
            scale: 1.0,
            bounds: TextBounds {
                left: (mx + 12.0) as i32,
                top: (my + 26.0) as i32,
                right: (mx + mw - 12.0) as i32,
                bottom: (my + 48.0) as i32,
            },
            default_color: fg_subtle,
        });
        text_areas.push(TextArea {
            buffer: body_buf,
            left: mx + 20.0,
            top: my + 56.0,
            scale: 1.0,
            bounds: TextBounds {
                left: (mx + 14.0) as i32,
                top: (my + 50.0) as i32,
                right: (mx + mw - 14.0) as i32,
                bottom: (my + mh - 10.0) as i32,
            },
            default_color: fg_primary,
        });
    }

    if let Some((ref bufs, (px, py, pw, ph))) = settings_buffers {
        let panel_right = (px + pw - 4.0) as i32;
        let panel_bottom = (py + ph - 2.0) as i32;
        for (buf, x, y, max_w, line_h, color) in bufs {
            let right = ((*x + *max_w).ceil() as i32)
                .min(panel_right)
                .max(*x as i32 + 1);
            let bottom = ((*y + *line_h + 6.0).ceil() as i32)
                .min(panel_bottom)
                .max(*y as i32 + 1);
            text_areas.push(TextArea {
                buffer: buf,
                left: *x,
                top: *y,
                scale: 1.0,
                bounds: TextBounds {
                    left: (*x as i32).max(px as i32),
                    top: (*y as i32).max(py as i32),
                    right,
                    bottom,
                },
                default_color: *color,
            });
        }
    }

    if let Some((ref item_bufs, (cx, cy, cw, ch))) = menu_buffers {
        for (buf, idx) in item_bufs {
            let ry = cy + CONTEXT_MENU_PAD_Y + (*idx as f32) * CONTEXT_MENU_ROW_HEIGHT;
            text_areas.push(TextArea {
                buffer: buf,
                left: cx + 14.0,
                top: ry + 6.0,
                scale: 1.0,
                bounds: TextBounds {
                    left: (cx + 6.0) as i32,
                    top: (cy + 2.0) as i32,
                    right: (cx + cw - 6.0) as i32,
                    bottom: (cy + ch - 2.0) as i32,
                },
                default_color: fg_muted,
            });
        }
    }

    gpu.text_renderer
        .prepare(
            device,
            queue,
            gpu.font_system,
            gpu.text_atlas,
            Resolution {
                width: vw,
                height: vh,
            },
            text_areas,
            gpu.swash_cache,
        )
        .map_err(|e| format!("HUD glyphon prepare error: {:?}", e))?;

    Ok(hud_quads.len() as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_hud_buttons_for_viewport_and_pick_all_langs() {
        let expected_actions = [
            HudAction::Orbit,
            HudAction::Flip,
            HudAction::Grid,
            HudAction::Focus,
            HudAction::NewPanel,
            HudAction::NewTab,
            HudAction::CycleLanguage,
            HudAction::ToggleHelp,
            HudAction::ToggleSettings,
        ];

        for &(vw, vh) in &[(1280u32, 720u32), (1916u32, 1020u32)] {
            for lang in [Lang::En, Lang::Pl, Lang::De, Lang::Es, Lang::Fr] {
                let buttons = hud_buttons_for_viewport(vw, vh, lang);
                assert_eq!(buttons.len(), 9);

                for (btn, &expected) in buttons.iter().zip(expected_actions.iter()) {
                    assert_eq!(btn.action, expected);
                    assert!(btn.w > 20.0 && btn.h > 10.0);
                    assert!(btn.x >= 0.0 && btn.x + btn.w <= vw as f32);
                    assert!(btn.y >= 0.0 && btn.y + btn.h <= vh as f32);

                    let cx = btn.x + btn.w * 0.5;
                    let cy = btn.y + btn.h * 0.5;
                    assert_eq!(
                        pick_hud_button_in_viewport(vw, vh, lang, cx, cy),
                        Some(expected),
                        "Center of pill {:?} in {:?} at {}x{} should hit",
                        expected,
                        lang,
                        vw,
                        vh
                    );

                    // Touch hit zone (>= 44px from bottom edge) must also register hits
                    let touch_y = vh as f32 - 42.0;
                    assert_eq!(
                        pick_hud_button_in_viewport(vw, vh, lang, cx, touch_y),
                        Some(expected),
                        "Touch zone for pill {:?} in {:?} at {}x{} should hit",
                        expected,
                        lang,
                        vw,
                        vh
                    );
                }

                // Verify non-overlapping horizontal layout
                for pair in buttons.windows(2) {
                    assert!(
                        pair[0].x + pair[0].w < pair[1].x,
                        "HUD pills in {:?} at {}x{} must not overlap: {:?} vs {:?}",
                        lang,
                        vw,
                        vh,
                        pair[0],
                        pair[1]
                    );
                }

                // Verify misses above bar, in gap between pills, and far right of pills
                assert_eq!(
                    pick_hud_button_in_viewport(vw, vh, lang, 100.0, 200.0),
                    None
                );
                let gap_x = (buttons[0].x + buttons[0].w + buttons[1].x) * 0.5;
                let gap_y = buttons[0].y + buttons[0].h * 0.5;
                assert_eq!(
                    pick_hud_button_in_viewport(vw, vh, lang, gap_x, gap_y),
                    None
                );
                let far_right_x = buttons.last().unwrap().x + buttons.last().unwrap().w + 50.0;
                assert_eq!(
                    pick_hud_button_in_viewport(vw, vh, lang, far_right_x, gap_y),
                    None
                );
            }
        }
    }

    #[test]
    fn test_help_modal_rect_centered_above_hud() {
        for lang in [Lang::En, Lang::Pl, Lang::De, Lang::Es, Lang::Fr] {
            let (mx, my, mw, mh) = help_modal_rect(1916, 1020, lang);
            assert!(
                (660.0..=920.0).contains(&mw),
                "Help modal width for {:?} out of 660..=920: {}",
                lang,
                mw
            );
            assert!(mh >= 380.0);
            assert!((mx + mw * 0.5 - 1916.0 * 0.5).abs() < 1.0);
            assert!(my + mh < 1020.0 - HUD_BAR_HEIGHT - HUD_BOTTOM_MARGIN);
        }
    }

    #[test]
    fn test_context_menu_rect_and_pick() {
        let menu = ContextMenuView {
            x: 1850.0,
            y: 980.0,
            hovered_idx: None,
        };
        let (mx, my, mw, mh) = context_menu_rect(menu.x, menu.y, 1916, 1020, Lang::De);
        assert!(mx + mw <= 1916.0);
        assert!(my + mh <= 1020.0 - HUD_BAR_HEIGHT - HUD_BOTTOM_MARGIN);

        let first_item = pick_context_menu_item(
            &menu,
            1916,
            1020,
            Lang::De,
            mx + 20.0,
            my + CONTEXT_MENU_PAD_Y + 10.0,
        );
        assert_eq!(first_item, Some(ContextMenuAction::Copy));

        let last_item = pick_context_menu_item(
            &menu,
            1916,
            1020,
            Lang::De,
            mx + 20.0,
            my + CONTEXT_MENU_PAD_Y + 6.0 * CONTEXT_MENU_ROW_HEIGHT + 10.0,
        );
        assert_eq!(last_item, Some(ContextMenuAction::CloseTab));

        assert_eq!(
            pick_context_menu_item(&menu, 1916, 1020, Lang::De, 10.0, 10.0),
            None
        );
    }
}
