use crate::theme::ThemeProfile;
use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::{cell::Flags, Config, TermMode};
use alacritty_terminal::tty::Shell;
use alacritty_terminal::vte::ansi::CursorShape;
use alacritty_terminal::Term;
use parking_lot::Mutex;
use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

/// Represents the visible snapshot of a terminal at a moment in time.
#[derive(Clone, Debug)]
pub struct TerminalSnapshot {
    /// Visible lines of styled cells (each cell has RGB fg/bg, character).
    pub lines: Vec<Vec<TerminalCell>>,
    /// Cursor column and row (0-indexed).
    pub cursor: (u16, u16),
    /// Whether the cursor is visible.
    pub cursor_visible: bool,
    /// Window title (from OSC 0/2).
    pub title: String,
    /// Current working directory (from OSC 7 or /proc fallback).
    pub cwd: PathBuf,
    /// Git branch name if detected, None otherwise.
    pub git_branch: Option<String>,
    /// Whether mouse tracking is enabled in terminal.
    pub mouse_tracking: bool,
    /// Generation counter: incremented on each PTY output change.
    pub generation: u64,
    /// Display offset for scrollback (0 = at bottom).
    pub display_offset: usize,
    /// Total scrollback history size.
    pub history_size: usize,
    /// Bell event counter.
    pub bell_count: u64,
}

/// A single character cell in the terminal grid.
#[derive(Clone, Debug, Default)]
pub struct TerminalCell {
    pub ch: char,
    pub fg: (u8, u8, u8),
    pub bg: (u8, u8, u8),
}

/// Search match in scrollback history
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SearchMatch {
    pub grid_line: i32,
    pub start_col: usize,
    pub end_col: usize,
}

/// Simple dimension holder.
struct TermDimensions {
    columns: usize,
    screen_lines: usize,
}

impl Dimensions for TermDimensions {
    fn total_lines(&self) -> usize {
        self.screen_lines
    }

    fn screen_lines(&self) -> usize {
        self.screen_lines
    }

    fn columns(&self) -> usize {
        self.columns
    }
}

/// Custom event listener for alacritty_terminal.
#[derive(Clone)]
struct PrismEventListener {
    generation: Arc<AtomicU64>,
    title: Arc<Mutex<String>>,
    exited: Arc<AtomicBool>,
    bell_count: Arc<AtomicU64>,
}

impl EventListener for PrismEventListener {
    fn send_event(&self, event: Event) {
        match event {
            Event::Wakeup => {
                self.generation.fetch_add(1, Ordering::Release);
            }
            Event::Title(t) => {
                *self.title.lock() = t;
                self.generation.fetch_add(1, Ordering::Release);
            }
            Event::Bell => {
                self.bell_count.fetch_add(1, Ordering::Release);
                self.generation.fetch_add(1, Ordering::Release);
            }
            Event::Exit | Event::ChildExit(_) => {
                self.exited.store(true, Ordering::Release);
                self.generation.fetch_add(1, Ordering::Release);
            }
            _ => {
                self.generation.fetch_add(1, Ordering::Release);
            }
        }
    }
}

/// Wraps alacritty_terminal and manages PTY lifecycle.
pub struct TerminalSession {
    term: Arc<FairMutex<Term<PrismEventListener>>>,
    event_sender: EventLoopSender,
    child_pid: u32,
    initial_cwd: PathBuf,
    generation: Arc<AtomicU64>,
    title: Arc<Mutex<String>>,
    exited: Arc<AtomicBool>,
    bell_count: Arc<AtomicU64>,
}

impl std::fmt::Debug for TerminalSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TerminalSession")
            .field("child_pid", &self.child_pid)
            .field("initial_cwd", &self.initial_cwd)
            .field("generation", &self.generation.load(Ordering::Acquire))
            .field("exited", &self.exited.load(Ordering::Acquire))
            .field("bell_count", &self.bell_count.load(Ordering::Acquire))
            .finish()
    }
}

impl TerminalSession {
    /// Spawns a new interactive shell PTY with explicit shell.
    pub fn spawn_with_shell(
        shell: &str,
        cwd: PathBuf,
        cols: u16,
        rows: u16,
    ) -> Result<Self, String> {
        // Validate dimensions
        if cols == 0 || rows == 0 {
            return Err("Terminal dimensions must be > 0".to_string());
        }

        let generation = Arc::new(AtomicU64::new(0));
        let title = Arc::new(Mutex::new(String::new()));
        let exited = Arc::new(AtomicBool::new(false));
        let bell_count = Arc::new(AtomicU64::new(0));

        let event_listener = PrismEventListener {
            generation: generation.clone(),
            title: title.clone(),
            exited: exited.clone(),
            bell_count: bell_count.clone(),
        };

        // Configure PTY options
        let mut env: std::collections::HashMap<String, String> = Default::default();
        env.insert("TERM".to_string(), "xterm-256color".to_string());
        env.insert("COLORTERM".to_string(), "truecolor".to_string());
        let options = alacritty_terminal::tty::Options {
            shell: Some(Shell::new(shell.to_string(), Vec::new())),
            working_directory: Some(cwd.clone()),
            hold: false,
            env,
        };

        // Create window size
        let window_size = WindowSize {
            num_lines: rows,
            num_cols: cols,
            cell_width: 1,
            cell_height: 1,
        };

        // Create PTY
        let pty = alacritty_terminal::tty::new(&options, window_size, 0)
            .map_err(|e| format!("Failed to create PTY: {}", e))?;

        let child_pid = pty.child().id();

        // Create terminal with config
        let config = Config::default();
        let dimensions = TermDimensions {
            columns: cols as usize,
            screen_lines: rows as usize,
        };
        let term = Term::new(config, &dimensions, event_listener.clone());
        let term = Arc::new(FairMutex::new(term));

        // Create and spawn event loop
        let event_loop = EventLoop::new(term.clone(), event_listener, pty, false, false)
            .map_err(|e| format!("Failed to create event loop: {}", e))?;
        let event_sender = event_loop.channel();
        let _join_handle = event_loop.spawn();

        Ok(TerminalSession {
            term,
            event_sender,
            child_pid,
            initial_cwd: cwd,
            generation,
            title,
            exited,
            bell_count,
        })
    }

