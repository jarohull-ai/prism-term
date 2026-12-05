//! Personal Glass Profiles & Theme Engine (v0.4 Stage 1).
//!
//! Provides:
//! - Live Omarchy accent color lookup (`~/.local/state/omarchy/current/theme/colors.toml`)
//! - Full `ThemeProfile` schema (`UiColors`, `AnsiPalette`, `GlassSettings`, `ColorSchemeMode`)
//!   with human-readable `#rrggbb` TOML serialization
//! - 4 built-in presets (`omarchy-ice`, `obsidian-smoke`, `amber-hud`, `high-contrast`)
//! - Partial TOML inheritance (`ThemePatch` with `base = "<preset>"`) and numeric range clamping
//! - Atomic disk store helpers (`~/.config/prism-term/themes/<name>.toml`)

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Names of the 4 built-in PRISM theme presets in canonical display order.
pub const BUILTIN_THEME_NAMES: [&str; 4] = [
    "omarchy-ice",
    "obsidian-smoke",
    "amber-hud",
    "high-contrast",
];

/// Default fallback accent `(u8, u8, u8)` (`#4fc3ff`) when Omarchy state is unavailable.
const DEFAULT_ACCENT_U8: (u8, u8, u8) = (0x4f, 0xc3, 0xff);

/// Parse a `#rrggbb` (or `rrggbb`) hex string into `(u8, u8, u8)`.
pub fn parse_hex_rgb(hex: &str) -> Option<(u8, u8, u8)> {
    let trimmed = hex.trim();
    let hex = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if hex.len() != 6 || !hex.is_ascii() {
        return None;
    }

    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;

    Some((r, g, b))
}

/// Format an RGB `(u8, u8, u8)` tuple as lowercase `#rrggbb`.
pub fn format_hex_rgb(rgb: (u8, u8, u8)) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb.0, rgb.1, rgb.2)
}

/// Convert an RGB `(u8, u8, u8)` tuple into normalized `[f32; 3]` in `[0.0, 1.0]`.
pub fn rgb_u8_to_f32(rgb: (u8, u8, u8)) -> [f32; 3] {
    [
        rgb.0 as f32 / 255.0,
        rgb.1 as f32 / 255.0,
        rgb.2 as f32 / 255.0,
    ]
}

/// Parse hex color string (`#rrggbb`) to `[f32; 3]` in `[0.0, 1.0]` range.
pub fn hex_to_rgb_f32(hex: &str) -> Option<[f32; 3]> {
    parse_hex_rgb(hex).map(rgb_u8_to_f32)
}

