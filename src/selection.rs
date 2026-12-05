//! Text selection, UV→cell mapping, URL detection, shell quoting.

use crate::pty::TerminalCell;
use std::path::Path;

/// Grid coordinate (row, col)
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GridPoint {
    pub row: usize,
    pub col: usize,
}

impl GridPoint {
    pub fn new(row: usize, col: usize) -> Self {
        GridPoint { row, col }
    }
}

/// Text selection with anchor and head
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TextSelection {
    pub anchor: GridPoint,
    pub head: GridPoint,
    pub dragging: bool,
}

impl TextSelection {
    pub fn new(anchor: GridPoint, head: GridPoint, dragging: bool) -> Self {
        TextSelection {
            anchor,
            head,
            dragging,
        }
    }

    /// Return (start, end) in canonical order (top-left to bottom-right)
    pub fn normalized(&self) -> (GridPoint, GridPoint) {
        if self.anchor <= self.head {
            (self.anchor, self.head)
        } else {
            (self.head, self.anchor)
        }
    }

    /// Check if a cell is within the selection
    pub fn contains(&self, row: usize, col: usize) -> bool {
        let (start, end) = self.normalized();

        if start.row == end.row {
            row == start.row && col >= start.col && col <= end.col
        } else if row < start.row || row > end.row {
            false
        } else if row == start.row {
            col >= start.col
        } else if row == end.row {
            col <= end.col
        } else {
            true
        }
    }
}

/// Cell metrics for UV→grid mapping
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct CellMetrics {
    pub cell_width: f32,
    pub line_height: f32,
    pub pad_x: f32,
    pub pad_y: f32,
    pub tab_bar_h: f32,
}

impl CellMetrics {
    pub fn from_font(font_size: f32, measured_cell_width: f32) -> Self {
        Self::from_font_with_line_height(font_size, 1.33, measured_cell_width)
    }

    pub fn from_font_with_line_height(
        font_size: f32,
        line_height_factor: f32,
        measured_cell_width: f32,
    ) -> Self {
        let factor = if line_height_factor.is_finite() {
            line_height_factor.clamp(1.0, 2.2)
        } else {
            1.33
        };
        let line_height = (font_size * factor).round().max(font_size);
        CellMetrics {
            cell_width: measured_cell_width,
            line_height,
            pad_x: 8.0,
            pad_y: 8.0,
            tab_bar_h: 36.0,
        }
    }

    /// Calculate grid dimensions for a texture
    pub fn grid_size(&self, tex_w: u32, tex_h: u32) -> (u16, u16) {
        let usable_w = (tex_w as f32 - self.pad_x * 2.0).max(1.0);
        let usable_h = (tex_h as f32 - self.pad_y * 2.0 - self.tab_bar_h).max(1.0);

        let cols = (usable_w / self.cell_width).floor() as u16;
        let rows = (usable_h / self.line_height).floor() as u16;

        (cols.max(1), rows.max(1))
    }
}

/// Convert UV coordinates to grid cell
pub fn uv_to_cell(
    u: f32,
    v: f32,
    tex_w: u32,
    tex_h: u32,
    metrics: CellMetrics,
    cols: usize,
    rows: usize,
) -> Option<GridPoint> {
    // Check if inside tab bar
    if v < metrics.tab_bar_h {
        return None;
    }

    // Check bounds
    if u < metrics.pad_x || u > tex_w as f32 - metrics.pad_x || v > tex_h as f32 - metrics.pad_y {
        return None;
    }

    let cell_x = ((u - metrics.pad_x) / metrics.cell_width).floor() as usize;
    let cell_y = ((v - metrics.tab_bar_h - metrics.pad_y) / metrics.line_height).floor() as usize;

    if cell_x >= cols || cell_y >= rows {
        return None;
    }

    Some(GridPoint {
        row: cell_y,
        col: cell_x,
    })
}

/// Select word at a cell
pub fn select_word_at(lines: &[Vec<TerminalCell>], point: GridPoint) -> Option<TextSelection> {
    if point.row >= lines.len() {
        return None;
    }

    let line = &lines[point.row];
    if point.col >= line.len() {
        return None;
    }

    let start_ch = line[point.col].ch;
    if start_ch.is_whitespace() {
        return None;
    }

    // Find word start
    let mut col_start = point.col;
    while col_start > 0 {
        let ch = line[col_start - 1].ch;
        if ch.is_whitespace() {
            break;
        }
        // Stop at word boundaries: space, tab, punctuation (unless path/URL context)
        if !ch.is_alphanumeric() && ch != '_' && ch != '-' && ch != '/' && ch != '.' && ch != ':' {
            break;
        }
        col_start -= 1;
    }

    // Find word end
    let mut col_end = point.col;
    while col_end < line.len() - 1 {
        let ch = line[col_end + 1].ch;
        if ch.is_whitespace() {
            break;
        }
        if !ch.is_alphanumeric() && ch != '_' && ch != '-' && ch != '/' && ch != '.' && ch != ':' {
            break;
        }
        col_end += 1;
    }

    Some(TextSelection {
        anchor: GridPoint {
            row: point.row,
            col: col_start,
        },
        head: GridPoint {
            row: point.row,
            col: col_end,
        },
        dragging: false,
    })
}

