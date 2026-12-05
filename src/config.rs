//! PRISM Terminal configuration (`serde` + `toml`, v0.4 schema with 100% v0.3 compatibility).

use crate::i18n::Lang;
use crate::layout::ViewMode;
use crate::theme::{lenient_f32, opt_lenient_f32, sanitize_f32};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static CFG_TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn default_active_theme() -> String {
    "omarchy-ice".to_string()
}

fn default_font_size() -> f32 {
    15.0
}

fn default_line_height() -> f32 {
    1.33
}

fn default_glass_density() -> f32 {
    0.78
}

fn default_window_opacity() -> f32 {
    0.95
}

fn default_view_mode() -> ViewMode {
    ViewMode::Orbit3D
}

fn default_startup_panels() -> usize {
    3
}

mod opt_lang_serde {
    use crate::i18n::Lang;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S>(lang: &Option<Lang>, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match lang {
            Some(l) => serializer.serialize_some(l.code()),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<Option<Lang>, D::Error>
    where
        D: Deserializer<'de>,
    {
        let opt = Option::<String>::deserialize(deserializer)?;
        Ok(opt.and_then(|s| Lang::parse_loose(&s)))
    }
}

mod view_mode_serde {
    use crate::layout::ViewMode;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S>(mode: &ViewMode, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let label = match mode {
            ViewMode::Orbit3D => "Orbit3D",
            ViewMode::Flip3D => "Flip3D",
            ViewMode::Grid => "Grid",
            ViewMode::Focus => "Focus",
        };
        serializer.serialize_str(label)
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<ViewMode, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        Ok(parse_view_mode(&raw))
    }

    pub(super) fn parse_view_mode(raw: &str) -> ViewMode {
        match raw.trim().to_ascii_lowercase().as_str() {
            "flip3d" | "flip" => ViewMode::Flip3D,
            "grid" => ViewMode::Grid,
            "focus" => ViewMode::Focus,
            _ => ViewMode::Orbit3D,
        }
    }
}

mod opt_view_mode_serde {
    use super::view_mode_serde::parse_view_mode;
    use crate::layout::ViewMode;
    use serde::{Deserialize, Deserializer};

    pub fn deserialize<'de, D>(deserializer: D) -> Result<Option<ViewMode>, D::Error>
    where
        D: Deserializer<'de>,
    {
        let opt = Option::<String>::deserialize(deserializer)?;
        Ok(opt.map(|s| parse_view_mode(&s)))
    }
}

mod lenient_panels {
    use serde::de::{self, Visitor};
    use serde::{Deserializer, Serializer};
    use std::fmt;

    pub fn serialize<S>(val: &usize, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_u64(*val as u64)
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<usize, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct PanelsVisitor;

        impl<'de> Visitor<'de> for PanelsVisitor {
            type Value = usize;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("a panel count integer or number")
            }

            fn visit_u64<E: de::Error>(self, v: u64) -> Result<usize, E> {
                Ok(v.clamp(1, 16) as usize)
            }

            fn visit_i64<E: de::Error>(self, v: i64) -> Result<usize, E> {
                Ok(v.clamp(1, 16) as usize)
            }

            fn visit_f64<E: de::Error>(self, v: f64) -> Result<usize, E> {
                if v.is_finite() {
                    Ok((v.round() as i64).clamp(1, 16) as usize)
                } else {
                    Ok(super::default_startup_panels())
                }
            }
        }

        deserializer.deserialize_any(PanelsVisitor)
    }
}

mod opt_lenient_panels {
    use serde::de::{self, Visitor};
    use serde::Deserializer;
    use std::fmt;

    pub fn deserialize<'de, D>(deserializer: D) -> Result<Option<usize>, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct OptPanelsVisitor;

        impl<'de> Visitor<'de> for OptPanelsVisitor {
            type Value = Option<usize>;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("an optional panel count")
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
                super::lenient_panels::deserialize(deserializer).map(Some)
            }

            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Self::Value, E> {
                Ok(Some(v.clamp(1, 16) as usize))
            }

            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Self::Value, E> {
                Ok(Some(v.clamp(1, 16) as usize))
            }