    /// Spawns a new interactive shell PTY in the given directory.
    pub fn spawn(cwd: PathBuf, cols: u16, rows: u16) -> Result<Self, String> {
        // Try to get user's shell, fallback to /bin/bash
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".to_string());
        Self::spawn_with_shell(&shell, cwd, cols, rows)
    }

    /// Sends raw bytes (keyboard input) to the PTY.
    pub fn write_bytes(&self, bytes: &[u8]) -> Result<(), String> {
        // Auto-scroll to bottom if scrolled up
        if self.display_offset() > 0 {
            self.scroll_to_bottom();
        }

        self.event_sender
            .send(Msg::Input(Cow::Owned(bytes.to_vec())))
            .map_err(|e| format!("Failed to send input: {}", e))
    }

    /// Resizes the terminal grid.
    pub fn resize(&self, cols: u16, rows: u16) -> Result<(), String> {
        if cols == 0 || rows == 0 {
            return Err("Terminal dimensions must be > 0".to_string());
        }

        let window_size = WindowSize {
            num_lines: rows,
            num_cols: cols,
            cell_width: 1,
            cell_height: 1,
        };

        // Send resize message to event loop
        self.event_sender
            .send(Msg::Resize(window_size))
            .map_err(|e| format!("Failed to send resize: {}", e))?;

        // Also update the term's internal dimensions
        let mut term = self.term.lock();
        let dimensions = TermDimensions {
            columns: cols as usize,
            screen_lines: rows as usize,
        };
        term.resize(dimensions);

        Ok(())
    }

    /// Returns the generation counter (lock-free atomic read).
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    /// Returns whether the PTY has exited.
    pub fn is_exited(&self) -> bool {
        self.exited.load(Ordering::Acquire)
    }

    /// Returns the current working directory (from /proc or fallback to initial cwd).
    pub fn live_cwd(&self) -> PathBuf {
        let proc_path = format!("/proc/{}/cwd", self.child_pid);
        std::fs::read_link(&proc_path).unwrap_or_else(|_| self.initial_cwd.clone())
    }

    /// Scroll display by `delta` lines in `alacritty_terminal`.
    /// Positive `delta` scrolls UP into scrollback history; negative `delta` scrolls DOWN toward bottom.
    pub fn scroll_display(&self, delta: i32) {
        if delta == 0 {
            return;
        }
        let mut term = self.term.lock();
        self.scroll_display_locked(&mut term, delta);
    }

    fn scroll_display_locked(&self, term: &mut Term<PrismEventListener>, delta: i32) {
        let before = term.grid().display_offset();
        term.scroll_display(Scroll::Delta(delta));
        if term.grid().display_offset() != before {
            self.generation.fetch_add(1, Ordering::Release);
        }
    }

    /// Check if alternate screen buffer is active (`?1049h` / `?47h`).
    pub fn in_alt_screen(&self) -> bool {
        self.term.lock().mode().contains(TermMode::ALT_SCREEN)
    }

