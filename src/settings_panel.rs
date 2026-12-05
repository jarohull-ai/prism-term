//! Personal Glass Profiles Settings Panel (v0.4 Stage 3).
//!
//! Self-contained modal layout, hit-testing, slider math, system monospace font
//! discovery, quad/text overlay generation, and unit tests.

use crate::hud::{HUD_BAR_HEIGHT, HUD_BOTTOM_MARGIN};
use crate::i18n::{self, Lang, TextKey};
use crate::panel_cache::{push_quad, QuadVertex};
use crate::theme::{rgb_u8_to_f32, ColorSchemeMode, ThemeProfile};
use glyphon::Color as GlyphonColor;
use std::collections::HashSet;
use std::process::Command;

const PANEL_TARGET_W: f32 = 680.0;
const PANEL_TARGET_H: f32 = 560.0;

const POPULAR_MONOSPACE_FONTS: &[&str] = &[
    "JetBrains Mono",
    "JetBrainsMono Nerd Font",
    "DejaVu Sans Mono",
    "Fira Code",
    "FiraCode Nerd Font",
    "CaskaydiaMono Nerd Font",
    "Cascadia Code",
    "Cascadia Mono",
    "Iosevka",
    "Hack",
    "Liberation Mono",
    "Adwaita Mono",
    "Ubuntu Mono",
    "Source Code Pro",
    "IBM Plex Mono",
    "Roboto Mono",
    "Inconsolata",
    "Noto Sans Mono",
];