            fn visit_f64<E: de::Error>(self, v: f64) -> Result<Self::Value, E> {
                if v.is_finite() {
                    Ok(Some((v.round() as i64).clamp(1, 16) as usize))
                } else {
                    Ok(Some(super::default_startup_panels()))
                }
            }
        }

        deserializer.deserialize_option(OptPanelsVisitor)
    }
}

/// PRISM Terminal configuration (v0.4 schema, backward-compatible with v0.3 `config.toml`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrismConfig {
    /// Active theme slug (`"omarchy-ice"`, `"obsidian-smoke"`, `"amber-hud"`, `"high-contrast"`,
    /// or a custom stem under `~/.config/prism-term/themes/`).
    #[serde(default = "default_active_theme")]
    pub active_theme: String,
    /// Optional UI language override (`"en"`, `"pl"`, `"de"`, `"es"`, `"fr"`).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "opt_lang_serde"
    )]
    pub language: Option<Lang>,
    /// Optional monospace font family override (uses system monospace fallback when `None`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_family: Option<String>,
    /// Terminal font size in pixels (`8.0..=72.0`, default `15.0`).
    #[serde(default = "default_font_size", with = "lenient_f32")]
    pub font_size: f32,
    /// Terminal line-height multiplier (`1.0..=2.2`, default `1.33`).
    #[serde(default = "default_line_height", with = "lenient_f32")]
    pub line_height: f32,
    /// Slab beveled-glass density (`0.45..=0.98`, default `0.78`).
    #[serde(default = "default_glass_density", with = "lenient_f32")]
    pub glass_density: f32,
    /// Renderer/surface alpha multiplier (`0.35..=1.0`, default `0.95`) — controls wgpu surface
    /// alpha output, NOT Wayland/Hyprland compositor window opacity.
    #[serde(default = "default_window_opacity", with = "lenient_f32")]
    pub window_opacity: f32,
    /// Initial workspace camera layout (`Orbit3D`, `Flip3D`, `Grid`, `Focus`).
    #[serde(default = "default_view_mode", with = "view_mode_serde")]
    pub default_view: ViewMode,
    /// Number of panels opened at startup (`1..=16`, default `3`).
    #[serde(default = "default_startup_panels", with = "lenient_panels")]
    pub startup_panels: usize,
    /// Automatically spawn a new panel when entering a different Git project root.
    #[serde(default)]
    pub auto_panel_on_project_change: bool,
    /// Reduce carousel/camera animation motion.
    #[serde(default)]
    pub reduced_motion: bool,
    /// Reduce glass transparency for high readability.
    #[serde(default)]
    pub reduced_transparency: bool,
}