/// Select entire line at a row
pub fn select_line_at(lines: &[Vec<TerminalCell>], row: usize) -> Option<TextSelection> {
    if row >= lines.len() {
        return None;
    }

    let line = &lines[row];
    let col_end = if line.is_empty() { 0 } else { line.len() - 1 };

    Some(TextSelection {
        anchor: GridPoint { row, col: 0 },
        head: GridPoint { row, col: col_end },
        dragging: false,
    })
}

/// Extract selected text
pub fn extract_selected_text(lines: &[Vec<TerminalCell>], sel: &TextSelection) -> String {
    let (start, end) = sel.normalized();
    let mut result = String::new();

    if start.row > end.row || lines.is_empty() {
        return result;
    }

    for (row, line) in lines
        .iter()
        .enumerate()
        .take(end.row.min(lines.len() - 1) + 1)
        .skip(start.row)
    {
        let col_start = if row == start.row { start.col } else { 0 };
        let col_end = if row == end.row {
            end.col.min(line.len().saturating_sub(1))
        } else {
            line.len().saturating_sub(1)
        };

        for col in col_start..=col_end.min(line.len().saturating_sub(1)) {
            if col < line.len() {
                result.push(line[col].ch);
            }
        }

        if row < end.row {
            result.push('\n');
        }
    }

    result
}

/// Detect URL at a cell and return (url, start_col, end_col_inclusive)
pub fn url_at_cell(
    lines: &[Vec<TerminalCell>],
    point: GridPoint,
) -> Option<(String, usize, usize)> {
    if point.row >= lines.len() {
        return None;
    }

    let line = &lines[point.row];
    if point.col >= line.len() {
        return None;
    }

    // Look for http:// or https://
    let line_str: String = line.iter().map(|c| c.ch).collect();

    for (i, _ch) in line_str.char_indices() {
        let col_idx = line_str[..i].chars().count();
        if line_str[i..].starts_with("http://") || line_str[i..].starts_with("https://") {
            // Find end of URL (stop at whitespace or sentence punctuation)
            let mut end_idx = i;
            for (j, ch) in line_str[i..].char_indices() {
                let pos = i + j;
                if ch.is_whitespace() || ch == ')' || ch == ']' || ch == '>' {
                    end_idx = pos;
                    break;
                }
                if (ch == '.' || ch == ',' || ch == ';' || ch == ':' || ch == '!')
                    && pos + ch.len_utf8() >= line_str.len()
                {
                    end_idx = pos;
                    break;
                }
                end_idx = pos + ch.len_utf8();
            }

            // Strip trailing punctuation
            loop {
                if end_idx <= i {
                    break;
                }
                let prev_char_start = line_str[..end_idx]
                    .char_indices()
                    .next_back()
                    .map(|(idx, _)| idx)
                    .unwrap_or(0);
                let ch = line_str[prev_char_start..].chars().next().unwrap_or(' ');
                if ch == '.' || ch == ',' || ch == ';' || ch == ':' || ch == '!' {
                    end_idx = prev_char_start;
                } else {
                    break;
                }
            }

            if end_idx > i + 7 {
                // At least "http://" or "https://"
                if point.col >= col_idx && point.col < line_str[..end_idx].chars().count() {
                    let url = line_str[i..end_idx].to_string();
                    let end_col = line_str[..end_idx].chars().count() - 1;
                    return Some((url, col_idx, end_col));
                }
            }
        }
    }

    None
}