/// Read live accent color as `(u8, u8, u8)` from Omarchy's active theme config,
/// falling back to `#4fc3ff` when unavailable.
pub fn accent_rgb_u8() -> (u8, u8, u8) {
    let theme_path =
        dirs_home().map(|home| home.join(".local/state/omarchy/current/theme/colors.toml"));

    if let Some(path) = theme_path {
        if let Ok(content) = std::fs::read_to_string(&path) {
            for line in content.lines() {
                let line = line.trim();
                if line.starts_with("accent") && line.contains('=') {
                    if let Some(hex_start) = line.find('"') {
                        if let Some(hex_end) = line.rfind('"') {
                            if hex_end > hex_start {
                                let hex = &line[hex_start + 1..hex_end];
                                if let Some(rgb) = parse_hex_rgb(hex) {
                                    return rgb;
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    DEFAULT_ACCENT_U8
}

/// Read accent color from Omarchy theme config, with fallback to default cyan (`#4fc3ff`).
pub fn accent_rgb_f32() -> [f32; 3] {
    rgb_u8_to_f32(accent_rgb_u8())
}

/// Serde module serializing `(u8, u8, u8)` as `"#rrggbb"`.
pub mod hex_color {
    use super::{format_hex_rgb, parse_hex_rgb};
    use serde::{de, Deserialize, Deserializer, Serializer};

    pub fn serialize<S>(rgb: &(u8, u8, u8), serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&format_hex_rgb(*rgb))
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<(u8, u8, u8), D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        parse_hex_rgb(&raw).ok_or_else(|| {
            de::Error::custom(format!("invalid hex color {:?}: expected \"#rrggbb\"", raw))
        })
    }
}

mod opt_hex_color {
    use super::{format_hex_rgb, parse_hex_rgb};
    use serde::{de, Deserialize, Deserializer, Serializer};

    pub fn serialize<S>(rgb: &Option<(u8, u8, u8)>, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match rgb {
            Some(c) => serializer.serialize_some(&format_hex_rgb(*c)),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<Option<(u8, u8, u8)>, D::Error>
    where
        D: Deserializer<'de>,
    {
        let opt = Option::<String>::deserialize(deserializer)?;
        match opt {
            Some(raw) => parse_hex_rgb(&raw).map(Some).ok_or_else(|| {
                de::Error::custom(format!("invalid hex color {:?}: expected \"#rrggbb\"", raw))
            }),
            None => Ok(None),
        }
    }
}

/// Lenient `f32` deserializer that accepts both TOML floats and integers (`1` -> `1.0`).
pub(crate) mod lenient_f32 {
    use serde::de::{self, Visitor};
    use serde::{Deserializer, Serializer};
    use std::fmt;

    pub fn serialize<S>(val: &f32, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_f32(*val)
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<f32, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct F32Visitor;

        impl<'de> Visitor<'de> for F32Visitor {
            type Value = f32;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("a floating-point or integer number")
            }

            fn visit_f64<E: de::Error>(self, v: f64) -> Result<f32, E> {
                Ok(v as f32)
            }

            fn visit_i64<E: de::Error>(self, v: i64) -> Result<f32, E> {
                Ok(v as f32)
            }

            fn visit_u64<E: de::Error>(self, v: u64) -> Result<f32, E> {
                Ok(v as f32)
            }
        }

        deserializer.deserialize_any(F32Visitor)
    }
}

pub(crate) mod opt_lenient_f32 {
    use serde::de::{self, Visitor};
    use serde::{Deserializer, Serializer};
    use std::fmt;

    pub fn serialize<S>(val: &Option<f32>, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match val {
            Some(v) => serializer.serialize_some(v),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<Option<f32>, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct OptF32Visitor;

        impl<'de> Visitor<'de> for OptF32Visitor {
            type Value = Option<f32>;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("an optional floating-point or integer number")
            }

            fn visit_none<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(None)
            }

            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(None)
            }

            fn visit_some<D2>(self, deserializer: D2) -> Result<Self::Value, D2::Error>
            where
                D2: Deserializer<'de>,
            {
                super::lenient_f32::deserialize(deserializer).map(Some)
            }

            fn visit_f64<E: de::Error>(self, v: f64) -> Result<Self::Value, E> {
                Ok(Some(v as f32))
            }

            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Self::Value, E> {
                Ok(Some(v as f32))
            }

            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Self::Value, E> {
                Ok(Some(v as f32))
            }
        }

        deserializer.deserialize_option(OptF32Visitor)
    }
}

/// Overall luminance polarity of a theme profile.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ColorSchemeMode {
    #[default]
    Dark,
    Light,
}

/// Full 16-slot ANSI terminal palette serialized as `#rrggbb` strings.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnsiPalette {
    #[serde(with = "hex_color")]
    pub black: (u8, u8, u8),
    #[serde(with = "hex_color")]
    pub red: (u8, u8, u8),
    #[serde(with = "hex_color")]
    pub green: (u8, u8, u8),
    #[serde(with = "hex_color")]
    pub yellow: (u8, u8, u8),
    #[serde(with = "hex_color")]
    pub blue: (u8, u8, u8),
    #[serde(with = "hex_color")]
    pub magenta: (u8, u8, u8),
    #[serde(with = "hex_color")]
    pub cyan: (u8, u8, u8),
    #[serde(with = "hex_color")]
    pub white: (u8, u8, u8),
    #[serde(with = "hex_color")]
    pub bright_black: (u8, u8, u8),
    #[serde(with = "hex_color")]
    pub bright_red: (u8, u8, u8),
    #[serde(with = "hex_color")]
    pub bright_green: (u8, u8, u8),
    #[serde(with = "hex_color")]
    pub bright_yellow: (u8, u8, u8),
    #[serde(with = "hex_color")]
    pub bright_blue: (u8, u8, u8),
    #[serde(with = "hex_color")]
    pub bright_magenta: (u8, u8, u8),
    #[serde(with = "hex_color")]
    pub bright_cyan: (u8, u8, u8),
    #[serde(with = "hex_color")]
    pub bright_white: (u8, u8, u8),
}

impl AnsiPalette {
    /// Look up ANSI color by index `0..=15` (indices `> 15` safely fall back to `self.white`).
    pub fn color(&self, index: u8) -> (u8, u8, u8) {
        match index {
            0 => self.black,
            1 => self.red,
            2 => self.green,
            3 => self.yellow,
            4 => self.blue,
            5 => self.magenta,
            6 => self.cyan,
            7 => self.white,
            8 => self.bright_black,
            9 => self.bright_red,
            10 => self.bright_green,
            11 => self.bright_yellow,
            12 => self.bright_blue,
            13 => self.bright_magenta,
            14 => self.bright_cyan,
            15 => self.bright_white,
            _ => self.white,
        }
    }
}

/// Core UI & chrome surface colors serialized as `#rrggbb` strings.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiColors {
    #[serde(with = "hex_color")]
    pub foreground: (u8, u8, u8),
    #[serde(with = "hex_color")]
    pub background: (u8, u8, u8),
    #[serde(with = "hex_color")]
    pub cursor: (u8, u8, u8),
    #[serde(with = "hex_color")]
    pub selection: (u8, u8, u8),
    #[serde(with = "hex_color")]
    pub link: (u8, u8, u8),
    #[serde(with = "hex_color")]
    pub active_tab: (u8, u8, u8),
    #[serde(with = "hex_color")]
    pub active_panel_border: (u8, u8, u8),
    #[serde(with = "hex_color")]
    pub inactive_panel_border: (u8, u8, u8),
    #[serde(with = "hex_color")]
    pub glass_accent: (u8, u8, u8),
}

/// 3D beveled-glass material and accessibility parameters.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GlassSettings {
    /// Slab material density (`0.45..=0.98`).
    #[serde(with = "lenient_f32")]
    pub glass_density: f32,
    /// Renderer/surface alpha multiplier (`0.35..=1.00`) — scales PRISM's own wgpu surface
    /// alpha output, NOT Wayland/Hyprland compositor window opacity rules.
    #[serde(with = "lenient_f32")]
    pub window_opacity: f32,
    /// Rim Fresnel highlight intensity (`0.0..=2.0`).
    #[serde(with = "lenient_f32")]
    pub fresnel_strength: f32,
    /// Edge/bevel accent glow multiplier (`0.0..=2.0`).
    #[serde(with = "lenient_f32")]
    pub glow_intensity: f32,
    /// Specular glass glint strength (`0.0..=2.0`).
    #[serde(with = "lenient_f32")]
    pub reflection_strength: f32,
    /// Panel border luminance multiplier (`0.0..=2.0`).
    #[serde(with = "lenient_f32")]
    pub border_brightness: f32,
    /// Minimize non-essential carousel/camera motion transitions.
    pub reduced_motion: bool,
    /// Favor high-opacity readable surfaces with minimal background bleed-through.
    pub reduced_transparency: bool,
}

impl Default for GlassSettings {
    fn default() -> Self {
        GlassSettings {
            glass_density: 0.78,
            window_opacity: 0.95,
            fresnel_strength: 1.0,
            glow_intensity: 1.0,
            reflection_strength: 1.0,
            border_brightness: 1.0,
            reduced_motion: false,
            reduced_transparency: false,
        }
    }
}

pub(crate) fn sanitize_f32(val: f32, min: f32, max: f32, default: f32) -> f32 {
    if val.is_finite() {
        val.clamp(min, max)
    } else {
        default.clamp(min, max)
    }
}

impl GlassSettings {
    /// Enforce numeric bounds on every parameter, resetting `NaN`/`±inf` to safe defaults.
    pub fn clamped(self) -> Self {
        let defaults = Self::default();
        GlassSettings {
            glass_density: sanitize_f32(self.glass_density, 0.45, 0.98, defaults.glass_density),
            window_opacity: sanitize_f32(self.window_opacity, 0.35, 1.00, defaults.window_opacity),
            fresnel_strength: sanitize_f32(
                self.fresnel_strength,
                0.0,
                2.0,
                defaults.fresnel_strength,
            ),
            glow_intensity: sanitize_f32(self.glow_intensity, 0.0, 2.0, defaults.glow_intensity),
            reflection_strength: sanitize_f32(
                self.reflection_strength,
                0.0,
                2.0,
                defaults.reflection_strength,
            ),
            border_brightness: sanitize_f32(
                self.border_brightness,
                0.0,
                2.0,
                defaults.border_brightness,
            ),
            reduced_motion: self.reduced_motion,
            reduced_transparency: self.reduced_transparency,
        }
    }
}

/// Complete Personal Glass Profile combining metadata, UI colors, 16-color ANSI palette, and glass settings.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ThemeProfile {
    pub name: String,
    pub display_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    pub mode: ColorSchemeMode,
    pub ui: UiColors,
    pub ansi: AnsiPalette,
    pub glass: GlassSettings,
}

impl Default for ThemeProfile {
    fn default() -> Self {
        Self::omarchy_ice()
    }
}

impl ThemeProfile {
    /// Clamp all numeric settings in this profile to safe bounds.
    pub fn clamped(mut self) -> Self {
        self.glass = self.glass.clamped();
        self
    }

    /// Look up one of the 4 built-in presets by slug (`"omarchy-ice"`, `"obsidian-smoke"`,
    /// `"amber-hud"`, `"high-contrast"`).
    pub fn builtin(name: &str) -> Option<ThemeProfile> {
        match name.trim() {
            "omarchy-ice" => Some(Self::omarchy_ice()),
            "obsidian-smoke" => Some(Self::obsidian_smoke()),
            "amber-hud" => Some(Self::amber_hud()),
            "high-contrast" => Some(Self::high_contrast()),
            _ => None,
        }
    }

    /// Built-in 1: *Omarchy Ice* — ASTRA deep-navy glass synced to live Omarchy accent.
    fn omarchy_ice() -> Self {
        let [ar, ag, ab] = accent_rgb_f32();
        let accent = (
            (ar.clamp(0.0, 1.0) * 255.0).round() as u8,
            (ag.clamp(0.0, 1.0) * 255.0).round() as u8,
            (ab.clamp(0.0, 1.0) * 255.0).round() as u8,
        );

        ThemeProfile {
            name: "omarchy-ice".to_string(),
            display_name: "Omarchy Ice".to_string(),
            base: None,
            mode: ColorSchemeMode::Dark,
            ui: UiColors {
                foreground: (0xeb, 0xf6, 0xff),
                background: (0x08, 0x10, 0x1c),
                cursor: accent,
                selection: (0x1d, 0x3b, 0x58),
                link: (0x5c, 0xc8, 0xff),
                active_tab: accent,
                active_panel_border: accent,
                inactive_panel_border: (0x2a, 0x3f, 0x56),
                glass_accent: accent,
            },
            ansi: AnsiPalette {
                black: (0x0b, 0x12, 0x1e),
                red: (0xe0, 0x52, 0x60),
                green: (0x4c, 0xd9, 0x8c),
                yellow: (0xf0, 0xc6, 0x54),
                blue: (0x4a, 0x9e, 0xff),
                magenta: (0xc6, 0x78, 0xdd),
                cyan: (0x38, 0xd4, 0xe8),
                white: (0xe5, 0xe5, 0xe5),
                bright_black: (0x6b, 0x7a, 0x8f),
                bright_red: (0xff, 0x6b, 0x7a),
                bright_green: (0x6e, 0xf2, 0xa8),
                bright_yellow: (0xff, 0xe0, 0x73),
                bright_blue: (0x73, 0xb8, 0xff),
                bright_magenta: (0xe0, 0x96, 0xf7),
                bright_cyan: (0x6b, 0xeb, 0xff),
                bright_white: (0xff, 0xff, 0xff),
            },
            glass: GlassSettings {
                glass_density: 0.78,
                window_opacity: 0.95,
                fresnel_strength: 1.0,
                glow_intensity: 1.0,
                reflection_strength: 1.0,
                border_brightness: 1.0,
                reduced_motion: false,
                reduced_transparency: false,
            },
        }
    }

    /// Built-in 2: *Obsidian Smoke* — deeper dark obsidian glass with `#9be7ff` silver-cyan rim.
    fn obsidian_smoke() -> Self {
        let highlight = (0x9b, 0xe7, 0xff);
        ThemeProfile {
            name: "obsidian-smoke".to_string(),
            display_name: "Obsidian Smoke".to_string(),
            base: None,
            mode: ColorSchemeMode::Dark,
            ui: UiColors {
                foreground: (0xe4, 0xec, 0xf2),
                background: (0x09, 0x0b, 0x10),
                cursor: highlight,
                selection: (0x22, 0x2c, 0x3a),
                link: (0x82, 0xd8, 0xf8),
                active_tab: highlight,
                active_panel_border: highlight,
                inactive_panel_border: (0x2a, 0x31, 0x3d),
                glass_accent: highlight,
            },
            ansi: AnsiPalette {
                black: (0x10, 0x13, 0x1a),
                red: (0xd8, 0x5c, 0x6a),
                green: (0x5a, 0xc8, 0x98),
                yellow: (0xdc, 0xbe, 0x72),
                blue: (0x63, 0xa4, 0xe8),
                magenta: (0xb3, 0x84, 0xd8),
                cyan: (0x6c, 0xd4, 0xe8),
                white: (0xd4, 0xdc, 0xe4),
                bright_black: (0x5c, 0x65, 0x73),
                bright_red: (0xf2, 0x79, 0x88),
                bright_green: (0x7c, 0xe3, 0xb5),
                bright_yellow: (0xf2, 0xd6, 0x8c),
                bright_blue: (0x89, 0xc2, 0xff),
                bright_magenta: (0xce, 0xa2, 0xf0),
                bright_cyan: highlight,
                bright_white: (0xf5, 0xf9, 0xfc),
            },
            glass: GlassSettings {
                glass_density: 0.86,
                window_opacity: 0.96,
                fresnel_strength: 0.90,
                glow_intensity: 0.85,
                reflection_strength: 0.95,
                border_brightness: 0.95,
                reduced_motion: false,
                reduced_transparency: false,
            },
        }
    }

    /// Built-in 3: *Amber HUD* — tactical warm amber glass with `#ffbb66`/`#ff9f43` phosphor accents.
    fn amber_hud() -> Self {
        ThemeProfile {
            name: "amber-hud".to_string(),
            display_name: "Amber HUD".to_string(),
            base: None,
            mode: ColorSchemeMode::Dark,
            ui: UiColors {
                foreground: (0xff, 0xe8, 0xc8),
                background: (0x14, 0x0e, 0x08),
                cursor: (0xff, 0xbb, 0x66),
                selection: (0x3d, 0x29, 0x12),
                link: (0xff, 0xbb, 0x66),
                active_tab: (0xff, 0xbb, 0x66),
                active_panel_border: (0xff, 0x9f, 0x43),
                inactive_panel_border: (0x4a, 0x35, 0x1e),
                glass_accent: (0xff, 0x9f, 0x43),
            },
            ansi: AnsiPalette {
                black: (0x1a, 0x12, 0x0a),
                red: (0xe8, 0x5d, 0x44),
                green: (0x9e, 0xc8, 0x52),
                yellow: (0xff, 0xb3, 0x40),
                blue: (0x6d, 0xa3, 0xc7),
                magenta: (0xd9, 0x7b, 0x8c),
                cyan: (0x7a, 0xc7, 0xa8),
                white: (0xf0, 0xd7, 0xb6),
                bright_black: (0x78, 0x5e, 0x42),
                bright_red: (0xff, 0x7a, 0x5c),
                bright_green: (0xbb, 0xe3, 0x6d),
                bright_yellow: (0xff, 0xcc, 0x66),
                bright_blue: (0x8e, 0xc0, 0xe4),
                bright_magenta: (0xf2, 0x99, 0xa8),
                bright_cyan: (0x99, 0xe3, 0xc4),
                bright_white: (0xff, 0xf3, 0xe0),
            },
            glass: GlassSettings {
                glass_density: 0.80,
                window_opacity: 0.95,
                fresnel_strength: 1.05,
                glow_intensity: 1.15,
                reflection_strength: 0.90,
                border_brightness: 1.10,
                reduced_motion: false,
                reduced_transparency: false,
            },
        }
    }

    /// Built-in 4: *High Contrast* — accessibility dark preset with WCAG AAA contrast.
    fn high_contrast() -> Self {
        ThemeProfile {
            name: "high-contrast".to_string(),
            display_name: "High Contrast".to_string(),
            base: None,
            mode: ColorSchemeMode::Dark,
            ui: UiColors {
                foreground: (0xff, 0xff, 0xff),
                background: (0x00, 0x00, 0x00),
                cursor: (0xff, 0xe6, 0x00),
                selection: (0x1f, 0x4f, 0x99),
                link: (0x4d, 0xd2, 0xff),
                active_tab: (0x00, 0xe5, 0xff),
                active_panel_border: (0x00, 0xe5, 0xff),
                inactive_panel_border: (0x7a, 0x86, 0x94),
                glass_accent: (0x00, 0xe5, 0xff),
            },
            ansi: AnsiPalette {
                black: (0x00, 0x00, 0x00),
                red: (0xff, 0x4d, 0x4d),
                green: (0x33, 0xe6, 0x66),
                yellow: (0xff, 0xd9, 0x1a),
                blue: (0x4d, 0xa6, 0xff),
                magenta: (0xff, 0x66, 0xe6),
                cyan: (0x1a, 0xf2, 0xff),
                white: (0xf2, 0xf2, 0xf2),
                bright_black: (0x99, 0x99, 0x99),
                bright_red: (0xff, 0x80, 0x80),
                bright_green: (0x73, 0xff, 0x99),
                bright_yellow: (0xff, 0xeb, 0x66),
                bright_blue: (0x80, 0xc1, 0xff),
                bright_magenta: (0xff, 0x99, 0xf0),
                bright_cyan: (0x80, 0xf8, 0xff),
                bright_white: (0xff, 0xff, 0xff),
            },
            glass: GlassSettings {
                glass_density: 0.96,
                window_opacity: 1.0,
                fresnel_strength: 0.25,
                glow_intensity: 0.20,
                reflection_strength: 0.15,
                border_brightness: 1.35,
                reduced_motion: false,
                reduced_transparency: true,
            },
        }
    }
}

/// Partial `[ui]` overrides for `ThemePatch`.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiColorsPatch {
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex_color")]
    pub foreground: Option<(u8, u8, u8)>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex_color")]
    pub background: Option<(u8, u8, u8)>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex_color")]
    pub cursor: Option<(u8, u8, u8)>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex_color")]
    pub selection: Option<(u8, u8, u8)>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex_color")]
    pub link: Option<(u8, u8, u8)>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex_color")]
    pub active_tab: Option<(u8, u8, u8)>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex_color")]
    pub active_panel_border: Option<(u8, u8, u8)>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex_color")]
    pub inactive_panel_border: Option<(u8, u8, u8)>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex_color")]
    pub glass_accent: Option<(u8, u8, u8)>,
}