impl Default for PrismConfig {
    fn default() -> Self {
        PrismConfig {
            active_theme: default_active_theme(),
            language: None,
            font_family: None,
            font_size: default_font_size(),
            line_height: default_line_height(),
            glass_density: default_glass_density(),
            window_opacity: default_window_opacity(),
            default_view: default_view_mode(),
            startup_panels: default_startup_panels(),
            auto_panel_on_project_change: false,
            reduced_motion: false,
            reduced_transparency: false,
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct PrismConfigPatch {
    active_theme: Option<String>,
    #[serde(with = "opt_lang_serde")]
    language: Option<Lang>,
    font_family: Option<String>,
    #[serde(with = "opt_lenient_f32")]
    font_size: Option<f32>,
    #[serde(with = "opt_lenient_f32")]
    line_height: Option<f32>,
    #[serde(with = "opt_lenient_f32")]
    glass_density: Option<f32>,
    #[serde(with = "opt_lenient_f32")]
    window_opacity: Option<f32>,
    #[serde(with = "opt_view_mode_serde")]
    default_view: Option<ViewMode>,
    #[serde(with = "opt_lenient_panels")]
    startup_panels: Option<usize>,
    auto_panel_on_project_change: Option<bool>,
    reduced_motion: Option<bool>,
    reduced_transparency: Option<bool>,
}

impl PrismConfigPatch {
    fn or(self, fallback: Self) -> Self {
        PrismConfigPatch {
            active_theme: self.active_theme.or(fallback.active_theme),
            language: self.language.or(fallback.language),
            font_family: self.font_family.or(fallback.font_family),
            font_size: self.font_size.or(fallback.font_size),
            line_height: self.line_height.or(fallback.line_height),
            glass_density: self.glass_density.or(fallback.glass_density),
            window_opacity: self.window_opacity.or(fallback.window_opacity),
            default_view: self.default_view.or(fallback.default_view),
            startup_panels: self.startup_panels.or(fallback.startup_panels),
            auto_panel_on_project_change: self
                .auto_panel_on_project_change
                .or(fallback.auto_panel_on_project_change),
            reduced_motion: self.reduced_motion.or(fallback.reduced_motion),
            reduced_transparency: self.reduced_transparency.or(fallback.reduced_transparency),
        }
    }

    fn into_config(self) -> PrismConfig {
        let defaults = PrismConfig::default();
        PrismConfig {
            active_theme: self.active_theme.unwrap_or(defaults.active_theme),
            language: self.language.or(defaults.language),
            font_family: self.font_family.or(defaults.font_family),
            font_size: self.font_size.unwrap_or(defaults.font_size),
            line_height: self.line_height.unwrap_or(defaults.line_height),
            glass_density: self.glass_density.unwrap_or(defaults.glass_density),
            window_opacity: self.window_opacity.unwrap_or(defaults.window_opacity),
            default_view: self.default_view.unwrap_or(defaults.default_view),
            startup_panels: self.startup_panels.unwrap_or(defaults.startup_panels),
            auto_panel_on_project_change: self
                .auto_panel_on_project_change
                .unwrap_or(defaults.auto_panel_on_project_change),
            reduced_motion: self.reduced_motion.unwrap_or(defaults.reduced_motion),
            reduced_transparency: self
                .reduced_transparency
                .unwrap_or(defaults.reduced_transparency),
        }
        .clamped()
    }
}

/// Intermediate document supporting both flat top-level keys and legacy `[prism]` wrapper.
#[derive(Default, Deserialize)]
struct RawConfigDocument {
    #[serde(default)]
    prism: Option<PrismConfigPatch>,
    #[serde(flatten)]
    flat: PrismConfigPatch,
}

impl PrismConfig {
    /// Enforce numeric bounds and non-empty theme/font invariants, guarding `NaN`/`±inf` to defaults.
    pub fn clamped(self) -> Self {
        let defaults = Self::default();
        let active_theme = {
            let trimmed = self.active_theme.trim();
            if trimmed.is_empty() {
                defaults.active_theme
            } else {
                trimmed.to_string()
            }
        };
        let font_family = self.font_family.and_then(|f| {
            let trimmed = f.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        });

        PrismConfig {
            active_theme,
            language: self.language,
            font_family,
            font_size: sanitize_f32(self.font_size, 8.0, 72.0, defaults.font_size),
            line_height: sanitize_f32(self.line_height, 1.0, 2.2, defaults.line_height),
            glass_density: sanitize_f32(self.glass_density, 0.45, 0.98, defaults.glass_density),
            window_opacity: sanitize_f32(self.window_opacity, 0.35, 1.0, defaults.window_opacity),
            default_view: self.default_view,
            startup_panels: self.startup_panels.clamp(1, 16),
            auto_panel_on_project_change: self.auto_panel_on_project_change,
            reduced_motion: self.reduced_motion,
            reduced_transparency: self.reduced_transparency,
        }
    }

    /// Get the default config path: `~/.config/prism-term/config.toml`.
    pub fn default_config_path() -> Option<PathBuf> {
        dirs_home()?.join(".config/prism-term/config.toml").into()
    }

    /// Load configuration from a TOML file, falling back gracefully to defaults on missing/corrupt files.
    pub fn load_from_path(path: &Path) -> Self {
        if !path.exists() {
            return Self::default();
        }

        match std::fs::read_to_string(path) {
            Ok(content) => Self::parse_toml(&content),
            Err(_) => Self::default(),
        }
    }

    /// Parse a TOML configuration string (accepting both flat keys and legacy `[prism]` section),
    /// clamping all numeric fields and falling back to defaults if corrupt.
    pub fn parse_toml(content: &str) -> Self {
        match toml::from_str::<RawConfigDocument>(content) {
            Ok(doc) => {
                let merged = match doc.prism {
                    Some(prism_section) => doc.flat.or(prism_section),
                    None => doc.flat,
                };
                merged.into_config()
            }
            Err(err) => {
                log::warn!("Invalid config.toml, using defaults: {}", err);
                Self::default()
            }
        }
    }

    /// Serialize `PrismConfig` to clean human-readable TOML.
    pub fn to_toml_pretty(&self) -> Result<String, String> {
        let clamped = self.clone().clamped();
        let body = toml::to_string_pretty(&clamped)
            .map_err(|e| format!("Failed to serialize config TOML: {}", e))?;
        Ok(format!("# PRISM Terminal Configuration\n\n{}", body))
    }

    /// Save configuration to a TOML file atomically via a sibling temp file and rename.
    pub fn save_to_path(path: &Path, cfg: &PrismConfig) -> Result<(), String> {
        let parent = match path.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => Path::new("."),
        };

        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create config directory: {}", e))?;

        let toml = cfg.to_toml_pretty()?;

        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("config.toml");
        let seq = CFG_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp_path = parent.join(format!(".{}.tmp.{}.{}", file_name, std::process::id(), seq));

        if let Err(e) = std::fs::write(&tmp_path, toml) {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(format!("Failed to write config: {}", e));
        }

        if let Err(e) = std::fs::rename(&tmp_path, path) {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(format!("Failed to rename config file: {}", e));
        }

        Ok(())
    }
}

/// CLI arguments.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CliArgs {
    pub single: bool,
    pub cwd: Option<PathBuf>,
    pub lang: Option<String>,
    pub theme: Option<String>,
}

/// Parse command-line arguments (`--single`, `--cwd`, `--lang`, `--theme`).
pub fn parse_cli_args<I, S>(args: I) -> CliArgs
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut result = CliArgs::default();
    let mut args_iter = args.into_iter().peekable();