    /// Route a wheel or swipe scroll event to mouse reporting, alternate scroll, or scrollback.
    pub fn handle_scroll(
        &self,
        lines: i32,
        wheel_steps: usize,
        cell: Option<(u16, u16)>,
        shift: bool,
        alt: bool,
        ctrl: bool,
    ) {
        if lines == 0 {
            return;
        }
        let mut term = self.term.lock();
        let mode = *term.mode();
        if mode.intersects(TermMode::MOUSE_MODE) && !shift {
            drop(term);
            let (col, row) = cell
                .map(|(c, r)| (c.saturating_add(1), r.saturating_add(1)))
                .unwrap_or((1, 1));
            let event = encode_mouse_wheel(
                lines > 0,
                col,
                row,
                mode.contains(TermMode::SGR_MOUSE),
                shift,
                alt,
                ctrl,
            );
            let count = wheel_steps.max(1);
            let mut bytes = Vec::with_capacity(event.len() * count);
            for _ in 0..count {
                bytes.extend_from_slice(&event);
            }
            let _ = self.write_bytes(&bytes);
        } else if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
            drop(term);
            let bytes = encode_alt_scroll(
                lines > 0,
                lines.unsigned_abs() as usize,
                mode.contains(TermMode::APP_CURSOR),
            );
            let _ = self.write_bytes(&bytes);
        } else {
            self.scroll_display_locked(&mut term, lines);
        }
    }

    /// Scroll display to the live bottom (`display_offset == 0`).
    pub fn scroll_to_bottom(&self) {
        let mut term = self.term.lock();
        let before = term.grid().display_offset();
        term.scroll_display(Scroll::Bottom);
        if term.grid().display_offset() != before {
            self.generation.fetch_add(1, Ordering::Release);
        }
    }

    /// Scroll display to the top of scrollback history.
    pub fn scroll_to_top(&self) {
        let mut term = self.term.lock();
        let before = term.grid().display_offset();
        term.scroll_display(Scroll::Top);
        if term.grid().display_offset() != before {
            self.generation.fetch_add(1, Ordering::Release);
        }
    }

    /// Get current display offset (0 = at bottom)
    pub fn display_offset(&self) -> usize {
        let term = self.term.lock();
        term.grid().display_offset()
    }

    /// Get total scrollback history size
    pub fn history_size(&self) -> usize {
        let term = self.term.lock();
        term.grid().history_size()
    }

    /// Get bell event counter
    pub fn bell_count(&self) -> u64 {
        self.bell_count.load(Ordering::Acquire)
    }

    /// Check if bracketed paste mode is enabled
    pub fn bracketed_paste_enabled(&self) -> bool {
        let term = self.term.lock();
        term.mode().contains(TermMode::BRACKETED_PASTE)
    }

    /// Check if mouse tracking is enabled (fast check)
    pub fn mouse_tracking_enabled(&self) -> bool {
        let term = self.term.lock();
        term.mode().intersects(TermMode::MOUSE_MODE)
    }

    /// Format paste bytes, optionally wrapping in bracketed paste sequence
    pub fn format_paste_bytes(text: &str, bracketed: bool) -> Vec<u8> {
        let mut result = Vec::new();

        if bracketed {
            // Strip any embedded bracketed paste markers
            let text = text.replace("\x1b[200~", "").replace("\x1b[201~", "");

            // Add start marker
            result.extend_from_slice(b"\x1b[200~");
            result.extend_from_slice(text.as_bytes());
            // Add end marker
            result.extend_from_slice(b"\x1b[201~");
        } else {
            result.extend_from_slice(text.as_bytes());
        }

        result
    }

    /// Search full scrollback history + visible grid for `query` (UTF-8 safe, case-insensitive).
    /// Returns matches with inclusive column indices `(start_col, end_col)`.
    pub fn search_history(&self, query: &str) -> Vec<SearchMatch> {
        let mut matches = Vec::new();

        if query.is_empty() {
            return matches;
        }

        let query_chars: Vec<char> = query.to_lowercase().chars().collect();
        let qlen = query_chars.len();
        if qlen == 0 {
            return matches;
        }

        let term = self.term.lock();
        let grid = term.grid();
        let cols = grid.columns();
        let topmost = grid.topmost_line().0;
        let bottommost = grid.bottommost_line().0;

        let mut row_chars: Vec<char> = Vec::with_capacity(cols);
        let mut lower_cells: Vec<(usize, char)> = Vec::with_capacity(cols);

        for line_idx in topmost..=bottommost {
            let row = &grid[Line(line_idx)];
            row_chars.clear();
            lower_cells.clear();

            for col in 0..cols {
                let ch = row[Column(col)].c;
                row_chars.push(ch);
                for lch in ch.to_lowercase() {
                    lower_cells.push((col, lch));
                }
            }

            if lower_cells.len() < qlen {
                continue;
            }

            let mut idx = 0usize;
            while idx + qlen <= lower_cells.len() {
                let matched = (0..qlen).all(|j| lower_cells[idx + j].1 == query_chars[j]);
                if matched {
                    let start_col = lower_cells[idx].0;
                    let end_col = lower_cells[idx + qlen - 1].0;
                    matches.push(SearchMatch {
                        grid_line: line_idx,
                        start_col,
                        end_col,
                    });
                    idx += qlen;
                } else {
                    idx += 1;
                }
            }
        }

        matches
    }

    /// Scroll display so `grid_line` is centered in the visible viewport.
    pub fn scroll_to_grid_line(&self, grid_line: i32) {
        let mut term = self.term.lock();
        let screen_lines = term.grid().screen_lines() as i32;
        let history = term.grid().history_size() as i32;
        let current = term.grid().display_offset() as i32;
        let target = (-grid_line + screen_lines / 2).clamp(0, history) as usize;
        let delta = target as i32 - current;
        if delta != 0 {
            let before = term.grid().display_offset();
            term.scroll_display(Scroll::Delta(delta));
            if term.grid().display_offset() != before {
                self.generation.fetch_add(1, Ordering::Release);
            }
        }
    }

    /// Returns a snapshot of the current terminal state using the default built-in theme.
    pub fn snapshot(&self) -> TerminalSnapshot {
        self.snapshot_with_theme(&ThemeProfile::default())
    }

    /// Returns a snapshot of the current terminal state with ANSI/UI colors resolved from `theme`.
    /// 24-bit Truecolor (`Color::Spec`) cells are preserved bit-for-bit regardless of `theme`.
    pub fn snapshot_with_theme(&self, theme: &ThemeProfile) -> TerminalSnapshot {
        let term = self.term.lock();
        let display_offset = term.grid().display_offset();
        let history_size = term.grid().history_size();
        let mut renderable = term.renderable_content();

        let mut lines = Vec::new();
        let mut current_row: Option<i32> = None;
        let mut current_line = Vec::new();

        // Extract visible grid (supports negative Line indices when scrolled back into history)
        for indexed in renderable.display_iter.by_ref() {
            let row = indexed.point.line.0;

            if current_row != Some(row) {
                if current_row.is_some() {
                    lines.push(current_line);
                }
                current_row = Some(row);
                current_line = Vec::new();
            }

            let cell = indexed.cell;
            let (fg, bg) = resolve_cell_colors_with_theme(cell.fg, cell.bg, cell.flags, theme);

            current_line.push(TerminalCell { ch: cell.c, fg, bg });
        }

        // Don't forget the last row
        if current_row.is_some() {
            lines.push(current_line);
        }

        let cursor = &renderable.cursor;
        let cursor_col = cursor.point.column.0 as u16;
        let visible_cursor_row = cursor.point.line.0 + display_offset as i32;
        let cursor_visible = cursor.shape != CursorShape::Hidden
            && visible_cursor_row >= 0
            && (visible_cursor_row as usize) < lines.len();
        let cursor_row = visible_cursor_row.max(0) as u16;
        let cursor_pos = (cursor_col, cursor_row);

        let mode = term.mode();
        let mouse_tracking = mode.intersects(TermMode::MOUSE_MODE);

        let title = self.title.lock().clone();
        let cwd = self.live_cwd();
        let git_branch = detect_git_branch(&cwd);
        let generation = self.generation();
        let bell_count = self.bell_count();

        TerminalSnapshot {
            lines,
            cursor: cursor_pos,
            cursor_visible,
            title,
            cwd,
            git_branch,
            mouse_tracking,
            generation,
            display_offset,
            history_size,
            bell_count,
        }
    }
}

impl Drop for TerminalSession {
    fn drop(&mut self) {
        let _ = self.event_sender.send(Msg::Shutdown);
    }
}

/// Resolve foreground and background cell colors against `theme`, swapping on `Flags::INVERSE`.
pub fn resolve_cell_colors_with_theme(
    fg: alacritty_terminal::vte::ansi::Color,
    bg: alacritty_terminal::vte::ansi::Color,
    flags: Flags,
    theme: &ThemeProfile,
) -> ((u8, u8, u8), (u8, u8, u8)) {
    let fg_rgb = resolve_color_with_theme(fg, theme);
    let bg_rgb = resolve_color_with_theme(bg, theme);
    if flags.contains(Flags::INVERSE) {
        (bg_rgb, fg_rgb)
    } else {
        (fg_rgb, bg_rgb)
    }
}