impl UiColorsPatch {
    fn apply_over(self, base: UiColors) -> UiColors {
        UiColors {
            foreground: self.foreground.unwrap_or(base.foreground),
            background: self.background.unwrap_or(base.background),
            cursor: self.cursor.unwrap_or(base.cursor),
            selection: self.selection.unwrap_or(base.selection),
            link: self.link.unwrap_or(base.link),
            active_tab: self.active_tab.unwrap_or(base.active_tab),
            active_panel_border: self.active_panel_border.unwrap_or(base.active_panel_border),
            inactive_panel_border: self
                .inactive_panel_border
                .unwrap_or(base.inactive_panel_border),
            glass_accent: self.glass_accent.unwrap_or(base.glass_accent),
        }
    }
}

/// Partial `[ansi]` overrides for `ThemePatch`.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AnsiPalettePatch {
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex_color")]
    pub black: Option<(u8, u8, u8)>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex_color")]
    pub red: Option<(u8, u8, u8)>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex_color")]
    pub green: Option<(u8, u8, u8)>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex_color")]
    pub yellow: Option<(u8, u8, u8)>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex_color")]
    pub blue: Option<(u8, u8, u8)>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex_color")]
    pub magenta: Option<(u8, u8, u8)>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex_color")]
    pub cyan: Option<(u8, u8, u8)>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex_color")]
    pub white: Option<(u8, u8, u8)>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex_color")]
    pub bright_black: Option<(u8, u8, u8)>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex_color")]
    pub bright_red: Option<(u8, u8, u8)>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex_color")]
    pub bright_green: Option<(u8, u8, u8)>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex_color")]
    pub bright_yellow: Option<(u8, u8, u8)>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex_color")]
    pub bright_blue: Option<(u8, u8, u8)>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex_color")]
    pub bright_magenta: Option<(u8, u8, u8)>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex_color")]
    pub bright_cyan: Option<(u8, u8, u8)>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_hex_color")]
    pub bright_white: Option<(u8, u8, u8)>,
}