    while let Some(arg) = args_iter.next() {
        let arg_str = arg.as_ref();

        if arg_str == "--single" {
            result.single = true;
        } else if arg_str == "--cwd" {
            if let Some(next) = args_iter.next() {
                result.cwd = Some(PathBuf::from(next.as_ref()));
            }
        } else if let Some(cwd) = arg_str.strip_prefix("--cwd=") {
            result.cwd = Some(PathBuf::from(cwd));
        } else if arg_str == "--lang" {
            if let Some(next) = args_iter.next() {
                result.lang = Some(next.as_ref().to_string());
            }
        } else if let Some(lang) = arg_str.strip_prefix("--lang=") {
            result.lang = Some(lang.to_string());
        } else if arg_str == "--theme" {
            if let Some(next) = args_iter.next() {
                let val = next.as_ref().trim();
                if !val.is_empty() {
                    result.theme = Some(val.to_string());
                }
            }
        } else if let Some(theme) = arg_str.strip_prefix("--theme=") {
            let val = theme.trim();
            if !val.is_empty() {
                result.theme = Some(val.to_string());
            }
        }
    }

    result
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
    fn test_default_config() {
        let cfg = PrismConfig::default();
        assert_eq!(cfg.active_theme, "omarchy-ice");
        assert_eq!(cfg.language, None);
        assert_eq!(cfg.font_family, None);
        assert_eq!(cfg.font_size, 15.0);
        assert_eq!(cfg.line_height, 1.33);
        assert_eq!(cfg.glass_density, 0.78);
        assert_eq!(cfg.window_opacity, 0.95);
        assert_eq!(cfg.default_view, ViewMode::Orbit3D);
        assert_eq!(cfg.startup_panels, 3);
        assert!(!cfg.auto_panel_on_project_change);
        assert!(!cfg.reduced_motion);
        assert!(!cfg.reduced_transparency);
    }