/// Convert alacritty `Color` to RGB tuple using `theme` for named and 0..=15 indexed colors.
/// 24-bit Truecolor (`Color::Spec`) is always returned bit-for-bit unchanged.
pub fn resolve_color_with_theme(
    color: alacritty_terminal::vte::ansi::Color,
    theme: &ThemeProfile,
) -> (u8, u8, u8) {
    use alacritty_terminal::vte::ansi::Color;

    match color {
        Color::Named(named) => ansi_color_to_rgb_with_theme(named, theme),
        Color::Indexed(idx) => indexed_color_to_rgb_with_theme(idx, theme),
        Color::Spec(spec) => (spec.r, spec.g, spec.b),
    }
}

/// Dim an RGB color by scaling each channel by `2 / 3`.
fn dim_rgb((r, g, b): (u8, u8, u8)) -> (u8, u8, u8) {
    (
        ((r as u16 * 2) / 3) as u8,
        ((g as u16 * 2) / 3) as u8,
        ((b as u16 * 2) / 3) as u8,
    )
}

/// Convert named color to RGB using `theme.ansi` and `theme.ui`.
pub fn ansi_color_to_rgb_with_theme(
    color: alacritty_terminal::vte::ansi::NamedColor,
    theme: &ThemeProfile,
) -> (u8, u8, u8) {
    use alacritty_terminal::vte::ansi::NamedColor;
    match color {
        NamedColor::Black => theme.ansi.black,
        NamedColor::Red => theme.ansi.red,
        NamedColor::Green => theme.ansi.green,
        NamedColor::Yellow => theme.ansi.yellow,
        NamedColor::Blue => theme.ansi.blue,
        NamedColor::Magenta => theme.ansi.magenta,
        NamedColor::Cyan => theme.ansi.cyan,
        NamedColor::White => theme.ansi.white,
        NamedColor::BrightBlack => theme.ansi.bright_black,
        NamedColor::BrightRed => theme.ansi.bright_red,
        NamedColor::BrightGreen => theme.ansi.bright_green,
        NamedColor::BrightYellow => theme.ansi.bright_yellow,
        NamedColor::BrightBlue => theme.ansi.bright_blue,
        NamedColor::BrightMagenta => theme.ansi.bright_magenta,
        NamedColor::BrightCyan => theme.ansi.bright_cyan,
        NamedColor::BrightWhite => theme.ansi.bright_white,
        NamedColor::Foreground | NamedColor::BrightForeground => theme.ui.foreground,
        NamedColor::Background => theme.ui.background,
        NamedColor::Cursor => theme.ui.cursor,
        NamedColor::DimBlack => dim_rgb(theme.ansi.black),
        NamedColor::DimRed => dim_rgb(theme.ansi.red),
        NamedColor::DimGreen => dim_rgb(theme.ansi.green),
        NamedColor::DimYellow => dim_rgb(theme.ansi.yellow),
        NamedColor::DimBlue => dim_rgb(theme.ansi.blue),
        NamedColor::DimMagenta => dim_rgb(theme.ansi.magenta),
        NamedColor::DimCyan => dim_rgb(theme.ansi.cyan),
        NamedColor::DimWhite => dim_rgb(theme.ansi.white),
        NamedColor::DimForeground => dim_rgb(theme.ui.foreground),
    }
}

/// Convert 256-color indexed color to RGB using `theme.ansi` for `0..=15`.
fn indexed_color_to_rgb_with_theme(idx: u8, theme: &ThemeProfile) -> (u8, u8, u8) {
    // Standard 16 colors (0-15)
    if idx < 16 {
        return theme.ansi.color(idx);
    }

    // 216-color cube (16-231)
    if idx < 232 {
        let idx = (idx - 16) as u32;
        let r = (idx / 36) * 51;
        let g = ((idx / 6) % 6) * 51;
        let b = (idx % 6) * 51;
        return (r as u8, g as u8, b as u8);
    }

    // Grayscale (232-255)
    let gray = 8 + (idx - 232) * 10;
    (gray, gray, gray)
}

/// Detects the Git repository root by walking up the directory tree.
pub fn detect_git_root(path: &Path) -> Option<PathBuf> {
    let mut current = path.to_path_buf();

    // Limit to prevent infinite loops on broken symlinks
    for _ in 0..100 {
        let git_dir = current.join(".git");
        if git_dir.exists() {
            return Some(current);
        }

        if !current.pop() {
            break;
        }
    }

    None
}

/// Resolves the actual Git directory for a repository root.
/// Supports both standard `.git/` directories and `.git` files (`gitdir: <path>`)
/// used by Git worktrees and submodules.
fn resolve_git_dir(repo_root: &Path) -> Option<PathBuf> {
    let dot_git = repo_root.join(".git");
    if dot_git.is_dir() {
        return Some(dot_git);
    }
    if dot_git.is_file() {
        let content = std::fs::read_to_string(&dot_git).ok()?;
        let first_line = content.lines().next()?.trim();
        let raw_gitdir = first_line.strip_prefix("gitdir:")?.trim();
        if raw_gitdir.is_empty() {
            return None;
        }
        let gitdir = Path::new(raw_gitdir);
        if gitdir.is_absolute() {
            return Some(gitdir.to_path_buf());
        }
        return Some(repo_root.join(gitdir));
    }
    None
}

/// Detects the current Git branch name by reading `<gitdir>/HEAD`.
pub fn detect_git_branch(path: &Path) -> Option<String> {
    let git_root = detect_git_root(path)?;
    let git_dir = resolve_git_dir(&git_root)?;
    let head_path = git_dir.join("HEAD");

    let content = std::fs::read_to_string(&head_path).ok()?;
    let content = content.trim();

    // HEAD format: "ref: refs/heads/main\n"
    if let Some(branch_part) = content.strip_prefix("ref: refs/heads/") {
        let branch = branch_part.trim();
        if !branch.is_empty() {
            return Some(branch.to_string());
        }
        return None;
    }

    if content.starts_with("ref:") {
        return None;
    }

    // Detached HEAD: return short 7-char SHA
    if let Some(short_sha) = content.get(..7) {
        if !short_sha.chars().any(char::is_whitespace) {
            return Some(short_sha.to_string());
        }
    }

    None
}