/// Shell-quote a path using POSIX single-quote escaping
pub fn shell_quote_path(path: &Path) -> String {
    let path_str = path.to_string_lossy();

    // If path has no special chars, return as-is
    if !path_str.contains(|c: char| c.is_whitespace() || "\"'\\$`!".contains(c)) {
        return path_str.to_string();
    }

    // Use single quotes and escape any embedded single quotes
    let mut result = String::from("'");
    for ch in path_str.chars() {
        if ch == '\'' {
            result.push_str("'\\''");
        } else {
            result.push(ch);
        }
    }
    result.push('\'');
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_grid_point_ordering() {
        let p1 = GridPoint { row: 0, col: 5 };
        let p2 = GridPoint { row: 0, col: 10 };
        let p3 = GridPoint { row: 1, col: 0 };

        assert!(p1 < p2);
        assert!(p2 < p3);
    }

    #[test]
    fn test_text_selection_contains() {
        let sel = TextSelection {
            anchor: GridPoint { row: 1, col: 5 },
            head: GridPoint { row: 1, col: 15 },
            dragging: false,
        };

        assert!(sel.contains(1, 5));
        assert!(sel.contains(1, 10));
        assert!(sel.contains(1, 15));
        assert!(!sel.contains(1, 4));
        assert!(!sel.contains(1, 16));
        assert!(!sel.contains(0, 5));
    }

    #[test]
    fn test_text_selection_multiline_contains() {
        let sel = TextSelection {
            anchor: GridPoint { row: 0, col: 10 },
            head: GridPoint { row: 2, col: 5 },
            dragging: false,
        };

        assert!(sel.contains(0, 10));
        assert!(sel.contains(1, 0));
        assert!(sel.contains(2, 5));
        assert!(!sel.contains(0, 9));
        assert!(!sel.contains(2, 6));
    }

    #[test]
    fn test_cell_metrics_grid_size() {
        let metrics = CellMetrics {
            cell_width: 8.0,
            line_height: 16.0,
            pad_x: 8.0,
            pad_y: 8.0,
            tab_bar_h: 36.0,
        };

        let (cols, rows) = metrics.grid_size(640, 480);
        assert!(cols > 0);
        assert!(rows > 0);
    }

    #[test]
    fn test_uv_to_cell_outside_bounds() {
        let metrics = CellMetrics {
            cell_width: 8.0,
            line_height: 16.0,
            pad_x: 8.0,
            pad_y: 8.0,
            tab_bar_h: 36.0,
        };

        // Inside tab bar
        assert_eq!(uv_to_cell(100.0, 20.0, 640, 480, metrics, 80, 24), None);

        // Outside horizontal bounds
        assert_eq!(uv_to_cell(5.0, 100.0, 640, 480, metrics, 80, 24), None);
    }

    #[test]
    fn test_shell_quote_path() {
        assert_eq!(shell_quote_path(Path::new("/simple/path")), "/simple/path");

        let quoted = shell_quote_path(Path::new("/path with spaces/file.txt"));
        assert!(quoted.starts_with('\''));
        assert!(quoted.ends_with('\''));

        let quoted = shell_quote_path(Path::new("/path/with'quote/file"));
        assert!(quoted.contains("'\\''"));
    }

    #[test]
    fn test_extract_selected_text_single_line() {
        let cells = vec![vec![
            TerminalCell {
                ch: 'h',
                fg: (255, 255, 255),
                bg: (0, 0, 0),
            },
            TerminalCell {
                ch: 'e',
                fg: (255, 255, 255),
                bg: (0, 0, 0),
            },
            TerminalCell {
                ch: 'l',
                fg: (255, 255, 255),
                bg: (0, 0, 0),
            },
            TerminalCell {
                ch: 'l',
                fg: (255, 255, 255),
                bg: (0, 0, 0),
            },
            TerminalCell {
                ch: 'o',
                fg: (255, 255, 255),
                bg: (0, 0, 0),
            },
        ]];

        let sel = TextSelection {
            anchor: GridPoint { row: 0, col: 0 },
            head: GridPoint { row: 0, col: 4 },
            dragging: false,
        };

        assert_eq!(extract_selected_text(&cells, &sel), "hello");
    }

    #[test]
    fn test_select_word_at() {
        let cells = vec![vec![
            TerminalCell {
                ch: 'h',
                fg: (255, 255, 255),
                bg: (0, 0, 0),
            },
            TerminalCell {
                ch: 'e',
                fg: (255, 255, 255),
                bg: (0, 0, 0),
            },
            TerminalCell {
                ch: 'l',
                fg: (255, 255, 255),
                bg: (0, 0, 0),
            },
            TerminalCell {
                ch: 'l',
                fg: (255, 255, 255),
                bg: (0, 0, 0),
            },
            TerminalCell {
                ch: 'o',
                fg: (255, 255, 255),
                bg: (0, 0, 0),
            },
            TerminalCell {
                ch: ' ',
                fg: (255, 255, 255),
                bg: (0, 0, 0),
            },
        ]];

        let sel = select_word_at(&cells, GridPoint { row: 0, col: 2 }).unwrap();
        assert_eq!(sel.anchor.col, 0);
        assert_eq!(sel.head.col, 4);
    }
}