    #[test]
    fn test_v03_backward_compatibility_flat_and_prism_section() {
        // 1. Flat v0.3 config.toml without any v0.4 fields
        let v03_flat = r#"
# PRISM Terminal Configuration

language = "pl"
font_size = 18.0
glass_density = 0.85
default_view = "Focus"
startup_panels = 5
auto_panel_on_project_change = true
"#;
        let cfg = PrismConfig::parse_toml(v03_flat);
        assert_eq!(cfg.language, Some(Lang::Pl));
        assert_eq!(cfg.font_size, 18.0);
        assert_eq!(cfg.glass_density, 0.85);
        assert_eq!(cfg.default_view, ViewMode::Focus);
        assert_eq!(cfg.startup_panels, 5);
        assert!(cfg.auto_panel_on_project_change);
        // Sane v0.4 defaults populated automatically
        assert_eq!(cfg.active_theme, "omarchy-ice");
        assert_eq!(cfg.font_family, None);
        assert_eq!(cfg.line_height, 1.33);
        assert_eq!(cfg.window_opacity, 0.95);
        assert!(!cfg.reduced_motion);
        assert!(!cfg.reduced_transparency);

        // 2. Legacy [prism] section with inline comments, single/double quotes, and extra [ui] section
        let v03_section = r#"
[prism] # section header with comment
language = 'pl' # single-quoted language
font_size = 22.5 # inline comment on float
glass_density = 0.65 # inline comment on density
default_view = "Grid" # double-quoted string
startup_panels = 6 # inline comment on int
auto_panel_on_project_change = true # inline comment on bool

[ui]
# full line comment
"#;
        let cfg_sec = PrismConfig::parse_toml(v03_section);
        assert_eq!(cfg_sec.language, Some(Lang::Pl));
        assert_eq!(cfg_sec.font_size, 22.5);
        assert_eq!(cfg_sec.glass_density, 0.65);
        assert_eq!(cfg_sec.default_view, ViewMode::Grid);
        assert_eq!(cfg_sec.startup_panels, 6);
        assert!(cfg_sec.auto_panel_on_project_change);
        assert_eq!(cfg_sec.active_theme, "omarchy-ice");

        // 3. Swapped quotes in [prism]
        let toml_swapped = r#"
[prism]
language = "de" # German
default_view = 'Flip3D' # Flip3D view
"#;
        let cfg_swapped = PrismConfig::parse_toml(toml_swapped);
        assert_eq!(cfg_swapped.language, Some(Lang::De));
        assert_eq!(cfg_swapped.default_view, ViewMode::Flip3D);
    }

    #[test]
    fn test_v04_save_and_load_roundtrip() {
        let tmpdir = TempDir::new().unwrap();
        let path = tmpdir.path().join("config.toml");

        let cfg = PrismConfig {
            active_theme: "obsidian-smoke".to_string(),
            language: Some(Lang::Pl),
            font_family: Some("JetBrainsMono Nerd Font".to_string()),
            font_size: 17.5,
            line_height: 1.45,
            glass_density: 0.86,
            window_opacity: 0.92,
            default_view: ViewMode::Focus,
            startup_panels: 4,
            auto_panel_on_project_change: true,
            reduced_motion: true,
            reduced_transparency: false,
        };

        PrismConfig::save_to_path(&path, &cfg).unwrap();
        let loaded = PrismConfig::load_from_path(&path);
        assert_eq!(loaded, cfg);

        // Also verify roundtrip when optional fields (`language`, `font_family`) are None
        let cfg_minimal = PrismConfig::default();
        PrismConfig::save_to_path(&path, &cfg_minimal).unwrap();
        let loaded_min = PrismConfig::load_from_path(&path);
        assert_eq!(loaded_min, cfg_minimal);
    }

    #[test]
    fn test_malformed_toml_fallback() {
        let tmpdir = TempDir::new().unwrap();
        let path = tmpdir.path().join("config.toml");
        std::fs::write(&path, "invalid toml [[[").unwrap();

        let cfg = PrismConfig::load_from_path(&path);
        assert_eq!(cfg, PrismConfig::default());
    }