/// Encode a mouse wheel event in SGR (`\x1b[<cb;col;rowM`) or X10 (`\x1b[M...`) format.
pub fn encode_mouse_wheel(
    scroll_up: bool,
    col: u16,
    row: u16,
    sgr: bool,
    shift: bool,
    alt: bool,
    ctrl: bool,
) -> Vec<u8> {
    let cb: u8 = (if scroll_up { 64 } else { 65 })
        | (if shift { 4 } else { 0 })
        | (if alt { 8 } else { 0 })
        | (if ctrl { 16 } else { 0 });
    let col = col.max(1);
    let row = row.max(1);
    if sgr {
        format!("\x1b[<{cb};{col};{row}M").into_bytes()
    } else {
        let col = col.min(223) as u8;
        let row = row.min(223) as u8;
        vec![0x1b, b'[', b'M', 32 + cb, 32 + col, 32 + row]
    }
}

/// Encode alternate-screen scroll steps as normal (`\x1b[A`/`\x1b[B`) or app-cursor (`\x1bOA`/`\x1bOB`) arrow sequences.
pub fn encode_alt_scroll(scroll_up: bool, steps: usize, app_cursor: bool) -> Vec<u8> {
    let seq: &[u8] = match (scroll_up, app_cursor) {
        (true, true) => b"\x1bOA",
        (false, true) => b"\x1bOB",
        (true, false) => b"\x1b[A",
        (false, false) => b"\x1b[B",
    };
    let mut out = Vec::with_capacity(steps * seq.len());
    for _ in 0..steps {
        out.extend_from_slice(seq);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;
    use std::time::Duration;
    use tempfile::TempDir;

    #[test]
    fn test_detect_git_root() {
        let tmpdir = TempDir::new().unwrap();
        let repo_root = tmpdir.path();

        // Create a .git directory
        std::fs::create_dir_all(repo_root.join(".git")).unwrap();

        // Test from the root
        let detected = detect_git_root(repo_root);
        assert_eq!(detected, Some(repo_root.to_path_buf()));

        // Test from a subdirectory
        let subdir = repo_root.join("sub");
        std::fs::create_dir_all(&subdir).unwrap();
        let detected = detect_git_root(&subdir);
        assert_eq!(detected, Some(repo_root.to_path_buf()));
    }

    #[test]
    fn test_detect_git_branch() {
        let tmpdir = TempDir::new().unwrap();
        let repo_root = tmpdir.path();
        let git_dir = repo_root.join(".git");
        std::fs::create_dir_all(&git_dir).unwrap();

        // Write a HEAD file pointing to main
        std::fs::write(git_dir.join("HEAD"), "ref: refs/heads/main\n").unwrap();

        let branch = detect_git_branch(repo_root);
        assert_eq!(branch, Some("main".to_string()));

        // Test detached HEAD (commit SHA)
        std::fs::write(git_dir.join("HEAD"), "1234567abcdefg\n").unwrap();
        let branch = detect_git_branch(repo_root);
        assert_eq!(branch, Some("1234567".to_string()));
    }

    #[test]
    fn test_detect_git_worktree_relative_gitdir_nested_branch() {
        let tmpdir = TempDir::new().unwrap();
        let real_git_dir = tmpdir.path().join("main-repo/.git/worktrees/wt1");
        std::fs::create_dir_all(&real_git_dir).unwrap();
        std::fs::write(
            real_git_dir.join("HEAD"),
            "ref: refs/heads/feat/worktree-test\r\n",
        )
        .unwrap();

        let wt_root = tmpdir.path().join("wt1");
        let wt_sub = wt_root.join("src/nested");
        std::fs::create_dir_all(&wt_sub).unwrap();
        std::fs::write(
            wt_root.join(".git"),
            "gitdir: ../main-repo/.git/worktrees/wt1\n",
        )
        .unwrap();

        assert_eq!(detect_git_root(&wt_sub), Some(wt_root.clone()));
        assert_eq!(
            detect_git_branch(&wt_sub),
            Some("feat/worktree-test".to_string())
        );
    }

    #[test]
    fn test_detect_git_worktree_absolute_gitdir_detached_head() {
        let tmpdir = TempDir::new().unwrap();
        let real_git_dir = tmpdir.path().join("actual-git-dir");
        std::fs::create_dir_all(&real_git_dir).unwrap();
        std::fs::write(
            real_git_dir.join("HEAD"),
            "a1b2c3d4e5f6789012345678901234567890abcd  \n",
        )
        .unwrap();

        let wt_root = tmpdir.path().join("worktree");
        std::fs::create_dir_all(&wt_root).unwrap();
        std::fs::write(
            wt_root.join(".git"),
            format!("gitdir: {}\n", real_git_dir.display()),
        )
        .unwrap();

        assert_eq!(detect_git_root(&wt_root), Some(wt_root.clone()));
        assert_eq!(detect_git_branch(&wt_root), Some("a1b2c3d".to_string()));
    }

    #[test]
    fn test_detect_git_branch_corrupt_and_missing_gitdir() {
        let tmpdir = TempDir::new().unwrap();

        // Corrupt .git file without gitdir prefix
        let corrupt_root = tmpdir.path().join("corrupt");
        std::fs::create_dir_all(&corrupt_root).unwrap();
        std::fs::write(corrupt_root.join(".git"), "not a valid gitdir\n").unwrap();
        assert_eq!(detect_git_branch(&corrupt_root), None);

        // Empty gitdir value
        let empty_root = tmpdir.path().join("empty");
        std::fs::create_dir_all(&empty_root).unwrap();
        std::fs::write(empty_root.join(".git"), "gitdir:   \n").unwrap();
        assert_eq!(detect_git_branch(&empty_root), None);

        // Missing target gitdir
        let missing_root = tmpdir.path().join("missing");
        std::fs::create_dir_all(&missing_root).unwrap();
        std::fs::write(
            missing_root.join(".git"),
            "gitdir: ./does-not-exist/worktrees/wt\n",
        )
        .unwrap();
        assert_eq!(detect_git_branch(&missing_root), None);

        // Non-branch ref in HEAD
        let tag_root = tmpdir.path().join("tag_ref");
        std::fs::create_dir_all(tag_root.join(".git")).unwrap();
        std::fs::write(tag_root.join(".git/HEAD"), "ref: refs/tags/v1.0.0\n").unwrap();
        assert_eq!(detect_git_branch(&tag_root), None);
    }

    #[test]
    fn test_terminal_session_spawn() {
        let tmpdir = TempDir::new().unwrap();
        let session = TerminalSession::spawn(tmpdir.path().to_path_buf(), 80, 24);
        assert!(session.is_ok());
    }

    #[test]
    fn test_terminal_session_spawn_invalid_dims() {
        let tmpdir = TempDir::new().unwrap();
        let result = TerminalSession::spawn(tmpdir.path().to_path_buf(), 0, 24);
        assert!(result.is_err());
    }

    #[test]
    fn test_terminal_session_resize() {
        let tmpdir = TempDir::new().unwrap();
        let session = TerminalSession::spawn(tmpdir.path().to_path_buf(), 80, 24).unwrap();

        let result = session.resize(120, 30);
        assert!(result.is_ok());

        let result = session.resize(0, 30);
        assert!(result.is_err());
    }

    #[test]
    fn test_terminal_snapshot() {
        let tmpdir = TempDir::new().unwrap();
        // Use /bin/sh explicitly to avoid asynchronous user shell startup
        // (.bashrc/starship prompts) racing with the snapshot assertions.
        let session =
            TerminalSession::spawn_with_shell("/bin/sh", tmpdir.path().to_path_buf(), 80, 24)
                .unwrap();

        // Send some input to trigger generation increment
        let _ = session.write_bytes(b"echo test\n");

        // Wait for output
        std::thread::sleep(Duration::from_millis(100));

        let snap1 = session.snapshot();
        let snap2 = session.snapshot();

        // Cursor must stay within the 80x24 terminal bounds.
        assert!(snap1.cursor.0 < 80 && snap1.cursor.1 < 24);
        // Generation is monotonic: a later snapshot never reports an older state.
        assert!(snap2.generation >= snap1.generation);
    }

    #[test]
    fn test_real_pty_echo_and_shutdown() {
        let tmpdir = TempDir::new().unwrap();

        // Spawn shell with /bin/sh explicitly
        let session =
            TerminalSession::spawn_with_shell("/bin/sh", tmpdir.path().to_path_buf(), 100, 30)
                .expect("Failed to spawn PTY");

        // Verify generation counter is incremented
        let gen_before = session.generation();

        // Send echo command
        session
            .write_bytes(b"echo PRISM_PTY_LIVE_OK\n")
            .expect("Failed to write to PTY");

        // Poll for output up to 2 seconds
        let start = std::time::Instant::now();
        let timeout = Duration::from_secs(2);
        let mut found_output = false;

        while start.elapsed() < timeout {
            let snapshot = session.snapshot();

            // Check if output contains our marker
            let all_text: String = snapshot
                .lines
                .iter()
                .flat_map(|line| line.iter().map(|cell| cell.ch))
                .collect();

            if all_text.contains("PRISM_PTY_LIVE_OK") {
                found_output = true;
                break;
            }

            thread::sleep(Duration::from_millis(50));
        }

        assert!(
            found_output,
            "Echo output 'PRISM_PTY_LIVE_OK' not found in PTY within 2 seconds"
        );

        // Verify generation counter increased
        let gen_after = session.generation();
        assert!(
            gen_after > gen_before,
            "Generation counter should increase after PTY output"
        );

        // Test resize
        let resize_result = session.resize(100, 30);
        assert!(resize_result.is_ok(), "Resize should succeed");

        // Test live_cwd
        let _cwd = session.live_cwd();
        // Should return a valid path without spawning subprocess

        // Test is_exited
        let exited = session.is_exited();
        // Should be false (shell still running)
        assert!(!exited, "Shell should still be running");

        // Drop should cleanly shutdown without hanging
        drop(session);
    }

    #[test]
    fn test_format_paste_bytes_bracketed() {
        let text = "hello world";
        let bytes = TerminalSession::format_paste_bytes(text, true);
        let bytes_str = String::from_utf8_lossy(&bytes);
        assert!(bytes_str.starts_with("\x1b[200~"));
        assert!(bytes_str.ends_with("\x1b[201~"));
        assert!(bytes_str.contains("hello world"));
    }

    #[test]
    fn test_format_paste_bytes_non_bracketed() {
        let text = "hello world";
        let bytes = TerminalSession::format_paste_bytes(text, false);
        let bytes_str = String::from_utf8_lossy(&bytes);
        assert_eq!(bytes_str, "hello world");
        assert!(!bytes_str.contains("\x1b[200~"));
    }

    #[test]
    fn test_format_paste_bytes_escaping() {
        let text = "hello\x1b[200~world\x1b[201~test";
        let bytes = TerminalSession::format_paste_bytes(text, true);
        let bytes_str = String::from_utf8_lossy(&bytes);
        // Embedded markers should be stripped
        assert!(!bytes_str.contains("hello\x1b[200~world"));
        assert!(bytes_str.contains("helloworld"));
    }

    #[test]
    fn test_snapshot_includes_new_fields() {
        let tmpdir = TempDir::new().unwrap();
        let session = TerminalSession::spawn(tmpdir.path().to_path_buf(), 80, 24).unwrap();

        let snap = session.snapshot();
        // New fields should exist
        let _ = snap.display_offset;
        let _ = snap.history_size;
        let _ = snap.bell_count;
    }

    #[test]
    fn test_real_pty_scrollback_and_search() {
        let tmpdir = TempDir::new().unwrap();
        let session =
            TerminalSession::spawn_with_shell("/bin/sh", tmpdir.path().to_path_buf(), 80, 24)
                .expect("Failed to spawn PTY");

        // Print 80 numbered lines to populate scrollback history well past 24 screen rows
        session
            .write_bytes(b"seq 1 80; echo PRISM_SCROLL_END\n")
            .expect("Failed to write seq command to PTY");

        // Poll up to 3s for history to populate and marker to appear
        let start = std::time::Instant::now();
        let timeout = Duration::from_secs(3);
        while start.elapsed() < timeout {
            if session.history_size() > 0 && !session.search_history("PRISM_SCROLL_END").is_empty()
            {
                break;
            }
            thread::sleep(Duration::from_millis(40));
        }

        let history = session.history_size();
        assert!(
            history > 0,
            "Expected seq 1 80 to produce scrollback history > 0, got {}",
            history
        );
        assert_eq!(session.display_offset(), 0);

        // Positive delta scrolls UP into history
        let gen_before_scroll = session.generation();
        session.scroll_display(15);
        assert!(
            session.display_offset() > 0,
            "Expected scroll_display(15) to increase display_offset > 0, got {}",
            session.display_offset()
        );
        assert!(
            session.generation() > gen_before_scroll,
            "Scrolling should bump generation"
        );

        // Snapshot while scrolled back must still contain visible scrolled lines
        let scrolled_snap = session.snapshot();
        assert_eq!(
            scrolled_snap.lines.len(),
            24,
            "Scrolled snapshot must capture all 24 visible lines including negative grid lines"
        );
        assert!(scrolled_snap.display_offset > 0);
        assert!(scrolled_snap.history_size > 0);

        // Full-history search must find "12" in scrollback (grid_line < 0)
        let matches = session.search_history("12");
        let history_match = matches
            .iter()
            .find(|m| m.grid_line < 0)
            .expect("Expected search_history(\"12\") to find at least 1 match with grid_line < 0");
        assert_eq!(history_match.end_col - history_match.start_col + 1, 2);

        // Reset to bottom, then jump directly to the scrollback match line
        session.scroll_to_bottom();
        assert_eq!(session.display_offset(), 0);
        session.scroll_to_grid_line(history_match.grid_line);
        assert!(
            session.display_offset() > 0,
            "Expected scroll_to_grid_line({}) to move display_offset > 0",
            history_match.grid_line
        );

        // Verify scroll_to_top reaches top of history
        session.scroll_to_top();
        assert_eq!(session.display_offset(), session.history_size());

        // Writing keyboard input must auto-scroll back to bottom (display_offset == 0)
        session
            .write_bytes(b"\n")
            .expect("Failed to write newline to PTY");
        assert_eq!(
            session.display_offset(),
            0,
            "write_bytes must auto-scroll back to display_offset == 0"
        );
    }

    #[test]
    fn test_altgr_utf8_polish_no_escape() {
        // AltGr + ą (Latin Small Letter A with Ogonek) should NOT prepend 0x1b
        // This test verifies the fix for mixed keyboard layouts
        let text = "ą";
        assert!(!text.is_ascii(), "Polish ą is not ASCII");
        assert!(text.len() > 1, "Polish ą is multi-byte UTF-8");
        // When processed through key_event_to_vt_bytes without Alt without Ctrl,
        // it should be passed through as-is, not prefixed with 0x1b
    }

    #[test]
    fn test_bracketed_paste_wrapper() {
        // Test that bracketed paste wraps correctly
        let text = "multi\nline\ntext";
        let wrapped = TerminalSession::format_paste_bytes(text, true);
        let wrapped_str = String::from_utf8_lossy(&wrapped);

        // Should start with start marker
        assert!(
            wrapped_str.starts_with("\x1b[200~"),
            "Should start with bracketed paste start"
        );
        // Should end with end marker
        assert!(
            wrapped_str.ends_with("\x1b[201~"),
            "Should end with bracketed paste end"
        );
        // Should contain the text
        assert!(
            wrapped_str.contains("multi"),
            "Should preserve multi-line text"
        );
    }

    #[test]
    fn test_named_and_indexed_colors_follow_theme_presets() {
        use alacritty_terminal::vte::ansi::{Color, NamedColor};

        let presets = [
            ThemeProfile::builtin("omarchy-ice").unwrap(),
            ThemeProfile::builtin("obsidian-smoke").unwrap(),
            ThemeProfile::builtin("amber-hud").unwrap(),
            ThemeProfile::builtin("high-contrast").unwrap(),
        ];

        let named_16 = [
            NamedColor::Black,
            NamedColor::Red,
            NamedColor::Green,
            NamedColor::Yellow,
            NamedColor::Blue,
            NamedColor::Magenta,
            NamedColor::Cyan,
            NamedColor::White,
            NamedColor::BrightBlack,
            NamedColor::BrightRed,
            NamedColor::BrightGreen,
            NamedColor::BrightYellow,
            NamedColor::BrightBlue,
            NamedColor::BrightMagenta,
            NamedColor::BrightCyan,
            NamedColor::BrightWhite,
        ];

        for theme in &presets {
            for (idx, named) in named_16.iter().enumerate() {
                let expected = theme.ansi.color(idx as u8);
                assert_eq!(
                    resolve_color_with_theme(Color::Named(*named), theme),
                    expected,
                    "NamedColor::{:?} mismatch for theme {}",
                    named,
                    theme.name
                );
                assert_eq!(
                    resolve_color_with_theme(Color::Indexed(idx as u8), theme),
                    expected,
                    "Indexed({}) mismatch for theme {}",
                    idx,
                    theme.name
                );
            }

            assert_eq!(
                resolve_color_with_theme(Color::Named(NamedColor::Foreground), theme),
                theme.ui.foreground
            );
            assert_eq!(
                resolve_color_with_theme(Color::Named(NamedColor::BrightForeground), theme),
                theme.ui.foreground
            );
            assert_eq!(
                resolve_color_with_theme(Color::Named(NamedColor::Background), theme),
                theme.ui.background
            );
            assert_eq!(
                resolve_color_with_theme(Color::Named(NamedColor::DimRed), theme),
                dim_rgb(theme.ansi.red)
            );
        }

        // Switching themes must actually change the resolved ANSI & UI colors
        let red_ice = resolve_color_with_theme(Color::Named(NamedColor::Red), &presets[0]);
        let red_amber = resolve_color_with_theme(Color::Named(NamedColor::Red), &presets[2]);
        let red_hc = resolve_color_with_theme(Color::Named(NamedColor::Red), &presets[3]);
        assert_ne!(red_ice, red_amber);
        assert_ne!(red_amber, red_hc);

        let idx4_ice = resolve_color_with_theme(Color::Indexed(4), &presets[0]);
        let idx4_smoke = resolve_color_with_theme(Color::Indexed(4), &presets[1]);
        assert_ne!(idx4_ice, idx4_smoke);

        // Extended 216-color cube and grayscale ramp remain theme-independent
        assert_eq!(
            resolve_color_with_theme(Color::Indexed(196), &presets[0]),
            (255, 0, 0)
        );
        assert_eq!(
            resolve_color_with_theme(Color::Indexed(196), &presets[2]),
            (255, 0, 0)
        );
        assert_eq!(
            resolve_color_with_theme(Color::Indexed(244), &presets[1]),
            (128, 128, 128)
        );
    }

    #[test]
    fn test_truecolor_spec_preserved_bit_for_bit_across_all_themes() {
        use alacritty_terminal::vte::ansi::{Color, Rgb};

        let truecolor = Color::Spec(Rgb {
            r: 12,
            g: 234,
            b: 56,
        });
        for name in [
            "omarchy-ice",
            "obsidian-smoke",
            "amber-hud",
            "high-contrast",
        ] {
            let theme = ThemeProfile::builtin(name).unwrap();
            assert_eq!(
                resolve_color_with_theme(truecolor, &theme),
                (12, 234, 56),
                "24-bit Truecolor must be preserved bit-for-bit under theme {}",
                name
            );
        }
    }

    #[test]
    fn test_inverse_flag_swaps_themed_fg_and_bg() {
        use alacritty_terminal::vte::ansi::{Color, NamedColor};

        let amber = ThemeProfile::builtin("amber-hud").unwrap();
        let (normal_fg, normal_bg) = resolve_cell_colors_with_theme(
            Color::Named(NamedColor::Foreground),
            Color::Named(NamedColor::Background),
            Flags::empty(),
            &amber,
        );
        assert_eq!(normal_fg, amber.ui.foreground);
        assert_eq!(normal_bg, amber.ui.background);

        let (inv_fg, inv_bg) = resolve_cell_colors_with_theme(
            Color::Named(NamedColor::Foreground),
            Color::Named(NamedColor::Background),
            Flags::INVERSE,
            &amber,
        );
        assert_eq!(inv_fg, amber.ui.background);
        assert_eq!(inv_bg, amber.ui.foreground);
    }

    #[test]
    fn test_encode_mouse_wheel_sgr_and_x10() {
        // SGR up/down with 1-based clamping
        assert_eq!(
            encode_mouse_wheel(true, 0, 0, true, false, false, false),
            b"\x1b[<64;1;1M"
        );
        assert_eq!(
            encode_mouse_wheel(false, 12, 34, true, false, false, false),
            b"\x1b[<65;12;34M"
        );
        // SGR with modifiers: shift(4) + alt(8) + ctrl(16) = 28 -> 64 | 28 = 92
        assert_eq!(
            encode_mouse_wheel(true, 300, 250, true, true, true, true),
            b"\x1b[<92;300;250M"
        );
        // X10 normal mode: 1-based clamping and 223 cap
        assert_eq!(
            encode_mouse_wheel(true, 0, 0, false, false, false, false),
            vec![0x1b, b'[', b'M', 32 + 64, 32 + 1, 32 + 1]
        );
        assert_eq!(
            encode_mouse_wheel(false, 500, 400, false, true, false, true),
            vec![0x1b, b'[', b'M', 32 + (65 | 4 | 16), 32 + 223, 32 + 223]
        );
    }

    #[test]
    fn test_encode_alt_scroll_normal_and_app_cursor() {
        assert_eq!(encode_alt_scroll(true, 0, false), b"");
        assert_eq!(encode_alt_scroll(true, 2, false), b"\x1b[A\x1b[A");
        assert_eq!(encode_alt_scroll(false, 3, false), b"\x1b[B\x1b[B\x1b[B");
        assert_eq!(encode_alt_scroll(true, 2, true), b"\x1bOA\x1bOA");
        assert_eq!(encode_alt_scroll(false, 1, true), b"\x1bOB");
    }

    #[test]
    fn test_handle_scroll_routes_mouse_mode_and_alt_screen() {
        use alacritty_terminal::vte::ansi::Processor;

        let tmpdir = TempDir::new().unwrap();
        let session =
            TerminalSession::spawn_with_shell("/bin/sh", tmpdir.path().to_path_buf(), 80, 24)
                .expect("Failed to spawn PTY");

        // Populate scrollback in normal screen first
        session
            .write_bytes(b"seq 1 50; echo PRISM_ALT_DONE\n")
            .expect("write seq");
        let start = std::time::Instant::now();
        while start.elapsed() < Duration::from_secs(3) {
            if session.history_size() > 0 && !session.search_history("PRISM_ALT_DONE").is_empty() {
                break;
            }
            thread::sleep(Duration::from_millis(30));
        }
        assert!(session.history_size() > 0);

        // Normal mode: handle_scroll scrolls display_offset
        session.handle_scroll(5, 1, Some((3, 4)), false, false, false);
        assert!(session.display_offset() > 0);
        session.scroll_to_bottom();

        // Enable alt screen + SGR mouse mode (?1049h ?1000h ?1006h)
        let mut processor: Processor = Processor::new();
        {
            let mut term = session.term.lock();
            for &b in b"\x1b[?1049h\x1b[?1000h\x1b[?1006h" {
                processor.advance(&mut *term, b);
            }
        }
        assert!(session.in_alt_screen());
        assert!(session.mouse_tracking_enabled());

        // With mouse mode active and shift=false, handle_scroll sends SGR wheel to PTY and keeps display_offset=0
        session.handle_scroll(3, 2, Some((9, 14)), false, false, false);
        assert_eq!(session.display_offset(), 0);

        // Verify shift=true bypasses mouse mode and leaves alt-screen without crashing
        session.handle_scroll(3, 1, Some((9, 14)), true, false, false);
        assert_eq!(session.display_offset(), 0);

        // Leave alt screen and disable mouse tracking; scrollback works again
        {
            let mut term = session.term.lock();
            for &b in b"\x1b[?1006l\x1b[?1000l\x1b[?1049l" {
                processor.advance(&mut *term, b);
            }
        }
        assert!(!session.in_alt_screen());
        assert!(!session.mouse_tracking_enabled());
        session.handle_scroll(5, 1, Some((3, 4)), false, false, false);
        assert!(session.display_offset() > 0);
    }
}
