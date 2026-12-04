//! Configuration module with zero external dependencies (lightweight TOML parser).

use crate::i18n::Lang;
use crate::layout::ViewMode;
use std::path::{Path, PathBuf};

/// PRISM Terminal configuration
#[derive(Debug, Clone)]
pub struct PrismConfig {
    pub language: Option<Lang>,
    pub font_size: f32,
    pub glass_density: f32,
    pub default_view: ViewMode,
    pub startup_panels: usize,
    pub auto_panel_on_project_change: bool,
}

impl Default for PrismConfig {
    fn default() -> Self {
        PrismConfig {
            language: None,
            font_size: 15.0,
            glass_density: 0.78,
            default_view: ViewMode::Orbit3D,
            startup_panels: 3,
            auto_panel_on_project_change: false,
        }
    }
}

impl PrismConfig {
    /// Get the default config path: `~/.config/prism-term/config.toml`
    pub fn default_config_path() -> Option<PathBuf> {
        dirs_home()?.join(".config/prism-term/config.toml").into()
    }

    /// Load configuration from a TOML file
    pub fn load_from_path(path: &Path) -> Self {
        if !path.exists() {
            return Self::default();
        }

        match std::fs::read_to_string(path) {
            Ok(content) => Self::parse_toml(&content),
            Err(_) => Self::default(),
        }
    }

    /// Save configuration to a TOML file
    pub fn save_to_path(path: &Path, cfg: &PrismConfig) -> Result<(), String> {
        // Create parent directories if needed
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create config directory: {}", e))?;
        }

        let toml = Self::to_toml(cfg);
        std::fs::write(path, toml).map_err(|e| format!("Failed to write config: {}", e))
    }

    /// Parse a simple TOML string into PrismConfig
    fn parse_toml(content: &str) -> Self {
        let mut cfg = Self::default();

        for line in content.lines() {
            let line = line.trim();

            // Skip comments and empty lines
            if line.is_empty() || line.starts_with('#') {
                continue;
            }

            // Parse key = value
            if let Some(eq_idx) = line.find('=') {
                let key = line[..eq_idx].trim();
                let value = line[eq_idx + 1..].trim();

                match key {
                    "language" => {
                        if let Some(lang_str) = Self::parse_string(value) {
                            cfg.language = Lang::parse_loose(&lang_str);
                        }
                    }
                    "font_size" => {
                        if let Ok(size) = Self::parse_number(value) {
                            cfg.font_size = size.clamp(8.0, 72.0);
                        }
                    }
                    "glass_density" => {
                        if let Ok(density) = Self::parse_number(value) {
                            cfg.glass_density = density.clamp(0.0, 1.0);
                        }
                    }
                    "default_view" => {
                        if let Some(view_str) = Self::parse_string(value) {
                            cfg.default_view = match view_str.as_str() {
                                "Flip3D" => ViewMode::Flip3D,
                                "Grid" => ViewMode::Grid,
                                "Focus" => ViewMode::Focus,
                                _ => ViewMode::Orbit3D,
                            };
                        }
                    }
                    "startup_panels" => {
                        if let Ok(panels) = Self::parse_number(value) {
                            cfg.startup_panels = (panels as usize).clamp(1, 16);
                        }
                    }
                    "auto_panel_on_project_change" => {
                        cfg.auto_panel_on_project_change = Self::parse_bool(value).unwrap_or(false);
                    }
                    _ => {}
                }
            }
        }

        cfg
    }

    /// Convert PrismConfig to TOML string
    fn to_toml(cfg: &PrismConfig) -> String {
        let mut toml = String::new();

        toml.push_str("# PRISM Terminal Configuration\n\n");

        if let Some(lang) = cfg.language {
            toml.push_str(&format!("language = \"{}\"\n", lang.code()));
        } else {
            toml.push_str("# language = \"en\"\n");
        }

        toml.push_str(&format!("font_size = {}\n", cfg.font_size));
        toml.push_str(&format!("glass_density = {}\n", cfg.glass_density));

        let view_mode = match cfg.default_view {
            ViewMode::Orbit3D => "Orbit3D",
            ViewMode::Flip3D => "Flip3D",
            ViewMode::Grid => "Grid",
            ViewMode::Focus => "Focus",
        };
        toml.push_str(&format!("default_view = \"{}\"\n", view_mode));

        toml.push_str(&format!("startup_panels = {}\n", cfg.startup_panels));
        toml.push_str(&format!(
            "auto_panel_on_project_change = {}\n",
            cfg.auto_panel_on_project_change
        ));

        toml
    }

    /// Parse a quoted string value
    fn parse_string(value: &str) -> Option<String> {
        let value = value.trim();
        if (value.starts_with('"') && value.ends_with('"'))
            || (value.starts_with('\'') && value.ends_with('\''))
        {
            Some(value[1..value.len() - 1].to_string())
        } else {
            None
        }
    }

    /// Parse a numeric value
    fn parse_number(value: &str) -> Result<f32, ()> {
        value.trim().parse::<f32>().map_err(|_| ())
    }

    /// Parse a boolean value
    fn parse_bool(value: &str) -> Option<bool> {
        match value.trim().to_lowercase().as_str() {
            "true" | "yes" | "on" | "1" => Some(true),
            "false" | "no" | "off" | "0" => Some(false),
            _ => None,
        }
    }
}

