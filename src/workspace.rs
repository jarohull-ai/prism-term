use crate::pty::{detect_git_branch, detect_git_root, TerminalSession};
use std::path::PathBuf;

/// A single terminal tab within a panel.
#[derive(Debug)]
pub struct Tab {
    pub id: u64,
    pub title: String,
    pub session: Option<TerminalSession>,
    pub last_grid_size: (u16, u16),
    pub has_activity: bool,
    pub last_seen_gen: u64,
    pub last_seen_bell: u64,
}

impl Tab {
    fn new(id: u64, title: String) -> Self {
        Tab {
            id,
            title,
            session: None,
            last_grid_size: (104, 28),
            has_activity: false,
            last_seen_gen: 0,
            last_seen_bell: 0,
        }
    }

    fn with_session(mut self, session: TerminalSession) -> Self {
        self.session = Some(session);
        self
    }

    /// Resize the tab's live PTY only when `(cols, rows)` changed.
    /// Returns `true` if a resize was applied.
    pub fn sync_pty_grid(&mut self, cols: u16, rows: u16) -> bool {
        if self.last_grid_size == (cols, rows) {
            return false;
        }
        if let Some(ref session) = self.session {
            if session.resize(cols, rows).is_ok() {
                self.last_grid_size = (cols, rows);
                return true;
            }
        }
        false
    }
}

/// A panel contains multiple terminal tabs and displays them in a workspace.
#[derive(Debug)]
pub struct Panel {
    pub id: u64,
    pub root_dir: PathBuf,
    pub display_label: String,
    pub git_branch: Option<String>,
    pub tabs: Vec<Tab>,
    pub active_tab: usize,
    pub has_activity: bool,
}

impl Panel {
    fn new(id: u64, root_dir: PathBuf) -> Self {
        let display_label = root_dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("Panel")
            .to_string();

        let git_branch = detect_git_branch(&root_dir);

        Panel {
            id,
            root_dir,
            display_label,
            git_branch,
            tabs: vec![],
            active_tab: 0,
            has_activity: false,
        }
    }

    /// Create a new tab in this panel
    pub fn new_tab(&mut self, title: String) -> Result<u64, String> {
        let tab_id = self.tabs.len() as u64;
        let session = TerminalSession::spawn(self.root_dir.clone(), 104, 28)?;

        let tab = Tab::new(tab_id, title).with_session(session);
        self.tabs.push(tab);
        self.active_tab = self.tabs.len() - 1;

        Ok(tab_id)
    }

    /// Close the active tab (or entire panel if only one tab)
    pub fn close_active_tab(&mut self) -> Result<bool, String> {
        if self.tabs.is_empty() {
            return Ok(false); // Panel should close
        }

        self.tabs.remove(self.active_tab);

        if self.tabs.is_empty() {
            Ok(false) // Signal to close panel
        } else {
            if self.active_tab >= self.tabs.len() {
                self.active_tab = self.tabs.len() - 1;
            }
            Ok(true) // Panel still has tabs
        }
    }

    /// Select a tab by index
    pub fn select_tab(&mut self, idx: usize) -> Result<(), String> {
        if idx >= self.tabs.len() {
            return Err(format!("Tab index {} out of bounds", idx));
        }
        self.active_tab = idx;
        Ok(())
    }

    /// Update Git branch info if the cwd changed
    pub fn sync_git_info(&mut self) {
        self.git_branch = detect_git_branch(&self.root_dir);
    }

    /// Resize all tabs in this panel whose PTY grid differs from `(cols, rows)`.
    /// Returns `true` if any tab was resized.
    pub fn sync_pty_grid(&mut self, cols: u16, rows: u16) -> bool {
        let mut resized = false;
        for tab in &mut self.tabs {
            if tab.sync_pty_grid(cols, rows) {
                resized = true;
            }
        }
        resized
    }
}

/// The main workspace containing multiple panels.
#[derive(Debug)]
pub struct Workspace {
    pub panels: Vec<Panel>,
    pub active_panel: usize,
    pub auto_panel_on_project_change: bool,
    pub glass_density: f32,
    next_panel_id: u64,
}

impl Workspace {
    pub fn new() -> Self {
        Workspace {
            panels: vec![],
            active_panel: 0,
            auto_panel_on_project_change: false,
            glass_density: 0.78,
            next_panel_id: 0,
        }
    }

    /// Create a new panel at the given directory
    pub fn new_panel(&mut self, cwd: PathBuf) -> Result<u64, String> {
        let id = self.next_panel_id;
        self.next_panel_id += 1;

        let mut panel = Panel::new(id, cwd);
        panel.new_tab("shell".to_string())?;

        self.panels.push(panel);
        self.active_panel = self.panels.len() - 1;

        Ok(id)
    }

    /// Create a new tab in the active panel
    pub fn new_tab_in_active_panel(&mut self) -> Result<u64, String> {
        if self.panels.is_empty() {
            return Err("No active panel".to_string());
        }

        let panel = &mut self.panels[self.active_panel];
        panel.new_tab(format!("tab-{}", panel.tabs.len()))
    }