impl AnsiPalettePatch {
    fn apply_over(self, base: AnsiPalette) -> AnsiPalette {
        AnsiPalette {
            black: self.black.unwrap_or(base.black),
            red: self.red.unwrap_or(base.red),
            green: self.green.unwrap_or(base.green),
            yellow: self.yellow.unwrap_or(base.yellow),
            blue: self.blue.unwrap_or(base.blue),
            magenta: self.magenta.unwrap_or(base.magenta),
            cyan: self.cyan.unwrap_or(base.cyan),
            white: self.white.unwrap_or(base.white),
            bright_black: self.bright_black.unwrap_or(base.bright_black),
            bright_red: self.bright_red.unwrap_or(base.bright_red),
            bright_green: self.bright_green.unwrap_or(base.bright_green),
            bright_yellow: self.bright_yellow.unwrap_or(base.bright_yellow),
            bright_blue: self.bright_blue.unwrap_or(base.bright_blue),
            bright_magenta: self.bright_magenta.unwrap_or(base.bright_magenta),
            bright_cyan: self.bright_cyan.unwrap_or(base.bright_cyan),
            bright_white: self.bright_white.unwrap_or(base.bright_white),
        }
    }
}

/// Partial `[glass]` overrides for `ThemePatch`.
#[derive(Copy, Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GlassSettingsPatch {
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_lenient_f32")]
    pub glass_density: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_lenient_f32")]
    pub window_opacity: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_lenient_f32")]
    pub fresnel_strength: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_lenient_f32")]
    pub glow_intensity: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_lenient_f32")]
    pub reflection_strength: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none", with = "opt_lenient_f32")]
    pub border_brightness: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reduced_motion: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reduced_transparency: Option<bool>,
}