    #[test]
    fn test_clamping_and_nan_protection() {
        let high = r#"
active_theme = "   "
font_family = "   "
font_size = 100.0
line_height = 5.0
glass_density = 2.0
window_opacity = 3.0
startup_panels = 100
"#;
        let cfg_high = PrismConfig::parse_toml(high);
        assert_eq!(cfg_high.active_theme, "omarchy-ice");
        assert_eq!(cfg_high.font_family, None);
        assert_eq!(cfg_high.font_size, 72.0);
        assert_eq!(cfg_high.line_height, 2.2);
        assert_eq!(cfg_high.glass_density, 0.98);
        assert_eq!(cfg_high.window_opacity, 1.0);
        assert_eq!(cfg_high.startup_panels, 16);

        let low = r#"
font_size = 2.0
line_height = 0.4
glass_density = 0.1
window_opacity = 0.05
startup_panels = -4
"#;
        let cfg_low = PrismConfig::parse_toml(low);
        assert_eq!(cfg_low.font_size, 8.0);
        assert_eq!(cfg_low.line_height, 1.0);
        assert_eq!(cfg_low.glass_density, 0.45);
        assert_eq!(cfg_low.window_opacity, 0.35);
        assert_eq!(cfg_low.startup_panels, 1);

        let nan_cfg = PrismConfig {
            font_size: f32::NAN,
            line_height: f32::INFINITY,
            glass_density: f32::NEG_INFINITY,
            window_opacity: f32::NAN,
            startup_panels: 0,
            ..PrismConfig::default()
        }
        .clamped();
        let defaults = PrismConfig::default();
        assert_eq!(nan_cfg.font_size, defaults.font_size);
        assert_eq!(nan_cfg.line_height, defaults.line_height);
        assert_eq!(nan_cfg.glass_density, defaults.glass_density);
        assert_eq!(nan_cfg.window_opacity, defaults.window_opacity);
        assert_eq!(nan_cfg.startup_panels, 1);
    }

    #[test]
    fn test_parse_cli_args_with_theme() {
        let args = vec!["prism-term", "--single"];
        let parsed = parse_cli_args(args);
        assert!(parsed.single);
        assert_eq!(parsed.theme, None);

        let args = vec!["prism-term", "--cwd", "/home/user/projects"];
        let parsed = parse_cli_args(args);
        assert_eq!(parsed.cwd, Some(PathBuf::from("/home/user/projects")));

        let args = vec!["prism-term", "--cwd=/tmp"];
        let parsed = parse_cli_args(args);
        assert_eq!(parsed.cwd, Some(PathBuf::from("/tmp")));

        let args = vec!["prism-term", "--lang", "fr"];
        let parsed = parse_cli_args(args);
        assert_eq!(parsed.lang, Some("fr".to_string()));

        let args = vec!["prism-term", "--lang=de"];
        let parsed = parse_cli_args(args);
        assert_eq!(parsed.lang, Some("de".to_string()));

        let args = vec!["prism-term", "--theme", "obsidian-smoke"];
        let parsed = parse_cli_args(args);
        assert_eq!(parsed.theme, Some("obsidian-smoke".to_string()));

        let args = vec!["prism-term", "--theme=amber-hud", "--single"];
        let parsed = parse_cli_args(args);
        assert_eq!(parsed.theme, Some("amber-hud".to_string()));
        assert!(parsed.single);
    }

    #[test]
    fn test_atomic_save_overwrites_cleanly() {
        let tmpdir = TempDir::new().unwrap();
        let path = tmpdir.path().join("config.toml");

        let cfg1 = PrismConfig {
            language: Some(Lang::En),
            font_size: 14.0,
            glass_density: 0.70,
            default_view: ViewMode::Orbit3D,
            startup_panels: 2,
            auto_panel_on_project_change: false,
            ..PrismConfig::default()
        };
        PrismConfig::save_to_path(&path, &cfg1).unwrap();

        let cfg2 = PrismConfig {
            active_theme: "amber-hud".to_string(),
            language: Some(Lang::Pl),
            font_size: 20.0,
            glass_density: 0.90,
            default_view: ViewMode::Focus,
            startup_panels: 4,
            auto_panel_on_project_change: true,
            ..PrismConfig::default()
        };
        PrismConfig::save_to_path(&path, &cfg2).unwrap();

        let loaded = PrismConfig::load_from_path(&path);
        assert_eq!(loaded, cfg2);

        let entries: Vec<_> = std::fs::read_dir(tmpdir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec!["config.toml".to_string()]);
    }
}
