//! Theme integration: reads live accent color from ~/.local/state/omarchy/current/theme/colors.toml

use std::path::PathBuf;

/// Parse hex color string (#rrggbb) to [f32; 3] in [0, 1] range
pub fn hex_to_rgb_f32(hex: &str) -> Option<[f32; 3]> {
    let hex = hex.trim_start_matches('#');
    if hex.len() != 6 {
        return None;
    }

    let r = u8::from_str_radix(&hex[0..2], 16).ok()? as f32 / 255.0;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()? as f32 / 255.0;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()? as f32 / 255.0;

    Some([r, g, b])
}

/// Read accent color from omarchy theme config, with fallback to default
pub fn accent_rgb_f32() -> [f32; 3] {
    let theme_path =
        dirs_home().map(|home| home.join(".local/state/omarchy/current/theme/colors.toml"));

    if let Some(path) = theme_path {
        if let Ok(content) = std::fs::read_to_string(&path) {
            // Simple line-by-line parser for accent = "#rrggbb"
            for line in content.lines() {
                let line = line.trim();
                if line.starts_with("accent") && line.contains('=') {
                    if let Some(hex_start) = line.find('"') {
                        if let Some(hex_end) = line.rfind('"') {
                            if hex_end > hex_start {
                                let hex = &line[hex_start + 1..hex_end];
                                if let Some(rgb) = hex_to_rgb_f32(hex) {
                                    return rgb;
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // Fallback to default cyan
    hex_to_rgb_f32("#4fc3ff").unwrap_or([0.31, 0.76, 1.0])
}

/// Get home directory
fn dirs_home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;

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
    }

    #[test]
    fn test_accent_rgb_f32_fallback() {
        let rgb = accent_rgb_f32();
        // Should return a valid [f32; 3]
        assert!(rgb[0] >= 0.0 && rgb[0] <= 1.0);
        assert!(rgb[1] >= 0.0 && rgb[1] <= 1.0);
        assert!(rgb[2] >= 0.0 && rgb[2] <= 1.0);
    }
}