impl GlassSettingsPatch {
    fn apply_over(self, base: GlassSettings) -> GlassSettings {
        GlassSettings {
            glass_density: self.glass_density.unwrap_or(base.glass_density),
            window_opacity: self.window_opacity.unwrap_or(base.window_opacity),
            fresnel_strength: self.fresnel_strength.unwrap_or(base.fresnel_strength),
            glow_intensity: self.glow_intensity.unwrap_or(base.glow_intensity),
            reflection_strength: self.reflection_strength.unwrap_or(base.reflection_strength),
            border_brightness: self.border_brightness.unwrap_or(base.border_brightness),
            reduced_motion: self.reduced_motion.unwrap_or(base.reduced_motion),
            reduced_transparency: self
                .reduced_transparency
                .unwrap_or(base.reduced_transparency),
        }
        .clamped()
    }
}

/// Partial user theme document supporting `base = "<preset>"` inheritance.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemePatch {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<ColorSchemeMode>,
    pub ui: UiColorsPatch,
    pub ansi: AnsiPalettePatch,
    pub glass: GlassSettingsPatch,
}

impl ThemePatch {
    /// Resolve this partial patch against its `base` preset (defaults to `"omarchy-ice"`)
    /// and clamp all numeric values.
    pub fn resolve(self) -> ThemeProfile {
        let base_slug = self.base.as_deref().unwrap_or("omarchy-ice");
        let base_profile = ThemeProfile::builtin(base_slug).unwrap_or_default();

        ThemeProfile {
            name: self.name.unwrap_or(base_profile.name),
            display_name: self.display_name.unwrap_or(base_profile.display_name),
            base: self.base,
            mode: self.mode.unwrap_or(base_profile.mode),
            ui: self.ui.apply_over(base_profile.ui),
            ansi: self.ansi.apply_over(base_profile.ansi),
            glass: self.glass.apply_over(base_profile.glass),
        }
        .clamped()
    }
}