    /// Close the active tab or entire panel
    pub fn close_active_tab_or_panel(&mut self) -> Result<(), String> {
        if self.panels.is_empty() {
            return Err("No active panel".to_string());
        }

        let keep_panel = self.panels[self.active_panel].close_active_tab()?;

        if !keep_panel {
            self.panels.remove(self.active_panel);
            if self.active_panel >= self.panels.len() && !self.panels.is_empty() {
                self.active_panel = self.panels.len() - 1;
            }
        }

        Ok(())
    }

    /// Select a panel by index
    pub fn select_panel(&mut self, idx: usize) -> Result<(), String> {
        if idx >= self.panels.len() {
            return Err(format!("Panel index {} out of bounds", idx));
        }
        self.active_panel = idx;
        Ok(())
    }

    /// Select a tab in the active panel
    pub fn select_tab(&mut self, idx: usize) -> Result<(), String> {
        if self.panels.is_empty() {
            return Err("No active panel".to_string());
        }
        self.panels[self.active_panel].select_tab(idx)
    }

    /// Cycle to the next or previous panel
    pub fn cycle_panel(&mut self, delta: i32) {
        if self.panels.is_empty() {
            return;
        }

        let count = self.panels.len() as i32;
        let next = (self.active_panel as i32 + delta).rem_euclid(count) as usize;
        let _ = self.select_panel(next);
    }

    /// Synchronize panel Git info (after cwd changes detected)
    pub fn sync_cwd_and_auto_panel(&mut self, new_cwd: PathBuf) -> Result<(), String> {
        if self.panels.is_empty() {
            return Ok(());
        }

        let old_root = self.panels[self.active_panel].root_dir.clone();
        let old_git_root = detect_git_root(&old_root);
        let new_git_root = detect_git_root(&new_cwd);

        // Update the active panel's cwd and git info
        self.panels[self.active_panel].root_dir = new_cwd.clone();
        self.panels[self.active_panel].sync_git_info();

        // Auto-create a new panel if Git root changed and feature enabled
        if self.auto_panel_on_project_change && old_git_root != new_git_root {
            self.new_panel(new_cwd)?;
        }

        Ok(())
    }

    /// Set glass density (UI styling parameter)
    #[allow(clippy::manual_clamp)]
    pub fn set_glass_density(&mut self, density: f32) {
        self.glass_density = density.max(0.45).min(0.98);
    }

    /// Update activity flags on all tabs based on generation/bell changes
    pub fn update_activity(&mut self) {
        for panel in &mut self.panels {
            for tab in &mut panel.tabs {
                if let Some(ref session) = tab.session {
                    let current_gen = session.generation();
                    let current_bell = session.bell_count();

                    if current_gen != tab.last_seen_gen || current_bell != tab.last_seen_bell {
                        tab.has_activity = true;
                        tab.last_seen_gen = current_gen;
                        tab.last_seen_bell = current_bell;
                    }
                }
            }
        }
    }

    /// Clear activity flag on the active tab
    pub fn clear_active_tab_activity(&mut self) {
        if !self.panels.is_empty() && !self.panels[self.active_panel].tabs.is_empty() {
            let active_tab_idx = self.panels[self.active_panel].active_tab;

            let (gen, bell) = if let Some(ref session) =
                self.panels[self.active_panel].tabs[active_tab_idx].session
            {
                (session.generation(), session.bell_count())
            } else {
                (0, 0)
            };

            self.panels[self.active_panel].tabs[active_tab_idx].has_activity = false;
            self.panels[self.active_panel].tabs[active_tab_idx].last_seen_gen = gen;
            self.panels[self.active_panel].tabs[active_tab_idx].last_seen_bell = bell;
        }
    }

    /// Remove exited sessions and empty panels. Returns true if all panels exited.
    pub fn prune_exited_sessions(&mut self) -> bool {
        for panel in &mut self.panels {
            panel.tabs.retain(|tab| {
                if let Some(ref session) = tab.session {
                    !session.is_exited()
                } else {
                    true
                }
            });
        }

        self.panels.retain(|p| !p.tabs.is_empty());

        // Keep indices valid
        if self.active_panel >= self.panels.len() && !self.panels.is_empty() {
            self.active_panel = self.panels.len() - 1;
        }

        self.panels.is_empty()
    }
}

impl Default for Workspace {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn test_workspace_new() {
        let ws = Workspace::new();
        assert_eq!(ws.panels.len(), 0);
        assert_eq!(ws.active_panel, 0);
        assert!(!ws.auto_panel_on_project_change);
        assert_eq!(ws.glass_density, 0.78);
    }

    #[test]
    fn test_workspace_new_panel() {
        let mut ws = Workspace::new();
        let tmpdir = TempDir::new().unwrap();

        let panel_id = ws.new_panel(tmpdir.path().to_path_buf());
        assert!(panel_id.is_ok());
        assert_eq!(ws.panels.len(), 1);
        assert_eq!(ws.active_panel, 0);
        assert_eq!(ws.panels[0].tabs.len(), 1);
    }