/// Discover installed monospace font families via `fc-list :spacing=100 family`.
///
/// Returns a deduplicated, sorted list with popular coding fonts prioritized first.
/// Falls back to an empty list if `fc-list` is unavailable or fails.
/// Note: `None` ("System Monospace") is represented at UI index 0 by callers.
pub fn discover_monospace_fonts() -> Vec<String> {
    let output = match Command::new("fc-list")
        .args([":spacing=100", "family"])
        .output()
    {
        Ok(out) if out.status.success() => out,
        _ => return Vec::new(),
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_fc_list_output(&stdout)
}

/// Build the full UI font-family list with `None` ("System Monospace") at index 0.
pub fn font_family_options(discovered: &[String]) -> Vec<Option<String>> {
    let mut opts = Vec::with_capacity(discovered.len() + 1);
    opts.push(None);
    for fam in discovered {
        opts.push(Some(fam.clone()));
    }
    opts
}

fn parse_fc_list_output(stdout: &str) -> Vec<String> {
    let mut seen_lower = HashSet::new();
    let mut families = Vec::new();

    for line in stdout.lines() {
        let primary = line.split(',').next().unwrap_or("").trim();
        if primary.is_empty() {
            continue;
        }
        let key = primary.to_lowercase();
        if seen_lower.insert(key) {
            families.push(primary.to_string());
        }
    }

    families.sort_by(|a, b| {
        let rank_a = POPULAR_MONOSPACE_FONTS
            .iter()
            .position(|p| p.eq_ignore_ascii_case(a));
        let rank_b = POPULAR_MONOSPACE_FONTS
            .iter()
            .position(|p| p.eq_ignore_ascii_case(b));
        match (rank_a, rank_b) {
            (Some(ra), Some(rb)) => ra.cmp(&rb),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => a.to_lowercase().cmp(&b.to_lowercase()),
        }
    });

    families
}

/// Interactive action emitted by clicking or dragging inside the settings panel.
#[derive(Clone, Debug, PartialEq)]
pub enum SettingsAction {
    SelectTheme(String),
    PrevFontFamily,
    NextFontFamily,
    StepFontSize(f32),
    StepLineHeight(f32),
    SetGlassDensity(f32),
    SetWindowOpacity(f32),
    SetFresnel(f32),
    SetGlow(f32),
    SetReflection(f32),
    SetBorderBrightness(f32),
    ToggleReducedMotion,
    ToggleReducedTransparency,
    SaveAsCustom,
    ExportTheme,
    ImportTheme,
    ResetPreset,
    Close,
}

/// Read-only view state needed to lay out, hit-test, and render the settings panel.
pub struct SettingsPanelView<'a> {
    pub theme: &'a ThemeProfile,
    pub available_themes: &'a [String],
    pub font_family: Option<&'a str>,
    pub font_size: f32,
    pub line_height: f32,
    pub glass_density: f32,
    pub window_opacity: f32,
    pub reduced_motion: bool,
    pub reduced_transparency: bool,
    pub lang: Lang,
    pub cursor_pos: Option<(f32, f32)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Rect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl Rect {
    fn contains(self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SliderKind {
    GlassDensity,
    WindowOpacity,
    Fresnel,
    Glow,
    Reflection,
    BorderBrightness,
}

impl SliderKind {
    fn label_key(self) -> TextKey {
        match self {
            SliderKind::GlassDensity => TextKey::SettingsGlassDensity,
            SliderKind::WindowOpacity => TextKey::SettingsWindowOpacity,
            SliderKind::Fresnel => TextKey::SettingsFresnel,
            SliderKind::Glow => TextKey::SettingsGlow,
            SliderKind::Reflection => TextKey::SettingsReflection,
            SliderKind::BorderBrightness => TextKey::SettingsBorderBrightness,
        }
    }

    fn bounds(self) -> (f32, f32, f32) {
        match self {
            SliderKind::GlassDensity => (0.45, 0.98, 0.02),
            SliderKind::WindowOpacity => (0.35, 1.00, 0.05),
            SliderKind::Fresnel => (0.0, 2.0, 0.1),
            SliderKind::Glow => (0.0, 2.0, 0.1),
            SliderKind::Reflection => (0.0, 2.0, 0.1),
            SliderKind::BorderBrightness => (0.0, 2.0, 0.1),
        }
    }

    fn action(self, value: f32) -> SettingsAction {
        let (min, max, _) = self.bounds();
        let clamped = if value.is_finite() {
            value.clamp(min, max)
        } else {
            min
        };
        match self {
            SliderKind::GlassDensity => SettingsAction::SetGlassDensity(clamped),
            SliderKind::WindowOpacity => SettingsAction::SetWindowOpacity(clamped),
            SliderKind::Fresnel => SettingsAction::SetFresnel(clamped),
            SliderKind::Glow => SettingsAction::SetGlow(clamped),
            SliderKind::Reflection => SettingsAction::SetReflection(clamped),
            SliderKind::BorderBrightness => SettingsAction::SetBorderBrightness(clamped),
        }
    }

    fn format_value(self, value: f32) -> String {
        match self {
            SliderKind::GlassDensity | SliderKind::WindowOpacity => {
                format!("{:.0}%", (value * 100.0).round())
            }
            SliderKind::Fresnel
            | SliderKind::Glow
            | SliderKind::Reflection
            | SliderKind::BorderBrightness => format!("{:.2}", value),
        }
    }
}

#[derive(Clone, Debug)]
struct SliderLayout {
    kind: SliderKind,
    value: f32,
    label_rect: Rect,
    minus_btn: Rect,
    track_rect: Rect,
    track_hit_rect: Rect,
    plus_btn: Rect,
    value_rect: Rect,
}

#[derive(Clone, Debug)]
struct SettingsLayout {
    panel: Rect,
    close_btn: Rect,
    preset_label_pos: (f32, f32),
    preset_chips: Vec<(String, Rect)>,
    font_label_pos: (f32, f32),
    font_prev_btn: Rect,
    font_value_rect: Rect,
    font_next_btn: Rect,
    font_size_label_pos: (f32, f32),
    font_size_minus: Rect,
    font_size_value_rect: Rect,
    font_size_plus: Rect,
    line_height_label_pos: (f32, f32),
    line_height_minus: Rect,
    line_height_value_rect: Rect,
    line_height_plus: Rect,
    sliders: Vec<SliderLayout>,
    reduced_motion_label_pos: (f32, f32),
    reduced_motion_pill: Rect,
    reduced_transparency_label_pos: (f32, f32),
    reduced_transparency_pill: Rect,
    bottom_buttons: Vec<(SettingsAction, TextKey, Rect)>,
    sep1_y: f32,
    sep2_y: f32,
    sep3_y: f32,
    sep4_y: f32,
}

/// Compute the centered frosted-glass settings modal rectangle `(x, y, w, h)`
/// safely inside the viewport and above the bottom HUD bar.
pub fn settings_panel_rect(viewport_w: u32, viewport_h: u32) -> (f32, f32, f32, f32) {
    let vw = viewport_w.max(1) as f32;
    let vh = viewport_h.max(1) as f32;
    let usable_h = (vh - HUD_BAR_HEIGHT - HUD_BOTTOM_MARGIN).max(160.0);

    let w = PANEL_TARGET_W.min((vw - 32.0).max(280.0));
    let h = PANEL_TARGET_H.min((usable_h - 20.0).max(220.0));
    let x = ((vw - w) * 0.5).max(8.0);
    let y = ((usable_h - h) * 0.5).max(10.0);
    (x, y, w, h)
}

/// Return `true` if screen-space point `(x, y)` lies within the settings panel modal.
pub fn is_point_in_settings_panel(viewport_w: u32, viewport_h: u32, x: f32, y: f32) -> bool {
    let (px, py, pw, ph) = settings_panel_rect(viewport_w, viewport_h);
    Rect {
        x: px,
        y: py,
        w: pw,
        h: ph,
    }
    .contains(x, y)
}

fn build_layout(view: &SettingsPanelView<'_>, viewport_w: u32, viewport_h: u32) -> SettingsLayout {
    let (px, py, pw, ph) = settings_panel_rect(viewport_w, viewport_h);
    let panel = Rect {
        x: px,
        y: py,
        w: pw,
        h: ph,
    };
    let v_scale = (ph / PANEL_TARGET_H).clamp(0.65, 1.0);
    let pad_x = 18.0_f32;
    let inner_w = (pw - 2.0 * pad_x).max(200.0);
    let left_x = px + pad_x;
    let right_x = px + pw - pad_x;

    let close_btn = Rect {
        x: right_x - 26.0,
        y: py + 12.0,
        w: 26.0,
        h: 24.0,
    };
    let sep1_y = py + 50.0 * v_scale;

    // Section 1: Preset chips
    let preset_label_pos = (left_x, py + 58.0 * v_scale);
    let chips_y = py + 80.0 * v_scale;
    let chip_h = (26.0 * v_scale).max(20.0);
    let chip_gap = 8.0_f32;

    let chip_base_widths: Vec<f32> = view
        .available_themes
        .iter()
        .map(|name| ((name.chars().count() as f32) * 7.6 + 22.0).max(76.0))
        .collect();
    let total_chip_gaps = chip_gap * (chip_base_widths.len().saturating_sub(1) as f32);
    let total_chip_w: f32 = chip_base_widths.iter().sum();
    let chip_scale = if total_chip_w > 0.0 {
        ((inner_w - total_chip_gaps).max(120.0) / total_chip_w).min(1.0)
    } else {
        1.0
    };

    let mut preset_chips = Vec::with_capacity(view.available_themes.len());
    let mut cx = left_x;
    for (name, base_w) in view.available_themes.iter().zip(chip_base_widths) {
        let w = (base_w * chip_scale).max(36.0);
        preset_chips.push((
            name.clone(),
            Rect {
                x: cx,
                y: chips_y,
                w,
                h: chip_h,
            },
        ));
        cx += w + chip_gap;
    }

    // Section 2: Typography (Font Family + Font Size & Line Height)
    let font_row_y = py + 118.0 * v_scale;
    let btn_h = (24.0 * v_scale).max(18.0);
    let font_label_pos = (left_x, font_row_y + 3.0);
    let font_next_btn = Rect {
        x: right_x - 26.0,
        y: font_row_y,
        w: 26.0,
        h: btn_h,
    };
    let font_box_w = (inner_w * 0.48).clamp(160.0, 320.0);
    let font_value_rect = Rect {
        x: font_next_btn.x - 6.0 - font_box_w,
        y: font_row_y,
        w: font_box_w,
        h: btn_h,
    };
    let font_prev_btn = Rect {
        x: font_value_rect.x - 6.0 - 26.0,
        y: font_row_y,
        w: 26.0,
        h: btn_h,
    };

    let metrics_row_y = py + 152.0 * v_scale;
    let half_w = (inner_w - 20.0) * 0.5;
    let left_col_end = left_x + half_w;
    let right_col_start = left_col_end + 20.0;

    let font_size_label_pos = (left_x, metrics_row_y + 3.0);
    let font_size_plus = Rect {
        x: left_col_end - 24.0,
        y: metrics_row_y,
        w: 24.0,
        h: btn_h,
    };
    let font_size_value_rect = Rect {
        x: font_size_plus.x - 62.0,
        y: metrics_row_y,
        w: 58.0,
        h: btn_h,
    };
    let font_size_minus = Rect {
        x: font_size_value_rect.x - 28.0,
        y: metrics_row_y,
        w: 24.0,
        h: btn_h,
    };

    let line_height_label_pos = (right_col_start, metrics_row_y + 3.0);
    let line_height_plus = Rect {
        x: right_x - 24.0,
        y: metrics_row_y,
        w: 24.0,
        h: btn_h,
    };
    let line_height_value_rect = Rect {
        x: line_height_plus.x - 58.0,
        y: metrics_row_y,
        w: 54.0,
        h: btn_h,
    };
    let line_height_minus = Rect {
        x: line_height_value_rect.x - 28.0,
        y: metrics_row_y,
        w: 24.0,
        h: btn_h,
    };

    let sep2_y = py + 186.0 * v_scale;

    // Section 3: 6 Glass Sliders
    let slider_specs: [(SliderKind, f32); 6] = [
        (SliderKind::GlassDensity, view.glass_density),
        (SliderKind::WindowOpacity, view.window_opacity),
        (SliderKind::Fresnel, view.theme.glass.fresnel_strength),
        (SliderKind::Glow, view.theme.glass.glow_intensity),
        (SliderKind::Reflection, view.theme.glass.reflection_strength),
        (
            SliderKind::BorderBrightness,
            view.theme.glass.border_brightness,
        ),
    ];

    let label_w = (inner_w * 0.30).clamp(130.0, 196.0);
    let value_w = 54.0_f32;
    let step_w = 24.0_f32;
    let slider_gap = 8.0_f32;
    let track_x = left_x + label_w + slider_gap + step_w + slider_gap;
    let track_w = (right_x - value_w - slider_gap - step_w - slider_gap - track_x).max(80.0);
    let row_step = 33.0 * v_scale;
    let sliders_start_y = py + 198.0 * v_scale;

    let mut sliders = Vec::with_capacity(6);
    for (idx, (kind, val)) in slider_specs.into_iter().enumerate() {
        let row_y = sliders_start_y + (idx as f32) * row_step;
        let row_h = (24.0 * v_scale).max(18.0);
        let track_visual_h = 8.0_f32;
        let track_visual_y = row_y + (row_h - track_visual_h) * 0.5;
        let (min, max, _) = kind.bounds();
        let clamped_val = if val.is_finite() {
            val.clamp(min, max)
        } else {
            min
        };

        sliders.push(SliderLayout {
            kind,
            value: clamped_val,
            label_rect: Rect {
                x: left_x,
                y: row_y,
                w: label_w,
                h: row_h,
            },
            minus_btn: Rect {
                x: left_x + label_w + slider_gap,
                y: row_y,
                w: step_w,
                h: row_h,
            },
            track_rect: Rect {
                x: track_x,
                y: track_visual_y,
                w: track_w,
                h: track_visual_h,
            },
            track_hit_rect: Rect {
                x: track_x,
                y: row_y,
                w: track_w,
                h: row_h,
            },
            plus_btn: Rect {
                x: track_x + track_w + slider_gap,
                y: row_y,
                w: step_w,
                h: row_h,
            },
            value_rect: Rect {
                x: right_x - value_w,
                y: row_y,
                w: value_w,
                h: row_h,
            },
        });
    }

    let sep3_y = py + 400.0 * v_scale;

    // Section 4: Accessibility toggles
    let toggle_w = 72.0_f32;
    let toggle_h = (24.0 * v_scale).max(18.0);
    let rm_y = py + 410.0 * v_scale;
    let rt_y = py + 442.0 * v_scale;
    let reduced_motion_label_pos = (left_x, rm_y + 3.0);
    let reduced_motion_pill = Rect {
        x: right_x - toggle_w,
        y: rm_y,
        w: toggle_w,
        h: toggle_h,
    };
    let reduced_transparency_label_pos = (left_x, rt_y + 3.0);
    let reduced_transparency_pill = Rect {
        x: right_x - toggle_w,
        y: rt_y,
        w: toggle_w,
        h: toggle_h,
    };

    let sep4_y = py + 478.0 * v_scale;

    // Section 5: Bottom action buttons (dynamically sized for all 5 languages)
    let btn_specs = [
        (SettingsAction::SaveAsCustom, TextKey::SettingsSaveCustom),
        (SettingsAction::ExportTheme, TextKey::SettingsExportTheme),
        (SettingsAction::ImportTheme, TextKey::SettingsImportTheme),
        (SettingsAction::ResetPreset, TextKey::SettingsResetPreset),
    ];
    let btn_widths: Vec<f32> = btn_specs
        .iter()
        .map(|(_, key)| {
            let label = i18n::tr(view.lang, *key);
            ((label.chars().count() as f32) * 7.8 + 26.0).max(84.0)
        })
        .collect();
    let btn_gap = 10.0_f32;
    let total_btn_gaps = btn_gap * (btn_specs.len() as f32 - 1.0);
    let total_btn_w: f32 = btn_widths.iter().sum();
    let btn_scale = ((inner_w - total_btn_gaps).max(160.0) / total_btn_w).min(1.0);
    let scaled_widths: Vec<f32> = btn_widths
        .into_iter()
        .map(|w| (w * btn_scale).max(48.0))
        .collect();
    let row_total_w: f32 = scaled_widths.iter().sum::<f32>() + total_btn_gaps;
    let bottom_btn_h = (32.0 * v_scale).max(24.0);
    let bottom_btn_y = py + ph - bottom_btn_h - 16.0 * v_scale;
    let mut bx = left_x + ((inner_w - row_total_w) * 0.5).max(0.0);

    let mut bottom_buttons = Vec::with_capacity(4);
    for ((action, key), w) in btn_specs.into_iter().zip(scaled_widths) {
        bottom_buttons.push((
            action,
            key,
            Rect {
                x: bx,
                y: bottom_btn_y,
                w,
                h: bottom_btn_h,
            },
        ));
        bx += w + btn_gap;
    }

    SettingsLayout {
        panel,
        close_btn,
        preset_label_pos,
        preset_chips,
        font_label_pos,
        font_prev_btn,
        font_value_rect,
        font_next_btn,
        font_size_label_pos,
        font_size_minus,
        font_size_value_rect,
        font_size_plus,
        line_height_label_pos,
        line_height_minus,
        line_height_value_rect,
        line_height_plus,
        sliders,
        reduced_motion_label_pos,
        reduced_motion_pill,
        reduced_transparency_label_pos,
        reduced_transparency_pill,
        bottom_buttons,
        sep1_y,
        sep2_y,
        sep3_y,
        sep4_y,
    }
}

fn slider_value_at_x(slider: &SliderLayout, x: f32) -> f32 {
    let (min, max, _) = slider.kind.bounds();
    let t = ((x - slider.track_rect.x) / slider.track_rect.w.max(1.0)).clamp(0.0, 1.0);
    min + t * (max - min)
}

/// Hit-test a screen-space click `(x, y)` against all interactive controls in the settings panel.
pub fn pick_settings_action(
    view: &SettingsPanelView<'_>,
    viewport_w: u32,
    viewport_h: u32,
    x: f32,
    y: f32,
) -> Option<SettingsAction> {
    let layout = build_layout(view, viewport_w, viewport_h);
    if !layout.panel.contains(x, y) {
        return None;
    }

    if layout.close_btn.contains(x, y) {
        return Some(SettingsAction::Close);
    }

    for (name, rect) in &layout.preset_chips {
        if rect.contains(x, y) {
            return Some(SettingsAction::SelectTheme(name.clone()));
        }
    }

    if layout.font_prev_btn.contains(x, y) {
        return Some(SettingsAction::PrevFontFamily);
    }
    if layout.font_next_btn.contains(x, y) {
        return Some(SettingsAction::NextFontFamily);
    }

    if layout.font_size_minus.contains(x, y) {
        return Some(SettingsAction::StepFontSize(-1.0));
    }
    if layout.font_size_plus.contains(x, y) {
        return Some(SettingsAction::StepFontSize(1.0));
    }

    if layout.line_height_minus.contains(x, y) {
        return Some(SettingsAction::StepLineHeight(-0.05));
    }
    if layout.line_height_plus.contains(x, y) {
        return Some(SettingsAction::StepLineHeight(0.05));
    }

    for slider in &layout.sliders {
        let (_, _, step) = slider.kind.bounds();
        if slider.minus_btn.contains(x, y) {
            return Some(slider.kind.action(slider.value - step));
        }
        if slider.plus_btn.contains(x, y) {
            return Some(slider.kind.action(slider.value + step));
        }
        if slider.track_hit_rect.contains(x, y) {
            return Some(slider.kind.action(slider_value_at_x(slider, x)));
        }
    }

    if layout.reduced_motion_pill.contains(x, y) {
        return Some(SettingsAction::ToggleReducedMotion);
    }
    if layout.reduced_transparency_pill.contains(x, y) {
        return Some(SettingsAction::ToggleReducedTransparency);
    }

    for (action, _, rect) in &layout.bottom_buttons {
        if rect.contains(x, y) {
            return Some(action.clone());
        }
    }

    None
}

/// Hit-test a continuous LMB drag `(x, y)` against any slider track in the settings panel.
pub fn pick_settings_slider_drag(
    view: &SettingsPanelView<'_>,
    viewport_w: u32,
    viewport_h: u32,
    x: f32,
    y: f32,
) -> Option<SettingsAction> {
    let layout = build_layout(view, viewport_w, viewport_h);
    for slider in &layout.sliders {
        let in_y =
            y >= slider.track_hit_rect.y && y <= slider.track_hit_rect.y + slider.track_hit_rect.h;
        let in_x = x >= slider.track_rect.x - 16.0
            && x <= slider.track_rect.x + slider.track_rect.w + 16.0;
        if in_y && in_x {
            return Some(slider.kind.action(slider_value_at_x(slider, x)));
        }
    }
    None
}

/// Append frosted-glass modal quads to `quads` and return positioned text items
/// `(text, x, y, max_w, font_size, Color)` ready for `hud.rs` to render with `glyphon`.
#[allow(clippy::too_many_arguments)]
pub fn append_settings_panel_overlay(
    quads: &mut Vec<QuadVertex>,
    view: &SettingsPanelView<'_>,
    viewport_w: u32,
    viewport_h: u32,
    accent_rgb: [f32; 3],
    window_opacity: f32,
    reduced_transparency: bool,
) -> Vec<(String, f32, f32, f32, f32, GlyphonColor)> {
    let layout = build_layout(view, viewport_w, viewport_h);
    let vw_f = viewport_w.max(1) as f32;
    let vh_f = viewport_h.max(1) as f32;
    let hud_y = (vh_f - HUD_BAR_HEIGHT - HUD_BOTTOM_MARGIN).max(0.0);

    let win_opacity = if window_opacity.is_finite() {
        window_opacity.clamp(0.35, 1.0)
    } else {
        view.theme.glass.window_opacity.clamp(0.35, 1.0)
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

    let is_light = view.theme.mode == ColorSchemeMode::Light;
    let bg_rgb = rgb_u8_to_f32(view.theme.ui.background);
    let fg_u8 = view.theme.ui.foreground;
    let bg_u8 = view.theme.ui.background;
    let border_boost = view.theme.glass.border_brightness.clamp(0.0, 2.0);
    let raw_active_border = rgb_u8_to_f32(view.theme.ui.active_panel_border);
    let raw_inactive_border = rgb_u8_to_f32(view.theme.ui.inactive_panel_border);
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

    let btn_idle_bg = if is_light {
        [
            (bg_rgb[0] * 0.88).clamp(0.0, 1.0),
            (bg_rgb[1] * 0.88).clamp(0.0, 1.0),
            (bg_rgb[2] * 0.90).clamp(0.0, 1.0),
            surface_alpha(0.76),
        ]
    } else {
        [
            (card_bg[0] + 0.05).min(1.0),
            (card_bg[1] + 0.07).min(1.0),
            (card_bg[2] + 0.10).min(1.0),
            surface_alpha(0.68),
        ]
    };
    let btn_hover_bg = [
        (accent_rgb[0] * 0.30 + card_bg[0] * 0.70).clamp(0.0, 1.0),
        (accent_rgb[1] * 0.30 + card_bg[1] * 0.70).clamp(0.0, 1.0),
        (accent_rgb[2] * 0.30 + card_bg[2] * 0.70).clamp(0.0, 1.0),
        surface_alpha(0.86),
    ];
    let btn_active_bg = [
        (accent_rgb[0] * 0.38).clamp(0.0, 1.0),
        (accent_rgb[1] * 0.38).clamp(0.0, 1.0),
        (accent_rgb[2] * 0.38).clamp(0.0, 1.0),
        surface_alpha(0.82),
    ];

    let is_hovered = |r: Rect| -> bool {
        view.cursor_pos
            .map(|(cx, cy)| r.contains(cx, cy))
            .unwrap_or(false)
    };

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
    let accent_glyphon = GlyphonColor::rgb(
        (accent_rgb[0].clamp(0.0, 1.0) * 255.0) as u8,
        (accent_rgb[1].clamp(0.0, 1.0) * 255.0) as u8,
        (accent_rgb[2].clamp(0.0, 1.0) * 255.0) as u8,
    );

    // Dimmed backdrop over the 3D scene above the bottom HUD bar
    push_quad(
        quads,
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

    let p = layout.panel;
    // Frosted glass modal card body
    push_quad(
        quads,
        p.x,
        p.y,
        p.w,
        p.h,
        [card_bg[0], card_bg[1], card_bg[2], surface_alpha(0.95)],
    );
    // Crisp 2px top accent bar
    push_quad(
        quads,
        p.x,
        p.y,
        p.w,
        2.0,
        [
            accent_rgb[0],
            accent_rgb[1],
            accent_rgb[2],
            line_alpha(0.98),
        ],
    );
    // 1px left, right, bottom glass border
    let border_col = [
        active_border[0],
        active_border[1],
        active_border[2],
        line_alpha(if reduced_transparency { 0.72 } else { 0.44 }),
    ];
    push_quad(quads, p.x, p.y + 2.0, 1.0, p.h - 2.0, border_col);
    push_quad(
        quads,
        p.x + p.w - 1.0,
        p.y + 2.0,
        1.0,
        p.h - 2.0,
        border_col,
    );
    push_quad(quads, p.x, p.y + p.h - 1.0, p.w, 1.0, border_col);

    // Section separators
    let sep_col = [
        inactive_border[0],
        inactive_border[1],
        inactive_border[2],
        line_alpha(0.38),
    ];
    for sy in [layout.sep1_y, layout.sep2_y, layout.sep3_y, layout.sep4_y] {
        push_quad(quads, p.x + 16.0, sy, (p.w - 32.0).max(20.0), 1.0, sep_col);
    }

    let mut texts: Vec<(String, f32, f32, f32, f32, GlyphonColor)> = Vec::with_capacity(48);

    // Header title + close hint + [×] button
    texts.push((
        i18n::tr(view.lang, TextKey::SettingsTitle).to_string(),
        p.x + 18.0,
        p.y + 11.0,
        (p.w - 64.0).max(120.0),
        15.0,
        fg_primary,
    ));
    texts.push((
        i18n::tr(view.lang, TextKey::SettingsCloseHint).to_string(),
        p.x + 18.0,
        p.y + 30.0,
        (p.w - 64.0).max(120.0),
        11.0,
        fg_subtle,
    ));
    let close_bg = if is_hovered(layout.close_btn) {
        btn_hover_bg
    } else {
        btn_idle_bg
    };
    push_quad(
        quads,
        layout.close_btn.x,
        layout.close_btn.y,
        layout.close_btn.w,
        layout.close_btn.h,
        close_bg,
    );
    texts.push((
        "×".to_string(),
        layout.close_btn.x + 8.0,
        layout.close_btn.y + 3.0,
        layout.close_btn.w,
        14.0,
        fg_primary,
    ));

    // Preset chips
    texts.push((
        i18n::tr(view.lang, TextKey::SettingsPreset).to_string(),
        layout.preset_label_pos.0,
        layout.preset_label_pos.1,
        180.0,
        12.5,
        fg_muted,
    ));
    for (name, rect) in &layout.preset_chips {
        let is_active = view.theme.name == *name;
        let fill = if is_active {
            btn_active_bg
        } else if is_hovered(*rect) {
            btn_hover_bg
        } else {
            btn_idle_bg
        };
        push_quad(quads, rect.x, rect.y, rect.w, rect.h, fill);
        if is_active {
            push_quad(
                quads,
                rect.x,
                rect.y,
                rect.w,
                2.0,
                [
                    accent_rgb[0],
                    accent_rgb[1],
                    accent_rgb[2],
                    line_alpha(0.98),
                ],
            );
        }
        texts.push((
            name.clone(),
            rect.x + 8.0,
            rect.y + 5.0,
            (rect.w - 12.0).max(20.0),
            12.0,
            if is_active { fg_primary } else { fg_muted },
        ));
    }

    // Font family selector
    texts.push((
        i18n::tr(view.lang, TextKey::SettingsFontFamily).to_string(),
        layout.font_label_pos.0,
        layout.font_label_pos.1,
        180.0,
        12.5,
        fg_muted,
    ));
    for (btn_rect, label) in [(layout.font_prev_btn, "<"), (layout.font_next_btn, ">")] {
        push_quad(
            quads,
            btn_rect.x,
            btn_rect.y,
            btn_rect.w,
            btn_rect.h,
            if is_hovered(btn_rect) {
                btn_hover_bg
            } else {
                btn_idle_bg
            },
        );
        texts.push((
            label.to_string(),
            btn_rect.x + 9.0,
            btn_rect.y + 4.0,
            btn_rect.w,
            12.5,
            fg_primary,
        ));
    }
    push_quad(
        quads,
        layout.font_value_rect.x,
        layout.font_value_rect.y,
        layout.font_value_rect.w,
        layout.font_value_rect.h,
        btn_idle_bg,
    );
    let font_label = view
        .font_family
        .unwrap_or_else(|| i18n::tr(view.lang, TextKey::SettingsSystemMonospace));
    texts.push((
        font_label.to_string(),
        layout.font_value_rect.x + 8.0,
        layout.font_value_rect.y + 4.0,
        (layout.font_value_rect.w - 16.0).max(40.0),
        12.0,
        fg_primary,
    ));

    // Font size & Line height steppers
    texts.push((
        i18n::tr(view.lang, TextKey::SettingsFontSize).to_string(),
        layout.font_size_label_pos.0,
        layout.font_size_label_pos.1,
        160.0,
        12.5,
        fg_muted,
    ));
    for (rect, label) in [(layout.font_size_minus, "-"), (layout.font_size_plus, "+")] {
        push_quad(
            quads,
            rect.x,
            rect.y,
            rect.w,
            rect.h,
            if is_hovered(rect) {
                btn_hover_bg
            } else {
                btn_idle_bg
            },
        );
        texts.push((
            label.to_string(),
            rect.x + 8.0,
            rect.y + 4.0,
            rect.w,
            12.5,
            fg_primary,
        ));
    }
    texts.push((
        format!("{:.1}px", view.font_size),
        layout.font_size_value_rect.x + 4.0,
        layout.font_size_value_rect.y + 4.0,
        layout.font_size_value_rect.w,
        12.0,
        fg_primary,
    ));

    texts.push((
        i18n::tr(view.lang, TextKey::SettingsLineHeight).to_string(),
        layout.line_height_label_pos.0,
        layout.line_height_label_pos.1,
        160.0,
        12.5,
        fg_muted,
    ));
    for (rect, label) in [
        (layout.line_height_minus, "-"),
        (layout.line_height_plus, "+"),
    ] {
        push_quad(
            quads,
            rect.x,
            rect.y,
            rect.w,
            rect.h,
            if is_hovered(rect) {
                btn_hover_bg
            } else {
                btn_idle_bg
            },
        );
        texts.push((
            label.to_string(),
            rect.x + 8.0,
            rect.y + 4.0,
            rect.w,
            12.5,
            fg_primary,
        ));
    }
    texts.push((
        format!("{:.2}", view.line_height),
        layout.line_height_value_rect.x + 6.0,
        layout.line_height_value_rect.y + 4.0,
        layout.line_height_value_rect.w,
        12.0,
        fg_primary,
    ));

    // 6 Glass Sliders
    for slider in &layout.sliders {
        texts.push((
            i18n::tr(view.lang, slider.kind.label_key()).to_string(),
            slider.label_rect.x,
            slider.label_rect.y + 4.0,
            slider.label_rect.w,
            12.5,
            fg_muted,
        ));
        for (rect, label) in [(slider.minus_btn, "-"), (slider.plus_btn, "+")] {
            push_quad(
                quads,
                rect.x,
                rect.y,
                rect.w,
                rect.h,
                if is_hovered(rect) {
                    btn_hover_bg
                } else {
                    btn_idle_bg
                },
            );
            texts.push((
                label.to_string(),
                rect.x + 8.0,
                rect.y + 4.0,
                rect.w,
                12.5,
                fg_primary,
            ));
        }

        // Slider track background
        let tr = slider.track_rect;
        push_quad(quads, tr.x, tr.y, tr.w, tr.h, btn_idle_bg);

        // Filled portion
        let (min, max, _) = slider.kind.bounds();
        let norm = ((slider.value - min) / (max - min).max(f32::EPSILON)).clamp(0.0, 1.0);
        let fill_w = (tr.w * norm).max(2.0);
        push_quad(
            quads,
            tr.x,
            tr.y,
            fill_w,
            tr.h,
            [
                accent_rgb[0],
                accent_rgb[1],
                accent_rgb[2],
                line_alpha(0.92),
            ],
        );

        // Thumb knob
        let thumb_w = 10.0_f32;
        let thumb_h = 16.0_f32;
        let thumb_x = (tr.x + tr.w * norm - thumb_w * 0.5).clamp(tr.x, tr.x + tr.w - thumb_w);
        let thumb_y = tr.y + (tr.h - thumb_h) * 0.5;
        push_quad(
            quads,
            thumb_x,
            thumb_y,
            thumb_w,
            thumb_h,
            [
                fg_u8.0 as f32 / 255.0,
                fg_u8.1 as f32 / 255.0,
                fg_u8.2 as f32 / 255.0,
                line_alpha(0.96),
            ],
        );

        texts.push((
            slider.kind.format_value(slider.value),
            slider.value_rect.x + 4.0,
            slider.value_rect.y + 4.0,
            slider.value_rect.w,
            12.0,
            accent_glyphon,
        ));
    }

    // Accessibility toggles
    for (label_key, label_pos, pill_rect, active) in [
        (
            TextKey::SettingsReducedMotion,
            layout.reduced_motion_label_pos,
            layout.reduced_motion_pill,
            view.reduced_motion,
        ),
        (
            TextKey::SettingsReducedTransparency,
            layout.reduced_transparency_label_pos,
            layout.reduced_transparency_pill,
            view.reduced_transparency,
        ),
    ] {
        texts.push((
            i18n::tr(view.lang, label_key).to_string(),
            label_pos.0,
            label_pos.1,
            320.0,
            12.5,
            fg_muted,
        ));
        let fill = if active {
            btn_active_bg
        } else if is_hovered(pill_rect) {
            btn_hover_bg
        } else {
            btn_idle_bg
        };
        push_quad(
            quads,
            pill_rect.x,
            pill_rect.y,
            pill_rect.w,
            pill_rect.h,
            fill,
        );
        if active {
            push_quad(
                quads,
                pill_rect.x,
                pill_rect.y,
                pill_rect.w,
                2.0,
                [
                    accent_rgb[0],
                    accent_rgb[1],
                    accent_rgb[2],
                    line_alpha(0.98),
                ],
            );
        }
        let state_str = i18n::tr(
            view.lang,
            if active {
                TextKey::SettingsOn
            } else {
                TextKey::SettingsOff
            },
        );
        texts.push((
            state_str.to_string(),
            pill_rect.x + 22.0,
            pill_rect.y + 4.0,
            pill_rect.w,
            12.0,
            if active { fg_primary } else { fg_muted },
        ));
    }

    // Bottom action buttons
    for (_, key, rect) in &layout.bottom_buttons {
        let hovered = is_hovered(*rect);
        push_quad(
            quads,
            rect.x,
            rect.y,
            rect.w,
            rect.h,
            if hovered { btn_hover_bg } else { btn_idle_bg },
        );
        push_quad(
            quads,
            rect.x,
            rect.y,
            rect.w,
            1.5,
            [
                active_border[0],
                active_border[1],
                active_border[2],
                line_alpha(if hovered { 0.90 } else { 0.50 }),
            ],
        );
        let label = i18n::tr(view.lang, *key);
        let est_w = (label.chars().count() as f32) * 7.2;
        let tx = rect.x + ((rect.w - est_w) * 0.5).max(6.0);
        texts.push((
            label.to_string(),
            tx,
            rect.y + 8.0,
            (rect.w - 8.0).max(20.0),
            12.5,
            fg_primary,
        ));
    }

    texts
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::BUILTIN_THEME_NAMES;

    fn sample_themes() -> Vec<String> {
        BUILTIN_THEME_NAMES.iter().map(|s| s.to_string()).collect()
    }

    fn sample_view<'a>(
        theme: &'a ThemeProfile,
        themes: &'a [String],
        lang: Lang,
    ) -> SettingsPanelView<'a> {
        SettingsPanelView {
            theme,
            available_themes: themes,
            font_family: None,
            font_size: 15.0,
            line_height: 1.33,
            glass_density: theme.glass.glass_density,
            window_opacity: theme.glass.window_opacity,
            reduced_motion: theme.glass.reduced_motion,
            reduced_transparency: theme.glass.reduced_transparency,
            lang,
            cursor_pos: None,
        }
    }

    fn rects_overlap(a: Rect, b: Rect) -> bool {
        a.x < b.x + b.w && a.x + a.w > b.x && a.y < b.y + b.h && a.y + a.h > b.y
    }

    #[test]
    fn test_settings_panel_rect_bounds_1280x720_and_1920x1080() {
        for &(vw, vh) in &[(1280u32, 720u32), (1920u32, 1080u32), (800u32, 600u32)] {
            let (x, y, w, h) = settings_panel_rect(vw, vh);
            assert!(x >= 8.0, "x out of bounds for {}x{}: {}", vw, vh, x);
            assert!(y >= 8.0, "y out of bounds for {}x{}: {}", vw, vh, y);
            assert!(
                x + w <= vw as f32 - 8.0,
                "right edge exceeds viewport {}x{}: {} + {} > {}",
                vw,
                vh,
                x,
                w,
                vw
            );
            let hud_top = vh as f32 - HUD_BAR_HEIGHT - HUD_BOTTOM_MARGIN;
            assert!(
                y + h <= hud_top,
                "bottom edge overlaps HUD for {}x{}: {} + {} > {}",
                vw,
                vh,
                y,
                h,
                hud_top
            );
            assert!(is_point_in_settings_panel(vw, vh, x + w * 0.5, y + h * 0.5));
            assert!(!is_point_in_settings_panel(vw, vh, 1.0, 1.0));
        }
    }

    #[test]
    fn test_zero_overlapping_interactive_rects_across_all_langs() {
        let theme = ThemeProfile::default();
        let themes = sample_themes();

        for &lang in &[Lang::En, Lang::Pl, Lang::De, Lang::Es, Lang::Fr] {
            for &(vw, vh) in &[(1280u32, 720u32), (1920u32, 1080u32)] {
                let view = sample_view(&theme, &themes, lang);
                let layout = build_layout(&view, vw, vh);

                let mut rects: Vec<(&str, Rect)> = vec![
                    ("close_btn", layout.close_btn),
                    ("font_prev", layout.font_prev_btn),
                    ("font_val", layout.font_value_rect),
                    ("font_next", layout.font_next_btn),
                    ("font_size_minus", layout.font_size_minus),
                    ("font_size_val", layout.font_size_value_rect),
                    ("font_size_plus", layout.font_size_plus),
                    ("line_height_minus", layout.line_height_minus),
                    ("line_height_val", layout.line_height_value_rect),
                    ("line_height_plus", layout.line_height_plus),
                    ("reduced_motion", layout.reduced_motion_pill),
                    ("reduced_transparency", layout.reduced_transparency_pill),
                ];
                for (name, r) in &layout.preset_chips {
                    rects.push((name.as_str(), *r));
                }
                for slider in &layout.sliders {
                    rects.push(("slider_minus", slider.minus_btn));
                    rects.push(("slider_track", slider.track_hit_rect));
                    rects.push(("slider_plus", slider.plus_btn));
                    rects.push(("slider_val", slider.value_rect));
                }
                for (_, _, r) in &layout.bottom_buttons {
                    rects.push(("bottom_btn", *r));
                }

                for (name, r) in &rects {
                    assert!(
                        layout.panel.contains(r.x, r.y)
                            && layout.panel.contains(r.x + r.w - 0.1, r.y + r.h - 0.1),
                        "Rect {} escapes panel in {:?} at {}x{}: {:?}",
                        name,
                        lang,
                        vw,
                        vh,
                        r
                    );
                }

                for i in 0..rects.len() {
                    for j in (i + 1)..rects.len() {
                        assert!(
                            !rects_overlap(rects[i].1, rects[j].1),
                            "Rects {} and {} overlap in {:?} at {}x{}: {:?} vs {:?}",
                            rects[i].0,
                            rects[j].0,
                            lang,
                            vw,
                            vh,
                            rects[i].1,
                            rects[j].1
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn test_hit_testing_all_controls_and_languages() {
        let theme = ThemeProfile::default();
        let themes = sample_themes();

        for &lang in &[Lang::En, Lang::Pl, Lang::De, Lang::Es, Lang::Fr] {
            let view = sample_view(&theme, &themes, lang);
            let layout = build_layout(&view, 1280, 720);

            // Close button
            assert_eq!(
                pick_settings_action(
                    &view,
                    1280,
                    720,
                    layout.close_btn.x + 5.0,
                    layout.close_btn.y + 5.0
                ),
                Some(SettingsAction::Close)
            );

            // Preset chips
            for (name, rect) in &layout.preset_chips {
                assert_eq!(
                    pick_settings_action(&view, 1280, 720, rect.x + rect.w * 0.5, rect.y + 5.0),
                    Some(SettingsAction::SelectTheme(name.clone()))
                );
            }

            // Font family arrows & steppers
            assert_eq!(
                pick_settings_action(
                    &view,
                    1280,
                    720,
                    layout.font_prev_btn.x + 5.0,
                    layout.font_prev_btn.y + 5.0
                ),
                Some(SettingsAction::PrevFontFamily)
            );
            assert_eq!(
                pick_settings_action(
                    &view,
                    1280,
                    720,
                    layout.font_next_btn.x + 5.0,
                    layout.font_next_btn.y + 5.0
                ),
                Some(SettingsAction::NextFontFamily)
            );
            assert_eq!(
                pick_settings_action(
                    &view,
                    1280,
                    720,
                    layout.font_size_minus.x + 5.0,
                    layout.font_size_minus.y + 5.0
                ),
                Some(SettingsAction::StepFontSize(-1.0))
            );
            assert_eq!(
                pick_settings_action(
                    &view,
                    1280,
                    720,
                    layout.font_size_plus.x + 5.0,
                    layout.font_size_plus.y + 5.0
                ),
                Some(SettingsAction::StepFontSize(1.0))
            );
            assert_eq!(
                pick_settings_action(
                    &view,
                    1280,
                    720,
                    layout.line_height_minus.x + 5.0,
                    layout.line_height_minus.y + 5.0
                ),
                Some(SettingsAction::StepLineHeight(-0.05))
            );
            assert_eq!(
                pick_settings_action(
                    &view,
                    1280,
                    720,
                    layout.line_height_plus.x + 5.0,
                    layout.line_height_plus.y + 5.0
                ),
                Some(SettingsAction::StepLineHeight(0.05))
            );

            // Toggles
            assert_eq!(
                pick_settings_action(
                    &view,
                    1280,
                    720,
                    layout.reduced_motion_pill.x + 10.0,
                    layout.reduced_motion_pill.y + 5.0
                ),
                Some(SettingsAction::ToggleReducedMotion)
            );
            assert_eq!(
                pick_settings_action(
                    &view,
                    1280,
                    720,
                    layout.reduced_transparency_pill.x + 10.0,
                    layout.reduced_transparency_pill.y + 5.0
                ),
                Some(SettingsAction::ToggleReducedTransparency)
            );

            // Bottom buttons
            for (expected, _, rect) in &layout.bottom_buttons {
                assert_eq!(
                    pick_settings_action(&view, 1280, 720, rect.x + rect.w * 0.5, rect.y + 8.0),
                    Some(expected.clone())
                );
            }
        }
    }

    #[test]
    fn test_slider_track_click_and_drag_clamping() {
        let theme = ThemeProfile::default();
        let themes = sample_themes();
        let view = sample_view(&theme, &themes, Lang::En);
        let layout = build_layout(&view, 1280, 720);

        // Glass density slider (0.45..=0.98)
        let gd = &layout.sliders[0];
        let mid_x = gd.track_rect.x + gd.track_rect.w * 0.5;
        let mid_y = gd.track_hit_rect.y + gd.track_hit_rect.h * 0.5;
        match pick_settings_action(&view, 1280, 720, mid_x, mid_y) {
            Some(SettingsAction::SetGlassDensity(v)) => {
                assert!((v - 0.715).abs() < 0.01, "expected ~0.715, got {}", v);
            }
            other => panic!("unexpected action: {:?}", other),
        }

        // Drag past left and right ends clamps cleanly to min and max
        assert_eq!(
            pick_settings_slider_drag(&view, 1280, 720, gd.track_rect.x - 10.0, mid_y),
            Some(SettingsAction::SetGlassDensity(0.45))
        );
        assert_eq!(
            pick_settings_slider_drag(
                &view,
                1280,
                720,
                gd.track_rect.x + gd.track_rect.w + 10.0,
                mid_y
            ),
            Some(SettingsAction::SetGlassDensity(0.98))
        );

        // Fresnel slider (0.0..=2.0) drag at 25%
        let fr = &layout.sliders[2];
        let fr_y = fr.track_hit_rect.y + fr.track_hit_rect.h * 0.5;
        match pick_settings_slider_drag(
            &view,
            1280,
            720,
            fr.track_rect.x + fr.track_rect.w * 0.25,
            fr_y,
        ) {
            Some(SettingsAction::SetFresnel(v)) => {
                assert!((v - 0.5).abs() < 0.01, "expected 0.5, got {}", v);
            }
            other => panic!("unexpected action: {:?}", other),
        }
    }

    #[test]
    fn test_parse_fc_list_output_dedup_and_sort() {
        let raw = "\
            Noto Sans Mono\n\
            JetBrainsMono Nerd Font,JetBrainsMono NF\n\
            DejaVu Sans Mono\n\
            dejavu sans mono\n\
            Adwaita Mono\n\
            Custom Font\n\
            \n\
            Fira Code\n";
        let parsed = parse_fc_list_output(raw);
        assert_eq!(
            parsed,
            vec![
                "JetBrainsMono Nerd Font",
                "DejaVu Sans Mono",
                "Fira Code",
                "Adwaita Mono",
                "Noto Sans Mono",
                "Custom Font",
            ]
        );
        let opts = font_family_options(&parsed);
        assert_eq!(opts[0], None);
        assert_eq!(opts[1].as_deref(), Some("JetBrainsMono Nerd Font"));
    }

    #[test]
    fn test_append_settings_panel_overlay_generates_quads_and_texts() {
        let theme = ThemeProfile::default();
        let themes = sample_themes();
        let mut view = sample_view(&theme, &themes, Lang::En);
        view.cursor_pos = Some((640.0, 360.0));

        let mut quads = Vec::new();
        let texts = append_settings_panel_overlay(
            &mut quads,
            &view,
            1280,
            720,
            [0.31, 0.76, 1.0],
            0.95,
            false,
        );
        assert!(!quads.is_empty());
        assert_eq!(quads.len() % 6, 0);
        assert!(texts.len() >= 25);
    }
}