/// Default custom themes directory: `~/.config/prism-term/themes`.
pub fn default_themes_dir() -> Option<PathBuf> {
    dirs_home().map(|home| home.join(".config/prism-term/themes"))
}

/// Parse a full or partial theme TOML document into a clamped `ThemeProfile`.
pub fn parse_theme_toml(content: &str) -> Result<ThemeProfile, String> {
    let patch: ThemePatch =
        toml::from_str(content).map_err(|e| format!("Invalid theme TOML: {}", e))?;
    Ok(patch.resolve())
}

/// Load a `ThemeProfile` from a TOML file on disk, applying `base` inheritance and clamping.
pub fn load_theme_from_path(path: &Path) -> Result<ThemeProfile, String> {
    let content = std::fs::read_to_string(path)
        .map_err(|e| format!("Failed to read theme file {:?}: {}", path, e))?;
    parse_theme_toml(&content)
}

/// Atomically save a clamped `ThemeProfile` to `path` via a sibling temp file and rename.
pub fn save_theme_to_path(path: &Path, profile: &ThemeProfile) -> Result<(), String> {
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };

    std::fs::create_dir_all(parent)
        .map_err(|e| format!("Failed to create themes directory {:?}: {}", parent, e))?;

    let clamped = profile.clone().clamped();
    let serialized = toml::to_string_pretty(&clamped)
        .map_err(|e| format!("Failed to serialize theme TOML: {}", e))?;

    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("theme.toml");
    let seq = TMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(".{}.tmp.{}.{}", file_name, std::process::id(), seq));

    if let Err(e) = std::fs::write(&tmp_path, serialized) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!("Failed to write theme temp file: {}", e));
    }

    if let Err(e) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!("Failed to rename theme file into place: {}", e));
    }

    Ok(())
}

/// List all available theme names: the 4 built-in presets followed by sorted custom
/// `*.toml` stems from `themes_dir`, deduplicated.
pub fn list_available_themes(themes_dir: Option<&Path>) -> Vec<String> {
    let mut names: Vec<String> = BUILTIN_THEME_NAMES
        .iter()
        .map(|s| (*s).to_string())
        .collect();

    if let Some(dir) = themes_dir {
        if let Ok(entries) = std::fs::read_dir(dir) {
            let mut custom = Vec::new();
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if file_name.starts_with('.') {
                    continue;
                }
                let is_toml = path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .map(|ext| ext.eq_ignore_ascii_case("toml"))
                    .unwrap_or(false);
                if !is_toml {
                    continue;
                }
                if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                    if !stem.is_empty() {
                        custom.push(stem.to_string());
                    }
                }
            }

            custom.sort();
            custom.dedup();

            for stem in custom {
                if !names.contains(&stem) {
                    names.push(stem);
                }
            }
        }
    }

    names
}

fn is_safe_theme_slug(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains('\0')
}

/// Resolve a theme by name:
/// 1. Custom file `<themes_dir>/<name>.toml` if present and valid
/// 2. Built-in preset matching `name`
/// 3. Fallback to built-in `"omarchy-ice"`
pub fn resolve_theme(name: &str, themes_dir: Option<&Path>) -> ThemeProfile {
    let slug = name.trim();

    if is_safe_theme_slug(slug) {
        if let Some(dir) = themes_dir {
            let custom_path = dir.join(format!("{}.toml", slug));
            if custom_path.is_file() {
                match load_theme_from_path(&custom_path) {
                    Ok(profile) => return profile,
                    Err(err) => {
                        log::warn!(
                            "Failed to load custom theme {:?}, falling back: {}",
                            custom_path,
                            err
                        );
                    }
                }
            }
        }
    }

    ThemeProfile::builtin(slug).unwrap_or_default()
}