    #[test]
    fn test_workspace_new_tab() {
        let mut ws = Workspace::new();
        let tmpdir = TempDir::new().unwrap();

        ws.new_panel(tmpdir.path().to_path_buf()).unwrap();
        let tab_id = ws.new_tab_in_active_panel();
        assert!(tab_id.is_ok());
        assert_eq!(ws.panels[0].tabs.len(), 2);
    }

    #[test]
    fn test_workspace_select_panel() {
        let mut ws = Workspace::new();
        let tmpdir = TempDir::new().unwrap();

        ws.new_panel(tmpdir.path().to_path_buf()).unwrap();
        ws.new_panel(tmpdir.path().to_path_buf()).unwrap();

        assert!(ws.select_panel(1).is_ok());
        assert_eq!(ws.active_panel, 1);

        assert!(ws.select_panel(5).is_err());
    }

    #[test]
    fn test_workspace_cycle_panel() {
        let mut ws = Workspace::new();
        let tmpdir = TempDir::new().unwrap();

        ws.new_panel(tmpdir.path().to_path_buf()).unwrap();
        ws.new_panel(tmpdir.path().to_path_buf()).unwrap();

        ws.active_panel = 0;
        ws.cycle_panel(1);
        assert_eq!(ws.active_panel, 1);

        ws.cycle_panel(1);
        assert_eq!(ws.active_panel, 0);
    }

    #[test]
    fn test_workspace_close_tab() {
        let mut ws = Workspace::new();
        let tmpdir = TempDir::new().unwrap();

        ws.new_panel(tmpdir.path().to_path_buf()).unwrap();
        ws.new_tab_in_active_panel().unwrap();

        assert_eq!(ws.panels[0].tabs.len(), 2);
        ws.close_active_tab_or_panel().unwrap();
        assert_eq!(ws.panels[0].tabs.len(), 1);
    }

    #[test]
    fn test_workspace_close_last_tab_closes_panel() {
        let mut ws = Workspace::new();
        let tmpdir = TempDir::new().unwrap();

        ws.new_panel(tmpdir.path().to_path_buf()).unwrap();
        assert_eq!(ws.panels.len(), 1);

        ws.close_active_tab_or_panel().unwrap();
        assert_eq!(ws.panels.len(), 0);
    }

    #[test]
    fn test_workspace_glass_density_clamping() {
        let mut ws = Workspace::new();

        ws.set_glass_density(0.2);
        assert_eq!(ws.glass_density, 0.45); // Clamped to min

        ws.set_glass_density(1.5);
        assert_eq!(ws.glass_density, 0.98); // Clamped to max

        ws.set_glass_density(0.7);
        assert_eq!(ws.glass_density, 0.7); // Within range
    }

    #[test]
    fn test_panel_sync_pty_grid_tracks_changes() {
        let mut ws = Workspace::new();
        let tmpdir = TempDir::new().unwrap();
        ws.new_panel(tmpdir.path().to_path_buf()).unwrap();

        let panel = &mut ws.panels[0];
        // Initial size is (104, 28), so syncing to same size is a no-op
        assert!(!panel.sync_pty_grid(104, 28));
        // Resizing to Focus grid triggers PTY resize and updates tracked size
        assert!(panel.sync_pty_grid(180, 44));
        assert_eq!(panel.tabs[0].last_grid_size, (180, 44));
        // Repeating the same size is a no-op
        assert!(!panel.sync_pty_grid(180, 44));
    }

    #[test]
    fn test_update_activity() {
        let mut ws = Workspace::new();
        let tmpdir = TempDir::new().unwrap();
        ws.new_panel(tmpdir.path().to_path_buf()).unwrap();

        // Initially no activity
        assert!(!ws.panels[0].tabs[0].has_activity);

        // Update activity (should detect generation changes)
        ws.update_activity();
        // Activity flag depends on generation changes, which depend on PTY output
    }

    #[test]
    fn test_clear_active_tab_activity() {
        let mut ws = Workspace::new();
        let tmpdir = TempDir::new().unwrap();
        ws.new_panel(tmpdir.path().to_path_buf()).unwrap();

        ws.panels[0].tabs[0].has_activity = true;
        ws.clear_active_tab_activity();
        assert!(!ws.panels[0].tabs[0].has_activity);
    }

    #[test]
    fn test_prune_exited_sessions() {
        let mut ws = Workspace::new();
        let tmpdir = TempDir::new().unwrap();
        ws.new_panel(tmpdir.path().to_path_buf()).unwrap();

        // Panel should have one tab
        assert_eq!(ws.panels[0].tabs.len(), 1);

        // Prune should not remove live sessions
        assert!(!ws.prune_exited_sessions());
        assert_eq!(ws.panels.len(), 1);
    }

    #[test]
    fn test_prune_exited_sessions_all_exited() {
        let mut ws = Workspace::new();

        // Create a panel with tabs
        let tmpdir = TempDir::new().unwrap();
        ws.new_panel(tmpdir.path().to_path_buf()).unwrap();

        // Mark all sessions as exited by removing them (simulating exits)
        ws.panels[0].tabs.clear();

        // Prune should remove empty panels
        assert!(ws.prune_exited_sessions());
        assert_eq!(ws.panels.len(), 0);
    }
}