/// CLI arguments
#[derive(Debug, Clone, Default)]
pub struct CliArgs {
    pub single: bool,
    pub cwd: Option<PathBuf>,
    pub lang: Option<String>,
}

/// Parse command-line arguments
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
        }
    }

    result
}

/// Get home directory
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
        assert_eq!(cfg.font_size, 15.0);
        assert_eq!(cfg.glass_density, 0.78);
        assert_eq!(cfg.default_view, ViewMode::Orbit3D);
        assert_eq!(cfg.startup_panels, 3);
        assert!(!cfg.auto_panel_on_project_change);
    }

    #[test]
    fn test_save_and_load() {
        let tmpdir = TempDir::new().unwrap();
        let path = tmpdir.path().join("config.toml");

        let cfg = PrismConfig {
            language: Some(Lang::Pl),
            font_size: 18.0,
            glass_density: 0.85,
            default_view: ViewMode::Focus,
            startup_panels: 5,
            auto_panel_on_project_change: true,
        };

        PrismConfig::save_to_path(&path, &cfg).unwrap();
        let loaded = PrismConfig::load_from_path(&path);

        assert_eq!(loaded.language, Some(Lang::Pl));
        assert_eq!(loaded.font_size, 18.0);
        assert_eq!(loaded.glass_density, 0.85);
        assert_eq!(loaded.default_view, ViewMode::Focus);
        assert_eq!(loaded.startup_panels, 5);
        assert!(loaded.auto_panel_on_project_change);
    }

    #[test]
    fn test_malformed_toml_fallback() {
        let tmpdir = TempDir::new().unwrap();
        let path = tmpdir.path().join("config.toml");
        std::fs::write(&path, "invalid toml [[[").unwrap();

        let cfg = PrismConfig::load_from_path(&path);
        assert_eq!(cfg.font_size, 15.0);
    }

    #[test]
    fn test_clamping() {
        let toml = r#"
font_size = 100.0
glass_density = 2.0
startup_panels = 100
        "#;

        let cfg = PrismConfig::parse_toml(toml);
        assert_eq!(cfg.font_size, 72.0);
        assert_eq!(cfg.glass_density, 1.0);
        assert_eq!(cfg.startup_panels, 16);
    }

    #[test]
    fn test_parse_cli_args() {
        let args = vec!["prism-term", "--single"];
        let parsed = parse_cli_args(args);
        assert!(parsed.single);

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
    }

    #[test]
    fn test_parse_bool() {
        assert_eq!(PrismConfig::parse_bool("true"), Some(true));
        assert_eq!(PrismConfig::parse_bool("false"), Some(false));
        assert_eq!(PrismConfig::parse_bool("yes"), Some(true));
        assert_eq!(PrismConfig::parse_bool("no"), Some(false));
        assert_eq!(PrismConfig::parse_bool("on"), Some(true));
        assert_eq!(PrismConfig::parse_bool("off"), Some(false));
        assert_eq!(PrismConfig::parse_bool("1"), Some(true));
        assert_eq!(PrismConfig::parse_bool("0"), Some(false));
    }
}