/// Get home directory safely.
fn dirs_home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .and_then(|h| {
            let p = PathBuf::from(h);
            if p.is_absolute() {
                Some(p)
            } else {
                None
            }
        })
        .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn test_hex_to_rgb_f32_valid() {
        let rgb = hex_to_rgb_f32("#4fc3ff").unwrap();
        assert!((rgb[0] - 0.31).abs() < 0.01);
        assert!((rgb[1] - 0.76).abs() < 0.01);
        assert!((rgb[2] - 1.0).abs() < 0.01);
    }

    #[test]
    fn test_hex_to_rgb_f32_uppercase() {
        let rgb = hex_to_rgb_f32("#FF0000").unwrap();
        assert!((rgb[0] - 1.0).abs() < 0.01);
        assert!((rgb[1] - 0.0).abs() < 0.01);
        assert!((rgb[2] - 0.0).abs() < 0.01);
    }

    #[test]
    fn test_hex_to_rgb_f32_invalid() {
        assert!(hex_to_rgb_f32("not_hex").is_none());
        assert!(hex_to_rgb_f32("#fff").is_none());
        assert!(hex_to_rgb_f32("#gggggg").is_none());
        assert!(hex_to_rgb_f32("##4fc3ff").is_none());
        assert!(hex_to_rgb_f32("#ąąą").is_none());
    }

    #[test]
    fn test_accent_rgb_f32_fallback() {
        let rgb = accent_rgb_f32();
        assert!((0.0..=1.0).contains(&rgb[0]));
        assert!((0.0..=1.0).contains(&rgb[1]));
        assert!((0.0..=1.0).contains(&rgb[2]));
    }

    #[test]
    fn test_hex_color_parse_and_format() {
        assert_eq!(parse_hex_rgb("#4fc3ff"), Some((0x4f, 0xc3, 0xff)));
        assert_eq!(parse_hex_rgb("9BE7FF"), Some((0x9b, 0xe7, 0xff)));
        assert_eq!(format_hex_rgb((0x4f, 0xc3, 0xff)), "#4fc3ff");
        assert_eq!(format_hex_rgb((0x00, 0x0a, 0xff)), "#000aff");
    }

    #[test]
    fn test_all_four_builtin_presets_valid_and_distinct() {
        let mut presets = Vec::new();
        for &slug in &BUILTIN_THEME_NAMES {
            let p = ThemeProfile::builtin(slug)
                .unwrap_or_else(|| panic!("missing builtin preset {}", slug));
            assert_eq!(p.name, slug);
            assert!(!p.display_name.is_empty());
            assert_eq!(p.clone().clamped(), p);
            for idx in 0..=15 {
                let _ = p.ansi.color(idx);
            }
            assert_eq!(p.ansi.color(99), p.ansi.white);
            presets.push(p);
        }

        // Ensure all 4 built-ins have distinct UI palettes and glass settings
        for i in 0..presets.len() {
            for j in (i + 1)..presets.len() {
                assert_ne!(presets[i].name, presets[j].name);
                assert_ne!(presets[i].display_name, presets[j].display_name);
                assert_ne!(presets[i].ui, presets[j].ui);
                assert_ne!(presets[i].ansi, presets[j].ansi);
            }
        }

        let hc = ThemeProfile::builtin("high-contrast").unwrap();
        assert_eq!(hc.ui.foreground, (0xff, 0xff, 0xff));
        assert_eq!(hc.ui.background, (0x00, 0x00, 0x00));
        assert_eq!(hc.glass.glass_density, 0.96);
        assert_eq!(hc.glass.window_opacity, 1.0);
        assert!(hc.glass.reduced_transparency);

        assert!(ThemeProfile::builtin("non-existent-preset").is_none());
    }

    #[test]
    fn test_partial_toml_inheritance_amber_hud() {
        let amber = ThemeProfile::builtin("amber-hud").unwrap();

        let partial = r##"
base = "amber-hud"

[ui]
glass_accent = "#ffaa22"

[glass]
glass_density = 0.91
"##;

        let resolved = parse_theme_toml(partial).unwrap();

        // Overridden fields
        assert_eq!(resolved.base, Some("amber-hud".to_string()));
        assert_eq!(resolved.ui.glass_accent, (0xff, 0xaa, 0x22));
        assert!((resolved.glass.glass_density - 0.91).abs() < 1e-6);

        // Every other field must match Amber HUD intact
        assert_eq!(resolved.name, amber.name);
        assert_eq!(resolved.display_name, amber.display_name);
        assert_eq!(resolved.mode, amber.mode);
        assert_eq!(resolved.ansi, amber.ansi);

        assert_eq!(resolved.ui.foreground, amber.ui.foreground);
        assert_eq!(resolved.ui.background, amber.ui.background);
        assert_eq!(resolved.ui.cursor, amber.ui.cursor);
        assert_eq!(resolved.ui.selection, amber.ui.selection);
        assert_eq!(resolved.ui.link, amber.ui.link);
        assert_eq!(resolved.ui.active_tab, amber.ui.active_tab);
        assert_eq!(
            resolved.ui.active_panel_border,
            amber.ui.active_panel_border
        );
        assert_eq!(
            resolved.ui.inactive_panel_border,
            amber.ui.inactive_panel_border
        );

        assert_eq!(resolved.glass.window_opacity, amber.glass.window_opacity);
        assert_eq!(
            resolved.glass.fresnel_strength,
            amber.glass.fresnel_strength
        );
        assert_eq!(resolved.glass.glow_intensity, amber.glass.glow_intensity);
        assert_eq!(
            resolved.glass.reflection_strength,
            amber.glass.reflection_strength
        );
        assert_eq!(
            resolved.glass.border_brightness,
            amber.glass.border_brightness
        );
        assert_eq!(resolved.glass.reduced_motion, amber.glass.reduced_motion);
        assert_eq!(
            resolved.glass.reduced_transparency,
            amber.glass.reduced_transparency
        );
    }

    #[test]
    fn test_glass_settings_clamping_and_nan_protection() {
        let low = GlassSettings {
            glass_density: 0.10,
            window_opacity: -0.5,
            fresnel_strength: -1.0,
            glow_intensity: -0.1,
            reflection_strength: -5.0,
            border_brightness: -2.0,
            reduced_motion: true,
            reduced_transparency: false,
        }
        .clamped();
        assert_eq!(low.glass_density, 0.45);
        assert_eq!(low.window_opacity, 0.35);
        assert_eq!(low.fresnel_strength, 0.0);
        assert_eq!(low.glow_intensity, 0.0);
        assert_eq!(low.reflection_strength, 0.0);
        assert_eq!(low.border_brightness, 0.0);
        assert!(low.reduced_motion);

        let high = GlassSettings {
            glass_density: 5.0,
            window_opacity: 2.5,
            fresnel_strength: 9.0,
            glow_intensity: 3.0,
            reflection_strength: 4.0,
            border_brightness: 10.0,
            reduced_motion: false,
            reduced_transparency: true,
        }
        .clamped();
        assert_eq!(high.glass_density, 0.98);
        assert_eq!(high.window_opacity, 1.0);
        assert_eq!(high.fresnel_strength, 2.0);
        assert_eq!(high.glow_intensity, 2.0);
        assert_eq!(high.reflection_strength, 2.0);
        assert_eq!(high.border_brightness, 2.0);
        assert!(high.reduced_transparency);

        let defaults = GlassSettings::default();
        let non_finite = GlassSettings {
            glass_density: f32::NAN,
            window_opacity: f32::INFINITY,
            fresnel_strength: f32::NEG_INFINITY,
            glow_intensity: f32::NAN,
            reflection_strength: f32::INFINITY,
            border_brightness: f32::NAN,
            reduced_motion: false,
            reduced_transparency: false,
        }
        .clamped();
        assert_eq!(non_finite, defaults);

        // Also test TOML nan/inf literals + out-of-range clamping through parse_theme_toml
        let toml_nan = r#"
base = "obsidian-smoke"
[glass]
glass_density = nan
window_opacity = 0.05
fresnel_strength = 99.0
glow_intensity = inf
"#;
        let parsed = parse_theme_toml(toml_nan).unwrap();
        assert_eq!(parsed.glass.glass_density, defaults.glass_density);
        assert_eq!(parsed.glass.window_opacity, 0.35);
        assert_eq!(parsed.glass.fresnel_strength, 2.0);
        assert_eq!(parsed.glass.glow_intensity, defaults.glow_intensity);
    }

    #[test]
    fn test_atomic_save_and_load_roundtrip() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("cyber-smoke.toml");

        let mut profile = ThemeProfile::builtin("obsidian-smoke").unwrap();
        profile.name = "cyber-smoke".to_string();
        profile.display_name = "Cyber Smoke".to_string();
        profile.base = Some("obsidian-smoke".to_string());
        profile.ui.glass_accent = (0x4f, 0xc3, 0xff);

        save_theme_to_path(&path, &profile).unwrap();

        // Raw file contains human-readable #rrggbb strings and no leftover temp files
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(raw.contains("glass_accent = \"#4fc3ff\""));
        assert!(raw.contains("mode = \"dark\""));

        let entries: Vec<String> = std::fs::read_dir(tmp.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec!["cyber-smoke.toml".to_string()]);

        let loaded = load_theme_from_path(&path).unwrap();
        assert_eq!(loaded, profile);
    }

    #[test]
    fn test_list_available_themes_and_resolve_theme() {
        let tmp = TempDir::new().unwrap();
        let themes_dir = tmp.path();

        // Write two custom themes + one overriding a built-in + hidden/non-toml files
        std::fs::write(
            themes_dir.join("zenith-glass.toml"),
            r##"
name = "zenith-glass"
display_name = "Zenith Glass"
base = "obsidian-smoke"
[ui]
glass_accent = "#00ffcc"
"##,
        )
        .unwrap();

        std::fs::write(
            themes_dir.join("aurora.toml"),
            r##"
name = "aurora"
display_name = "Aurora"
base = "omarchy-ice"
"##,
        )
        .unwrap();

        std::fs::write(
            themes_dir.join("amber-hud.toml"),
            r##"
name = "amber-hud"
display_name = "Custom Amber HUD"
base = "amber-hud"
[glass]
glass_density = 0.92
"##,
        )
        .unwrap();

        std::fs::write(themes_dir.join(".hidden.toml"), "ignored").unwrap();
        std::fs::write(themes_dir.join("notes.txt"), "ignored").unwrap();

        let listed = list_available_themes(Some(themes_dir));
        assert_eq!(
            listed,
            vec![
                "omarchy-ice",
                "obsidian-smoke",
                "amber-hud",
                "high-contrast",
                "aurora",
                "zenith-glass",
            ]
        );

        // Custom file takes priority over built-in with same name
        let resolved_amber = resolve_theme("amber-hud", Some(themes_dir));
        assert_eq!(resolved_amber.display_name, "Custom Amber HUD");
        assert!((resolved_amber.glass.glass_density - 0.92).abs() < 1e-6);

        // Custom-only theme resolves
        let resolved_zenith = resolve_theme("zenith-glass", Some(themes_dir));
        assert_eq!(resolved_zenith.ui.glass_accent, (0x00, 0xff, 0xcc));

        // Built-in without custom file resolves to built-in
        let resolved_hc = resolve_theme("high-contrast", Some(themes_dir));
        assert_eq!(resolved_hc, ThemeProfile::builtin("high-contrast").unwrap());

        // Unknown name and path-traversal attempts fall back safely to omarchy-ice
        let expected_fallback = ThemeProfile::builtin("omarchy-ice").unwrap();
        assert_eq!(
            resolve_theme("does-not-exist", Some(themes_dir)),
            expected_fallback
        );
        assert_eq!(
            resolve_theme("../zenith-glass", Some(themes_dir)),
            expected_fallback
        );
    }

    #[test]
    fn test_bundled_sample_themes_parse_and_roundtrip() {
        let themes_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("themes");
        let expected = [
            ("dracula.toml", "dracula"),
            ("nord.toml", "nord"),
            ("catppuccin-mocha.toml", "catppuccin-mocha"),
        ];

        for (file_name, expected_slug) in expected {
            let path = themes_dir.join(file_name);
            let raw = std::fs::read_to_string(&path)
                .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));

            // Verify every ThemeProfile field is explicitly present (no missing keys).
            let parsed_direct: ThemeProfile = toml::from_str(&raw)
                .unwrap_or_else(|e| panic!("failed to parse {} directly: {e}", path.display()));
            assert_eq!(parsed_direct.name, expected_slug);
            assert_eq!(parsed_direct.clone().clamped(), parsed_direct);

            // Verify load_theme_from_path agrees and round-trips cleanly.
            let loaded = load_theme_from_path(&path)
                .unwrap_or_else(|e| panic!("load_theme_from_path({}) failed: {e}", path.display()));
            assert_eq!(loaded, parsed_direct);

            let serialized = toml::to_string_pretty(&loaded)
                .unwrap_or_else(|e| panic!("failed to serialize {}: {e}", path.display()));
            let roundtripped: ThemeProfile = toml::from_str(&serialized)
                .unwrap_or_else(|e| panic!("failed to re-parse {}: {e}", path.display()));
            assert_eq!(roundtripped, loaded);
        }
    }
}
