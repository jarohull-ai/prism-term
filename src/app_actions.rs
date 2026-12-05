//! Workspace, view-mode, search, clipboard, appearance, config, and HUD/context-menu
//! action methods for `PrismTerminalApp`.

use crate::input::{copy_text_to_clipboard, paste_text_from_clipboard};
use crate::PrismTerminalApp;
use log::{error, info, warn};
use prism_term::panel_pass::{PANEL_TEX_HEIGHT, PANEL_TEX_WIDTH};
use prism_term::{
    accent_rgb_f32, compute_terminal_grid_with_line_height, default_themes_dir,
    discover_monospace_fonts, extract_selected_text, font_family_options, list_available_themes,
    parse_theme_toml, resolve_theme, rgb_u8_to_f32, save_theme_to_path, tr, ContextMenuAction,
    HudAction, LayoutEngine, PrismConfig, SettingsAction, SettingsPanelView, TerminalCell,
    TerminalSession, TerminalSnapshot, TextKey, ThemeProfile, ViewMode,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use winit::event_loop::ActiveEventLoop;

impl PrismTerminalApp {
    pub(crate) fn save_config(&self) {
        let Some(ref path) = self.config_path else {
            return;
        };
        let cfg = PrismConfig {
            active_theme: self.active_theme.name.clone(),
            language: Some(self.lang),
            font_family: self.font_family.clone(),
            font_size: self.font_size,
            line_height: self.line_height,
            glass_density: self.workspace.glass_density,
            window_opacity: self.window_opacity,
            default_view: self.view_mode,
            startup_panels: self.startup_panels,
            auto_panel_on_project_change: self.workspace.auto_panel_on_project_change,
            reduced_motion: self.reduced_motion,
            reduced_transparency: self.reduced_transparency,
        };
        if let Err(e) = PrismConfig::save_to_path(path, &cfg) {
            warn!("Failed to save config to {:?}: {}", path, e);
        }
    }

    pub(crate) fn set_reduced_motion(&mut self, enabled: bool) {
        self.reduced_motion = enabled;
        self.layout_engine.set_reduced_motion(enabled);
        if enabled {
            // Suppress OrbitInertia coasting and snap the carousel to the nearest panel
            // immediately, without waiting for the next frame's animation step.
            self.orbit_inertia.stop();
            self.snap_orbit_to_nearest_panel();
        }
    }

    pub(crate) fn show_toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now() + Duration::from_secs(2)));
        self.needs_redraw = true;
    }

    pub(crate) fn current_toast(&mut self, now: Instant) -> Option<String> {
        if let Some((ref msg, deadline)) = self.toast {
            if now < deadline {
                return Some(msg.clone());
            }
            self.toast = None;
        }
        None
    }

    pub(crate) fn active_session(&self) -> Option<&TerminalSession> {
        self.workspace
            .panels
            .get(self.workspace.active_panel)
            .and_then(|panel| {
                panel
                    .tabs
                    .get(panel.active_tab)
                    .and_then(|tab| tab.session.as_ref())
            })
    }

    pub(crate) fn active_panel_rows(&self) -> u16 {
        let active_idx = self.workspace.active_panel;
        self.workspace
            .panels
            .get(active_idx)
            .and_then(|p| p.tabs.get(p.active_tab))
            .map(|t| t.last_grid_size.1)
            .unwrap_or(24)
    }

    pub(crate) fn write_to_active_pty(&self, bytes: &[u8]) {
        if let Some(session) = self.active_session() {
            let _ = session.write_bytes(bytes);
        }
    }

    pub(crate) fn clear_panel_interactive_state(&mut self) {
        self.selection = None;
        self.hovered_url = None;
        self.lmb_dragging_selection = false;
        self.search_matches.clear();
        self.search_active_idx = 0;
        if self.search_open {
            self.recompute_search();
        }
    }

    pub(crate) fn setup_initial_panels(&mut self) {
        let primary_cwd = self
            .startup_cwd
            .clone()
            .filter(|p| p.is_dir())
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/")));

        if let Err(e) = self.workspace.new_panel(primary_cwd.clone()) {
            error!("Failed to create initial panel 1: {}", e);
            return;
        }

        let home = PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".to_string()));
        let work_dir = home.join("Work");
        let panel2_path = if work_dir.exists() {
            work_dir
        } else {
            home.clone()
        };

        for idx in 1..self.startup_panels {
            let dir = match idx {
                1 => panel2_path.clone(),
                2 => home.clone(),
                _ => primary_cwd.clone(),
            };
            let _ = self.workspace.new_panel(dir);
        }

        // Focus panel 0 at startup
        let _ = self.workspace.select_panel(0);

        self.layout_engine = LayoutEngine::new(self.workspace.panels.len(), self.view_mode);
        self.layout_engine.set_reduced_motion(self.reduced_motion);
        if let Some(gpu) = self.gpu.as_ref() {
            self.layout_engine
                .set_viewport_size(gpu.config.width, gpu.config.height);
        }
        self.layout_engine
            .update_targets(self.workspace.panels.len(), self.workspace.active_panel);
        self.sync_panel_caches();
    }

    pub(crate) fn sync_panel_caches(&mut self) {
        let active_ids: Vec<u64> = self.workspace.panels.iter().map(|p| p.id).collect();

        // Keep cached_snapshots aligned with workspace.panels by panel ID
        let mut old_by_id: HashMap<u64, Option<TerminalSnapshot>> = self
            .cached_panel_ids
            .drain(..)
            .zip(self.cached_snapshots.drain(..))
            .collect();

        for &id in &active_ids {
            self.cached_panel_ids.push(id);
            self.cached_snapshots
                .push(old_by_id.remove(&id).unwrap_or(None));
        }

        if let Some(gpu) = self.gpu.as_mut() {
            gpu.panel_caches.retain(|id, _| active_ids.contains(id));
            for &id in &active_ids {
                gpu.panel_caches
                    .entry(id)
                    .or_insert_with(|| gpu.panel_renderer.create_cache(&gpu.device));
            }
        }
    }

    pub(crate) fn sync_live_cwds(&mut self) {
        if self.workspace.panels.is_empty() {
            return;
        }
        let active_idx = self.workspace.active_panel;
        let new_cwd = self.workspace.panels.get(active_idx).and_then(|panel| {
            panel
                .tabs
                .get(panel.active_tab)
                .and_then(|t| t.session.as_ref())
                .map(|s| s.live_cwd())
        });

        if let Some(cwd) = new_cwd {
            if self.workspace.panels[active_idx].root_dir != cwd {
                let prev_count = self.workspace.panels.len();
                if let Err(e) = self.workspace.sync_cwd_and_auto_panel(cwd) {
                    warn!("Failed to sync cwd: {}", e);
                } else {
                    if let Some(label) = self.workspace.panels[active_idx]
                        .root_dir
                        .file_name()
                        .and_then(|n| n.to_str())
                    {
                        self.workspace.panels[active_idx].display_label = label.to_string();
                    }
                    if self.workspace.panels.len() != prev_count {
                        self.layout_engine.update_targets(
                            self.workspace.panels.len(),
                            self.workspace.active_panel,
                        );
                        self.sync_panel_caches();
                    }
                    self.needs_redraw = true;
                }
            }
        }
    }

    pub(crate) fn any_panel_pty_dirty(&self) -> bool {
        let Some(gpu) = self.gpu.as_ref() else {
            return false;
        };
        for panel in &self.workspace.panels {
            let Some(cache) = gpu.panel_caches.get(&panel.id) else {
                return true;
            };
            if !cache.has_rendered {
                return true;
            }
            for tab in &panel.tabs {
                if let Some(ref session) = tab.session {
                    if session.is_exited() {
                        return true;
                    }
                    if session.generation() != tab.last_seen_gen
                        || session.bell_count() != tab.last_seen_bell
                    {
                        return true;
                    }
                }
            }
            if let Some(session) = panel
                .tabs
                .get(panel.active_tab)
                .and_then(|t| t.session.as_ref())
            {
                if session.generation() != cache.last_generation {
                    return true;
                }
            }
        }
        false
    }

    /// Synchronize workspace sessions, activity indicators, inertia, layout animation,
    /// and live CWD/theme state at the start of a frame.
    /// Returns `None` if all sessions exited and `event_loop.exit()` was triggered,
    /// or `Some((animating, inertia_active))` to proceed with GPU rendering.
    pub(crate) fn step_frame_workspace_state(
        &mut self,
        now: Instant,
        dt: f32,
        event_loop: &ActiveEventLoop,
    ) -> Option<(bool, bool)> {
        // 0. Auto-close exited PTY sessions and exit if workspace becomes empty
        let prev_panel_count = self.workspace.panels.len();
        if self.workspace.prune_exited_sessions() {
            info!("All terminal sessions exited, closing PRISM Terminal");
            event_loop.exit();
            return None;
        }
        if self.workspace.panels.len() != prev_panel_count {
            self.layout_engine
                .update_targets(self.workspace.panels.len(), self.workspace.active_panel);
            self.sync_panel_caches();
            self.clear_panel_interactive_state();
            self.context_menu = None;
        }

        // Track unread output / bell activity across all tabs & panels
        self.workspace.update_activity();
        self.workspace.clear_active_tab_activity();
        let active_panel_idx = self.workspace.active_panel;
        for (idx, panel) in self.workspace.panels.iter_mut().enumerate() {
            panel.has_activity =
                idx != active_panel_idx && panel.tabs.iter().any(|t| t.has_activity);
        }

        // Step touch OrbitInertia coasting & snap to 0° when settled (suppressed when reduced_motion is enabled)
        let mut inertia_active = false;
        if self.reduced_motion {
            if self.orbit_inertia.is_active() {
                self.orbit_inertia.stop();
                self.snap_orbit_to_nearest_panel();
            }
        } else if self.orbit_inertia.is_active() {
            let vel = self.orbit_inertia.step(dt);
            self.layout_engine.orbit_offset_rad += vel;
            if self.orbit_inertia.is_active() {
                inertia_active = true;
                self.layout_engine
                    .update_targets(self.workspace.panels.len(), self.workspace.active_panel);
            } else {
                self.snap_orbit_to_nearest_panel();
            }
        }

        // 1. Step 3D layout animation & front-snap active panel when not rotating
        let animating = self.layout_engine.step(dt);
        if !inertia_active && self.layout_engine.orbit_offset_rad.abs() < 0.001 {
            self.layout_engine
                .apply_front_snap(self.workspace.active_panel);
        }

        // 2. Periodically sync live CWD / Git branch & Omarchy accent color
        if now.duration_since(self.last_cwd_sync) >= Duration::from_millis(250) {
            self.last_cwd_sync = now;
            self.sync_live_cwds();
            self.accent_rgb = if self.active_theme.name == "omarchy-ice" {
                accent_rgb_f32()
            } else {
                rgb_u8_to_f32(self.active_theme.ui.glass_accent)
            };
        }

        self.sync_panel_caches();
        Some((animating, inertia_active))
    }

    pub(crate) fn create_new_panel_from_active_cwd(&mut self) {
        let cwd = self
            .workspace
            .panels
            .get(self.workspace.active_panel)
            .map(|p| p.root_dir.clone())
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/")));
        if let Err(e) = self.workspace.new_panel(cwd) {
            warn!("Failed to create panel: {}", e);
        } else {
            self.layout_engine
                .update_targets(self.workspace.panels.len(), self.workspace.active_panel);
            self.sync_panel_caches();
            self.clear_panel_interactive_state();
            self.show_toast(tr(self.lang, TextKey::HudNewPanel));
        }
    }

    pub(crate) fn create_new_tab_in_active_panel(&mut self) {
        if let Err(e) = self.workspace.new_tab_in_active_panel() {
            warn!("Failed to create tab: {}", e);
        } else {
            self.clear_panel_interactive_state();
            self.show_toast(tr(self.lang, TextKey::HudNewTab));
        }
    }

    pub(crate) fn close_active_tab_or_panel(&mut self, event_loop: &ActiveEventLoop) {
        let _ = self.workspace.close_active_tab_or_panel();
        if self.workspace.panels.is_empty() {
            info!("All panels closed, exiting PRISM Terminal");
            event_loop.exit();
            return;
        }
        self.layout_engine
            .update_targets(self.workspace.panels.len(), self.workspace.active_panel);
        self.sync_panel_caches();
        self.clear_panel_interactive_state();
        self.needs_redraw = true;
    }

    pub(crate) fn cycle_active_tab(&mut self, backwards: bool) {
        if let Some(panel) = self.workspace.panels.get(self.workspace.active_panel) {
            let count = panel.tabs.len();
            if count > 1 {
                let next = if backwards {
                    (panel.active_tab + count - 1) % count
                } else {
                    (panel.active_tab + 1) % count
                };
                let _ = self.workspace.select_tab(next);
                self.workspace.clear_active_tab_activity();
                self.clear_panel_interactive_state();
                self.needs_redraw = true;
            }
        }
    }

    pub(crate) fn cycle_language(&mut self) {
        self.lang = self.lang.next();
        self.save_config();
        let msg = format!(
            "{}{}",
            tr(self.lang, TextKey::ToastLanguagePrefix),
            self.lang.badge()
        );
        self.show_toast(msg);
    }

    pub(crate) fn cycle_theme(&mut self) {
        let themes_dir = default_themes_dir();
        self.cycle_theme_in_dir(themes_dir.as_deref());
    }

    pub(crate) fn cycle_theme_in_dir(&mut self, themes_dir: Option<&Path>) {
        let available = list_available_themes(themes_dir);
        let next_slug = if available.is_empty() {
            "omarchy-ice".to_string()
        } else {
            let next_idx = available
                .iter()
                .position(|slug| slug == &self.active_theme.name)
                .map(|idx| (idx + 1) % available.len())
                .unwrap_or(0);
            available[next_idx].clone()
        };

        let next_theme = resolve_theme(&next_slug, themes_dir);
        self.accent_rgb = if next_theme.name == "omarchy-ice" {
            accent_rgb_f32()
        } else {
            rgb_u8_to_f32(next_theme.ui.glass_accent)
        };
        self.workspace
            .set_glass_density(next_theme.glass.glass_density);
        self.window_opacity = next_theme.glass.window_opacity.clamp(0.35, 1.0);
        self.reduced_transparency = next_theme.glass.reduced_transparency;
        if next_theme.glass.reduced_motion {
            self.set_reduced_motion(true);
        }
        let toast_msg = format!("Theme: {}", next_theme.display_name);
        self.active_theme = next_theme;
        self.cached_snapshots.fill(None);
        self.save_config();
        self.show_toast(toast_msg);
        info!("Cycled active theme to {}", self.active_theme.name);
    }

    pub(crate) fn adjust_glass_density(&mut self, delta: f32) {
        self.workspace
            .set_glass_density(self.workspace.glass_density + delta);
        self.save_config();
        let pct = (self.workspace.glass_density * 100.0).round() as u32;
        let msg = format!("{}{}%", tr(self.lang, TextKey::ToastGlassPrefix), pct);
        self.show_toast(msg);
    }

    pub(crate) fn toggle_auto_panel_on_project_change(&mut self) {
        self.workspace.auto_panel_on_project_change = !self.workspace.auto_panel_on_project_change;
        self.save_config();
        let key = if self.workspace.auto_panel_on_project_change {
            TextKey::ToastAutoPanelOn
        } else {
            TextKey::ToastAutoPanelOff
        };
        self.show_toast(tr(self.lang, key));
    }

    pub(crate) fn adjust_font_size(&mut self, delta: f32) {
        let new_size = (self.font_size + delta).clamp(10.0, 28.0);
        if (new_size - self.font_size).abs() > 0.01 {
            self.font_size = new_size;
            self.save_config();
        }
        let msg = format!(
            "{}{:.1}px",
            tr(self.lang, TextKey::ToastFontPrefix),
            self.font_size
        );
        self.show_toast(msg);
    }

    pub(crate) fn reset_font_size(&mut self) {
        if (self.font_size - 15.0).abs() > 0.01 {
            self.font_size = 15.0;
            self.save_config();
        }
        let msg = format!(
            "{}{:.1}px",
            tr(self.lang, TextKey::ToastFontPrefix),
            self.font_size
        );
        self.show_toast(msg);
    }

    pub(crate) fn set_view_mode(&mut self, mode: ViewMode) {
        if self.view_mode != ViewMode::Focus && mode == ViewMode::Focus {
            self.layout_engine.last_3d_mode = self.view_mode;
        }
        self.view_mode = mode;
        self.layout_engine.view_mode = mode;
        self.layout_engine
            .update_targets(self.workspace.panels.len(), self.workspace.active_panel);
        self.save_config();
        self.needs_redraw = true;
        info!("Switched view mode to {:?}", mode);
    }

    pub(crate) fn toggle_focus_mode(&mut self) {
        let entering_focus = self.view_mode != ViewMode::Focus;
        if entering_focus {
            self.layout_engine.last_3d_mode = self.view_mode;
            self.view_mode = ViewMode::Focus;
        } else {
            self.view_mode = self.layout_engine.last_3d_mode;
        }
        self.layout_engine.view_mode = self.view_mode;
        self.layout_engine
            .update_targets(self.workspace.panels.len(), self.workspace.active_panel);
        self.save_config();
        let toast_key = if entering_focus {
            TextKey::ToastFocusOn
        } else {
            TextKey::ToastFocusOff
        };
        self.show_toast(tr(self.lang, toast_key));
        info!("Toggled Focus mode, now: {:?}", self.view_mode);
    }

    pub(crate) fn open_search(&mut self) {
        self.search_open = true;
        self.context_menu = None;
        self.recompute_search();
        self.needs_redraw = true;
    }

    pub(crate) fn close_search(&mut self) {
        self.search_open = false;
        self.search_matches.clear();
        self.search_active_idx = 0;
        self.needs_redraw = true;
    }

    pub(crate) fn recompute_search(&mut self) {
        if self.search_query.is_empty() {
            self.search_matches.clear();
            self.search_active_idx = 0;
            self.needs_redraw = true;
            return;
        }
        let matches = self
            .active_session()
            .map(|session| {
                let found = session.search_history(&self.search_query);
                if let Some(first) = found.first() {
                    session.scroll_to_grid_line(first.grid_line);
                }
                found
            })
            .unwrap_or_default();
        self.search_matches = matches;
        self.search_active_idx = 0;
        self.needs_redraw = true;
    }

    pub(crate) fn step_search_match(&mut self, backwards: bool) {
        let count = self.search_matches.len();
        if count == 0 {
            return;
        }
        if backwards {
            self.search_active_idx = (self.search_active_idx + count - 1) % count;
        } else {
            self.search_active_idx = (self.search_active_idx + 1) % count;
        }
        let target_line = self.search_matches[self.search_active_idx].grid_line;
        if let Some(session) = self.active_session() {
            session.scroll_to_grid_line(target_line);
        }
        self.needs_redraw = true;
    }

    pub(crate) fn ensure_active_snapshot_lines(&mut self) -> Option<Vec<Vec<TerminalCell>>> {
        let active_idx = self.workspace.active_panel;
        if let Some(Some(ref snap)) = self.cached_snapshots.get(active_idx) {
            return Some(snap.lines.clone());
        }
        let snap = self
            .active_session()
            .map(|s| s.snapshot_with_theme(&self.active_theme))?;
        let lines = snap.lines.clone();
        if active_idx < self.cached_snapshots.len() {
            self.cached_snapshots[active_idx] = Some(snap);
        }
        Some(lines)
    }

    pub(crate) fn handle_copy_to_clipboard(&mut self) {
        let Some(sel) = self.selection.clone() else {
            self.show_toast(tr(self.lang, TextKey::ToastNothingSelected));
            return;
        };

        let Some(lines) = self.ensure_active_snapshot_lines() else {
            self.show_toast(tr(self.lang, TextKey::ToastNothingSelected));
            return;
        };

        let text = extract_selected_text(&lines, &sel);
        if text.is_empty() {
            self.show_toast(tr(self.lang, TextKey::ToastNothingSelected));
            return;
        }

        if copy_text_to_clipboard(&text) {
            info!("Copied {} bytes to clipboard", text.len());
            self.show_toast(tr(self.lang, TextKey::ToastCopied));
        } else {
            self.show_toast(tr(self.lang, TextKey::ToastClipboardUnavailable));
        }
    }

    pub(crate) fn handle_paste_from_clipboard(&mut self, primary: bool) {
        match paste_text_from_clipboard(primary) {
            Ok(Some(text)) => {
                let bracketed = self
                    .active_session()
                    .is_some_and(|s| s.bracketed_paste_enabled());
                let formatted = TerminalSession::format_paste_bytes(&text, bracketed);
                self.write_to_active_pty(&formatted);
                self.show_toast(tr(self.lang, TextKey::ToastPasted));
            }
            Ok(None) => {}
            Err(()) => {
                self.show_toast(tr(self.lang, TextKey::ToastClipboardUnavailable));
            }
        }
    }

    pub(crate) fn handle_hud_action(&mut self, action: HudAction) {
        match action {
            HudAction::Orbit => self.set_view_mode(ViewMode::Orbit3D),
            HudAction::Flip => self.set_view_mode(ViewMode::Flip3D),
            HudAction::Grid => self.set_view_mode(ViewMode::Grid),
            HudAction::Focus => self.toggle_focus_mode(),
            HudAction::NewPanel => self.create_new_panel_from_active_cwd(),
            HudAction::NewTab => self.create_new_tab_in_active_panel(),
            HudAction::CycleLanguage => self.cycle_language(),
            HudAction::ToggleHelp => {
                self.show_help = !self.show_help;
                if self.show_help {
                    self.show_settings = false;
                    self.dragging_settings_slider = false;
                }
                self.needs_redraw = true;
            }
            HudAction::ToggleSettings => self.toggle_settings(),
        }
    }

    pub(crate) fn settings_panel_view(&self) -> SettingsPanelView<'_> {
        SettingsPanelView {
            theme: &self.active_theme,
            available_themes: &self.available_themes,
            font_family: self.font_family.as_deref(),
            font_size: self.font_size,
            line_height: self.line_height,
            glass_density: self.workspace.glass_density,
            window_opacity: self.window_opacity,
            reduced_motion: self.reduced_motion,
            reduced_transparency: self.reduced_transparency,
            lang: self.lang,
            cursor_pos: Some(self.cursor_pos),
        }
    }

    pub(crate) fn ensure_fonts_discovered(&mut self) {
        if !self.fonts_discovered {
            self.available_fonts = discover_monospace_fonts();
            self.fonts_discovered = true;
        }
    }

    pub(crate) fn refresh_available_themes(&mut self) {
        self.available_themes = list_available_themes(self.themes_dir.as_deref());
    }

    pub(crate) fn open_settings(&mut self) {
        self.refresh_available_themes();
        self.ensure_fonts_discovered();
        self.show_settings = true;
        self.show_help = false;
        self.context_menu = None;
        self.dragging_settings_slider = false;
        self.needs_redraw = true;
    }

    pub(crate) fn close_settings(&mut self) {
        self.show_settings = false;
        self.dragging_settings_slider = false;
        self.needs_redraw = true;
    }

    pub(crate) fn toggle_settings(&mut self) {
        if self.show_settings {
            self.close_settings();
        } else {
            self.open_settings();
        }
    }

    pub(crate) fn mark_pass1_dirty_and_sync_pty_grids(&mut self) {
        self.cached_snapshots.fill(None);
        if let Some(gpu) = self.gpu.as_mut() {
            for cache in gpu.panel_caches.values_mut() {
                cache.has_rendered = false;
            }
        }
        let (vw, vh) = self
            .gpu
            .as_ref()
            .map(|gpu| (gpu.config.width, gpu.config.height))
            .unwrap_or((PANEL_TEX_WIDTH, PANEL_TEX_HEIGHT));
        let active_panel_idx = self.workspace.active_panel;
        for (idx, panel) in self.workspace.panels.iter_mut().enumerate() {
            let is_active = idx == active_panel_idx;
            let (target_w, target_h) = if self.view_mode == ViewMode::Focus && is_active {
                (vw.clamp(640, 2560), vh.saturating_sub(44).clamp(400, 1440))
            } else {
                (PANEL_TEX_WIDTH, PANEL_TEX_HEIGHT)
            };
            let (cols, rows) = compute_terminal_grid_with_line_height(
                target_w,
                target_h,
                self.font_size,
                self.line_height,
            );
            panel.sync_pty_grid(cols, rows);
        }
        self.needs_redraw = true;
    }

    pub(crate) fn apply_resolved_theme(&mut self, next_theme: ThemeProfile) {
        self.accent_rgb = if next_theme.name == "omarchy-ice" {
            accent_rgb_f32()
        } else {
            rgb_u8_to_f32(next_theme.ui.glass_accent)
        };
        self.workspace
            .set_glass_density(next_theme.glass.glass_density);
        self.window_opacity = next_theme.glass.window_opacity.clamp(0.35, 1.0);
        self.reduced_transparency = next_theme.glass.reduced_transparency;
        self.set_reduced_motion(next_theme.glass.reduced_motion);
        self.active_theme = next_theme;
        self.cached_snapshots.fill(None);
        if let Some(gpu) = self.gpu.as_mut() {
            for cache in gpu.panel_caches.values_mut() {
                cache.has_rendered = false;
            }
        }
        self.needs_redraw = true;
    }

    pub(crate) fn apply_settings_action(&mut self, action: SettingsAction) {
        match action {
            SettingsAction::SelectTheme(name) => {
                let next_theme = resolve_theme(&name, self.themes_dir.as_deref());
                self.apply_resolved_theme(next_theme);
                self.save_config();
                let msg = format!(
                    "{}{}",
                    tr(self.lang, TextKey::ToastThemePrefix),
                    self.active_theme.display_name
                );
                self.show_toast(msg);
            }
            SettingsAction::PrevFontFamily | SettingsAction::NextFontFamily => {
                self.ensure_fonts_discovered();
                let options = font_family_options(&self.available_fonts);
                let current_idx = options
                    .iter()
                    .position(|opt| match (opt.as_deref(), self.font_family.as_deref()) {
                        (None, None) => true,
                        (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
                        _ => false,
                    })
                    .unwrap_or(0);
                let next_idx = if matches!(action, SettingsAction::PrevFontFamily) {
                    (current_idx + options.len() - 1) % options.len()
                } else {
                    (current_idx + 1) % options.len()
                };
                self.font_family = options[next_idx].clone();
                self.mark_pass1_dirty_and_sync_pty_grids();
                self.save_config();
            }
            SettingsAction::StepFontSize(delta) => {
                if delta.is_finite() {
                    self.font_size = (self.font_size + delta).clamp(10.0, 28.0);
                }
                self.mark_pass1_dirty_and_sync_pty_grids();
                self.save_config();
            }
            SettingsAction::StepLineHeight(delta) => {
                if delta.is_finite() {
                    let stepped = ((self.line_height + delta) * 100.0).round() / 100.0;
                    self.line_height = stepped.clamp(1.0, 2.2);
                }
                self.mark_pass1_dirty_and_sync_pty_grids();
                self.save_config();
            }
            SettingsAction::SetGlassDensity(v) => {
                if v.is_finite() {
                    self.workspace.set_glass_density(v.clamp(0.45, 0.98));
                    self.active_theme.glass.glass_density = self.workspace.glass_density;
                }
                self.save_config();
                self.needs_redraw = true;
            }
            SettingsAction::SetWindowOpacity(v) => {
                if v.is_finite() {
                    let clamped = v.clamp(0.35, 1.0);
                    self.window_opacity = clamped;
                    self.active_theme.glass.window_opacity = clamped;
                }
                self.save_config();
                self.needs_redraw = true;
            }
            SettingsAction::SetFresnel(v) => {
                if v.is_finite() {
                    self.active_theme.glass.fresnel_strength = v.clamp(0.0, 2.0);
                }
                self.save_config();
                self.needs_redraw = true;
            }
            SettingsAction::SetGlow(v) => {
                if v.is_finite() {
                    self.active_theme.glass.glow_intensity = v.clamp(0.0, 2.0);
                }
                self.save_config();
                self.needs_redraw = true;
            }
            SettingsAction::SetReflection(v) => {
                if v.is_finite() {
                    self.active_theme.glass.reflection_strength = v.clamp(0.0, 2.0);
                }
                self.save_config();
                self.needs_redraw = true;
            }
            SettingsAction::SetBorderBrightness(v) => {
                if v.is_finite() {
                    self.active_theme.glass.border_brightness = v.clamp(0.0, 2.0);
                }
                self.save_config();
                self.needs_redraw = true;
            }
            SettingsAction::ToggleReducedMotion => {
                let next = !self.reduced_motion;
                self.active_theme.glass.reduced_motion = next;
                self.set_reduced_motion(next);
                self.save_config();
                self.needs_redraw = true;
            }
            SettingsAction::ToggleReducedTransparency => {
                let next = !self.reduced_transparency;
                self.reduced_transparency = next;
                self.active_theme.glass.reduced_transparency = next;
                self.save_config();
                self.needs_redraw = true;
            }
            SettingsAction::SaveAsCustom => {
                let mut custom = self.active_theme.clone();
                if ThemeProfile::builtin(&self.active_theme.name).is_some() {
                    custom.base = Some(self.active_theme.name.clone());
                }
                custom.name = "custom".to_string();
                custom.display_name = "Custom".to_string();
                custom.glass.glass_density = self.workspace.glass_density;
                custom.glass.window_opacity = self.window_opacity;
                custom.glass.reduced_motion = self.reduced_motion;
                custom.glass.reduced_transparency = self.reduced_transparency;
                let custom = custom.clamped();

                if let Some(ref dir) = self.themes_dir {
                    if let Err(e) = save_theme_to_path(&dir.join("custom.toml"), &custom) {
                        warn!("Failed to save custom theme: {}", e);
                    }
                }
                self.apply_resolved_theme(custom);
                self.refresh_available_themes();
                self.save_config();
                self.show_toast(tr(self.lang, TextKey::ToastThemeSaved));
            }
            SettingsAction::ExportTheme => {
                let mut exported = self.active_theme.clone();
                exported.glass.glass_density = self.workspace.glass_density;
                exported.glass.window_opacity = self.window_opacity;
                exported.glass.reduced_motion = self.reduced_motion;
                exported.glass.reduced_transparency = self.reduced_transparency;
                let exported = exported.clamped();

                let slug = sanitize_theme_slug(&exported.name, "custom");
                if let Some(ref dir) = self.themes_dir {
                    let export_path = dir.join(format!("{}-export.toml", slug));
                    if let Err(e) = save_theme_to_path(&export_path, &exported) {
                        warn!("Failed to write exported theme {:?}: {}", export_path, e);
                    }
                }
                if self.clipboard_enabled {
                    if let Ok(toml_text) = toml::to_string_pretty(&exported) {
                        let _ = copy_text_to_clipboard(&toml_text);
                    }
                }
                self.show_toast(tr(self.lang, TextKey::ToastThemeExported));
            }
            SettingsAction::ImportTheme => {
                let clipboard_raw = if self.clipboard_enabled {
                    paste_text_from_clipboard(false).ok().flatten()
                } else {
                    None
                };
                self.import_theme_from_sources(clipboard_raw.as_deref());
            }
            SettingsAction::ResetPreset => {
                let reset_theme = ThemeProfile::builtin(&self.active_theme.name)
                    .or_else(|| {
                        self.active_theme
                            .base
                            .as_deref()
                            .and_then(ThemeProfile::builtin)
                    })
                    .unwrap_or_default();
                self.apply_resolved_theme(reset_theme);
                self.save_config();
                self.show_toast(tr(self.lang, TextKey::ToastPresetReset));
            }
            SettingsAction::Close => {
                self.close_settings();
            }
        }
    }

    pub(crate) fn import_theme_from_sources(&mut self, clipboard_toml: Option<&str>) {
        let parsed_from_clip = clipboard_toml.and_then(|raw| parse_imported_theme_toml(raw).ok());
        let resolved = match parsed_from_clip {
            Some(pair) => Some(pair),
            None => self
                .themes_dir
                .as_ref()
                .and_then(|dir| std::fs::read_to_string(dir.join("import.toml")).ok())
                .and_then(|raw| parse_imported_theme_toml(&raw).ok()),
        };

        let Some((profile, slug)) = resolved else {
            self.show_toast(tr(self.lang, TextKey::ToastThemeImportFailed));
            return;
        };

        if let Some(ref dir) = self.themes_dir {
            let target_path = dir.join(format!("{}.toml", slug));
            if let Err(e) = save_theme_to_path(&target_path, &profile) {
                warn!("Failed to save imported theme {:?}: {}", target_path, e);
                self.show_toast(tr(self.lang, TextKey::ToastThemeImportFailed));
                return;
            }
        }

        self.apply_resolved_theme(profile);
        self.refresh_available_themes();
        self.save_config();
        self.show_toast(tr(self.lang, TextKey::ToastThemeImported));
    }

    pub(crate) fn handle_context_menu_action(
        &mut self,
        action: ContextMenuAction,
        event_loop: &ActiveEventLoop,
    ) {
        match action {
            ContextMenuAction::Copy => self.handle_copy_to_clipboard(),
            ContextMenuAction::Paste => self.handle_paste_from_clipboard(false),
            ContextMenuAction::Search => self.open_search(),
            ContextMenuAction::NewTab => self.create_new_tab_in_active_panel(),
            ContextMenuAction::NewPanel => self.create_new_panel_from_active_cwd(),
            ContextMenuAction::ToggleFocus => self.toggle_focus_mode(),
            ContextMenuAction::CloseTab => self.close_active_tab_or_panel(event_loop),
        }
    }

    pub(crate) fn snap_orbit_to_nearest_panel(&mut self) {
        let count = self.workspace.panels.len();
        if count == 0 {
            self.layout_engine.orbit_offset_rad = 0.0;
            return;
        }
        let active = self.workspace.active_panel;
        let mut best_idx = active;
        let mut best_cos = f32::NEG_INFINITY;
        for i in 0..count {
            let rel = (i as isize - active as isize).rem_euclid(count as isize) as f32;
            let angle =
                rel * std::f32::consts::TAU / count as f32 + self.layout_engine.orbit_offset_rad;
            let frontness = angle.cos();
            if frontness > best_cos {
                best_cos = frontness;
                best_idx = i;
            }
        }
        self.layout_engine.orbit_offset_rad = 0.0;
        if best_idx != active && self.workspace.select_panel(best_idx).is_ok() {
            self.workspace.clear_active_tab_activity();
            self.clear_panel_interactive_state();
        }
        self.layout_engine
            .update_targets(self.workspace.panels.len(), self.workspace.active_panel);
    }
    pub(crate) fn visible_search_highlights_for_panel(
        search_open: bool,
        search_matches: &[prism_term::SearchMatch],
        search_active_idx: usize,
        is_active: bool,
        rows: u16,
        display_offset: usize,
    ) -> Vec<(usize, usize, usize, bool)> {
        let mut visible = Vec::new();
        if is_active && search_open && !search_matches.is_empty() {
            let max_vis = rows as i32;
            for (m_idx, m) in search_matches.iter().enumerate() {
                let vis_row = m.grid_line + display_offset as i32;
                if vis_row >= 0 && vis_row < max_vis {
                    visible.push((
                        vis_row as usize,
                        m.start_col,
                        m.end_col,
                        m_idx == search_active_idx,
                    ));
                }
            }
        }
        visible
    }
}

pub(crate) fn sanitize_theme_slug(raw: &str, fallback: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_dash = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if (ch == '-' || ch.is_whitespace()) && !out.is_empty() && !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() || out == "." || out == ".." {
        fallback.to_string()
    } else {
        out
    }
}

fn parse_imported_theme_toml(raw: &str) -> Result<(ThemeProfile, String), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Empty theme TOML".to_string());
    }
    let table: toml::Table =
        toml::from_str(trimmed).map_err(|e| format!("Invalid theme TOML: {}", e))?;
    let has_theme_key = [
        "name",
        "display_name",
        "base",
        "mode",
        "ui",
        "ansi",
        "glass",
    ]
    .iter()
    .any(|k| table.contains_key(*k));
    if !has_theme_key {
        return Err("TOML document contains no PRISM theme keys".to_string());
    }
    let has_explicit_name = table
        .get("name")
        .and_then(|v| v.as_str())
        .is_some_and(|s| !s.trim().is_empty());
    let has_explicit_display = table
        .get("display_name")
        .and_then(|v| v.as_str())
        .is_some_and(|s| !s.trim().is_empty());

    let mut profile = parse_theme_toml(trimmed)?;
    let slug = if has_explicit_name {
        sanitize_theme_slug(&profile.name, "imported")
    } else {
        if !has_explicit_display {
            profile.display_name = "Imported".to_string();
        }
        "imported".to_string()
    };
    profile.name = slug.clone();
    Ok((profile, slug))
}

pub(crate) fn empty_snapshot(cwd: PathBuf, git_branch: Option<String>) -> TerminalSnapshot {
    TerminalSnapshot {
        lines: Vec::new(),
        cursor: (0, 0),
        cursor_visible: false,
        title: String::new(),
        cwd,
        git_branch,
        mouse_tracking: false,
        generation: 0,
        display_offset: 0,
        history_size: 0,
        bell_count: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_glass_density_clamping() {
        let mut app = PrismTerminalApp::new();
        app.workspace.set_glass_density(0.5);
        assert_eq!(app.workspace.glass_density, 0.5);

        app.workspace.set_glass_density(2.0);
        assert_eq!(app.workspace.glass_density, 0.98);

        app.workspace.set_glass_density(0.3);
        assert_eq!(app.workspace.glass_density, 0.45);
    }

    #[test]
    fn test_focus_mode_toggle_restores_last_3d_mode() {
        let mut app = PrismTerminalApp::new();
        app.set_view_mode(ViewMode::Flip3D);
        assert_eq!(app.view_mode, ViewMode::Flip3D);

        app.toggle_focus_mode();
        assert_eq!(app.view_mode, ViewMode::Focus);

        app.toggle_focus_mode();
        assert_eq!(app.view_mode, ViewMode::Flip3D);
    }

    #[test]
    fn test_font_zoom_and_reset() {
        let mut app = PrismTerminalApp::new();
        assert_eq!(app.font_size, 15.0);

        app.adjust_font_size(20.0);
        assert_eq!(app.font_size, 28.0);

        app.adjust_font_size(-30.0);
        assert_eq!(app.font_size, 10.0);

        app.reset_font_size();
        assert_eq!(app.font_size, 15.0);
    }

    #[test]
    fn test_search_open_close_and_toast_expiry() {
        let mut app = PrismTerminalApp::new();
        app.search_query = "prism".to_string();
        app.open_search();
        assert!(app.search_open);

        app.close_search();
        assert!(!app.search_open);
        assert!(app.search_matches.is_empty());

        app.show_toast("Hello");
        let now = Instant::now();
        assert_eq!(app.current_toast(now).as_deref(), Some("Hello"));
        assert!(app.current_toast(now + Duration::from_secs(3)).is_none());
    }

    #[test]
    fn test_save_config_persists_active_theme_and_preserves_fields() {
        let dir =
            std::env::temp_dir().join(format!("prism-term-save-cfg-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");

        let initial = PrismConfig {
            active_theme: "obsidian-smoke".to_string(),
            font_family: Some("JetBrainsMono Nerd Font".to_string()),
            line_height: 1.45,
            window_opacity: 0.88,
            reduced_motion: true,
            reduced_transparency: true,
            ..PrismConfig::default()
        };
        PrismConfig::save_to_path(&path, &initial).unwrap();

        let cli = prism_term::CliArgs {
            theme: Some("amber-hud".to_string()),
            ..prism_term::CliArgs::default()
        };
        let app = PrismTerminalApp::from_cli_and_config(cli, initial, Some(path.clone()));
        app.save_config();

        let reloaded = PrismConfig::load_from_path(&path);
        assert_eq!(reloaded.active_theme, "amber-hud");
        assert_eq!(
            reloaded.font_family.as_deref(),
            Some("JetBrainsMono Nerd Font")
        );
        assert!((reloaded.line_height - 1.45).abs() < 0.001);
        assert!((reloaded.window_opacity - 0.88).abs() < 0.001);
        assert!(reloaded.reduced_motion);
        assert!(reloaded.reduced_transparency);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_cycle_theme_switches_presets_updates_glass_and_persists_config() {
        let dir = std::env::temp_dir().join(format!(
            "prism-term-cycle-theme-test-{}",
            std::process::id()
        ));
        let themes_dir = dir.join("themes");
        std::fs::create_dir_all(&themes_dir).unwrap();
        let cfg_path = dir.join("config.toml");

        std::fs::write(
            themes_dir.join("solar-glass.toml"),
            r##"
name = "solar-glass"
display_name = "Solar Glass"
base = "amber-hud"
[ui]
glass_accent = "#ffaa00"
[glass]
glass_density = 0.84
window_opacity = 0.89
reduced_motion = true
reduced_transparency = false
"##,
        )
        .unwrap();

        let mut app = PrismTerminalApp::from_cli_and_config(
            prism_term::CliArgs::default(),
            PrismConfig::default(),
            Some(cfg_path.clone()),
        );
        assert_eq!(app.active_theme.name, "omarchy-ice");

        // 1. omarchy-ice -> obsidian-smoke
        app.cycle_theme_in_dir(Some(&themes_dir));
        assert_eq!(app.active_theme.name, "obsidian-smoke");
        assert!((app.workspace.glass_density - 0.86).abs() < 1e-5);
        assert!((app.window_opacity - 0.96).abs() < 1e-5);
        assert!(!app.reduced_transparency);
        assert_eq!(
            app.accent_rgb,
            rgb_u8_to_f32(app.active_theme.ui.glass_accent)
        );
        assert_eq!(
            app.current_toast(Instant::now()).as_deref(),
            Some("Theme: Obsidian Smoke")
        );

        // 2. obsidian-smoke -> amber-hud
        app.cycle_theme_in_dir(Some(&themes_dir));
        assert_eq!(app.active_theme.name, "amber-hud");
        assert!((app.workspace.glass_density - 0.80).abs() < 1e-5);
        assert!((app.window_opacity - 0.95).abs() < 1e-5);
        assert!(!app.reduced_transparency);
        assert_eq!(
            app.current_toast(Instant::now()).as_deref(),
            Some("Theme: Amber HUD")
        );

        // 3. amber-hud -> high-contrast
        app.cycle_theme_in_dir(Some(&themes_dir));
        assert_eq!(app.active_theme.name, "high-contrast");
        assert!((app.workspace.glass_density - 0.96).abs() < 1e-5);
        assert!((app.window_opacity - 1.0).abs() < 1e-5);
        assert!(app.reduced_transparency);
        assert_eq!(
            app.current_toast(Instant::now()).as_deref(),
            Some("Theme: High Contrast")
        );
        let saved_hc = PrismConfig::load_from_path(&cfg_path);
        assert_eq!(saved_hc.active_theme, "high-contrast");
        assert!(saved_hc.reduced_transparency);
        assert!((saved_hc.glass_density - 0.96).abs() < 1e-5);

        // 4. high-contrast -> custom solar-glass
        app.cycle_theme_in_dir(Some(&themes_dir));
        assert_eq!(app.active_theme.name, "solar-glass");
        assert!((app.workspace.glass_density - 0.84).abs() < 1e-5);
        assert!((app.window_opacity - 0.89).abs() < 1e-5);
        assert!(!app.reduced_transparency);
        assert!(app.reduced_motion);
        assert!(app.layout_engine.reduced_motion());
        assert_eq!(
            app.current_toast(Instant::now()).as_deref(),
            Some("Theme: Solar Glass")
        );

        // 5. solar-glass -> wraps cleanly back to omarchy-ice
        app.cycle_theme_in_dir(Some(&themes_dir));
        assert_eq!(app.active_theme.name, "omarchy-ice");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_reduced_motion_syncs_layout_and_stops_orbit_inertia() {
        let mut app = PrismTerminalApp::new();
        assert!(!app.reduced_motion);
        assert!(!app.layout_engine.reduced_motion());

        app.orbit_inertia.kick(0.22);
        assert!(app.orbit_inertia.is_active());
        app.layout_engine.orbit_offset_rad = 0.35;

        app.set_reduced_motion(true);
        assert!(app.reduced_motion);
        assert!(app.layout_engine.reduced_motion());
        assert!(
            !app.orbit_inertia.is_active(),
            "Enabling reduced_motion must immediately stop OrbitInertia coasting"
        );
        assert!(
            app.layout_engine.orbit_offset_rad.abs() < 1e-6,
            "Enabling reduced_motion must snap the orbit layout immediately"
        );

        // The very next layout step must not animate: transforms equal their targets.
        let still_animating = app.layout_engine.step(0.016);
        assert!(
            !still_animating,
            "reduced_motion layout must not report animation frames"
        );
        for (i, transform) in app.layout_engine.transforms.iter().enumerate() {
            let target = app.layout_engine.animation_states[i].target;
            assert!(
                (transform.position - target).length() < 1e-6,
                "Panel {} must snap to its layout target immediately",
                i
            );
        }
    }

    #[test]
    fn test_apply_settings_action_select_theme_typography_sliders_and_toggles() {
        let tmp = tempfile::TempDir::new().unwrap();
        let themes_dir = tmp.path().join("themes");
        std::fs::create_dir_all(&themes_dir).unwrap();
        let cfg_path = tmp.path().join("config.toml");

        let mut app = PrismTerminalApp::new();
        app.themes_dir = Some(themes_dir);
        app.config_path = Some(cfg_path.clone());
        app.available_fonts = vec!["JetBrains Mono".to_string(), "Fira Code".to_string()];
        app.fonts_discovered = true;

        // 1. SelectTheme("obsidian-smoke") & SelectTheme("high-contrast")
        app.apply_settings_action(SettingsAction::SelectTheme("obsidian-smoke".to_string()));
        assert_eq!(app.active_theme.name, "obsidian-smoke");
        assert!((app.workspace.glass_density - 0.86).abs() < 1e-5);
        assert!((app.window_opacity - 0.96).abs() < 1e-5);
        assert!(!app.reduced_transparency);
        assert_eq!(
            app.accent_rgb,
            rgb_u8_to_f32(app.active_theme.ui.glass_accent)
        );
        assert_eq!(
            PrismConfig::load_from_path(&cfg_path).active_theme,
            "obsidian-smoke"
        );

        app.apply_settings_action(SettingsAction::SelectTheme("high-contrast".to_string()));
        assert_eq!(app.active_theme.name, "high-contrast");
        assert!(app.reduced_transparency);

        // 2. ToggleReducedTransparency
        app.apply_settings_action(SettingsAction::ToggleReducedTransparency);
        assert!(!app.reduced_transparency);
        assert!(!app.active_theme.glass.reduced_transparency);
        assert!(!PrismConfig::load_from_path(&cfg_path).reduced_transparency);

        // 3. StepLineHeight & clamping
        app.line_height = 1.33;
        app.apply_settings_action(SettingsAction::StepLineHeight(0.05));
        assert!((app.line_height - 1.38).abs() < 1e-5);
        assert!((PrismConfig::load_from_path(&cfg_path).line_height - 1.38).abs() < 1e-5);

        app.apply_settings_action(SettingsAction::StepLineHeight(5.0));
        assert!((app.line_height - 2.2).abs() < 1e-5);
        app.apply_settings_action(SettingsAction::StepLineHeight(-5.0));
        assert!((app.line_height - 1.0).abs() < 1e-5);

        // 4. Font family cycling (None -> JetBrains Mono -> Fira Code -> None)
        assert_eq!(app.font_family, None);
        app.apply_settings_action(SettingsAction::NextFontFamily);
        assert_eq!(app.font_family.as_deref(), Some("JetBrains Mono"));
        assert_eq!(
            PrismConfig::load_from_path(&cfg_path)
                .font_family
                .as_deref(),
            Some("JetBrains Mono")
        );
        app.apply_settings_action(SettingsAction::PrevFontFamily);
        assert_eq!(app.font_family, None);

        // 5. SetFresnel & clamping
        app.apply_settings_action(SettingsAction::SetFresnel(1.65));
        assert!((app.active_theme.glass.fresnel_strength - 1.65).abs() < 1e-5);
        app.apply_settings_action(SettingsAction::SetFresnel(9.0));
        assert!((app.active_theme.glass.fresnel_strength - 2.0).abs() < 1e-5);
        app.apply_settings_action(SettingsAction::SetFresnel(-2.0));
        assert!((app.active_theme.glass.fresnel_strength - 0.0).abs() < 1e-5);

        // 6. ToggleReducedMotion stops inertia immediately
        app.orbit_inertia.kick(0.20);
        assert!(app.orbit_inertia.is_active());
        app.apply_settings_action(SettingsAction::ToggleReducedMotion);
        assert!(app.reduced_motion);
        assert!(app.active_theme.glass.reduced_motion);
        assert!(!app.orbit_inertia.is_active());
    }

    #[test]
    fn test_apply_settings_action_save_custom_export_import_and_reset_roundtrip() {
        let tmp = tempfile::TempDir::new().unwrap();
        let themes_dir = tmp.path().join("themes");
        std::fs::create_dir_all(&themes_dir).unwrap();
        let cfg_path = tmp.path().join("config.toml");

        let mut app = PrismTerminalApp::new();
        app.themes_dir = Some(themes_dir.clone());
        app.config_path = Some(cfg_path.clone());
        app.lang = prism_term::Lang::Pl;

        // Start from amber-hud, customize Fresnel, Glow, Window Opacity, and Reduced Transparency
        app.apply_settings_action(SettingsAction::SelectTheme("amber-hud".to_string()));
        app.apply_settings_action(SettingsAction::SetFresnel(1.75));
        app.apply_settings_action(SettingsAction::SetGlow(1.40));
        app.apply_settings_action(SettingsAction::SetWindowOpacity(0.84));
        app.apply_settings_action(SettingsAction::ToggleReducedTransparency);

        // SaveAsCustom -> ~/.config/prism-term/themes/custom.toml
        app.apply_settings_action(SettingsAction::SaveAsCustom);
        let custom_path = themes_dir.join("custom.toml");
        assert!(custom_path.is_file());
        assert_eq!(app.active_theme.name, "custom");
        assert_eq!(app.active_theme.display_name, "Custom");
        assert_eq!(app.active_theme.base.as_deref(), Some("amber-hud"));
        assert!(app.available_themes.contains(&"custom".to_string()));
        assert_eq!(
            PrismConfig::load_from_path(&cfg_path).active_theme,
            "custom"
        );
        assert_eq!(
            app.current_toast(Instant::now()).as_deref(),
            Some(tr(prism_term::Lang::Pl, TextKey::ToastThemeSaved))
        );

        // ExportTheme -> custom-export.toml
        app.apply_settings_action(SettingsAction::ExportTheme);
        let export_path = themes_dir.join("custom-export.toml");
        assert!(export_path.is_file());
        assert_eq!(
            app.current_toast(Instant::now()).as_deref(),
            Some(tr(prism_term::Lang::Pl, TextKey::ToastThemeExported))
        );

        // Prepare import.toml from exported TOML with an unsanitized name
        let exported_toml = std::fs::read_to_string(&export_path).unwrap();
        let import_toml = exported_toml
            .replace("name = \"custom\"", "name = \"Aurora Smoke!\"")
            .replace(
                "display_name = \"Custom\"",
                "display_name = \"Aurora Smoke\"",
            );
        std::fs::write(themes_dir.join("import.toml"), import_toml).unwrap();

        // Switch away to omarchy-ice, then ImportTheme -> aurora-smoke.toml
        app.apply_settings_action(SettingsAction::SelectTheme("omarchy-ice".to_string()));
        assert_eq!(app.active_theme.name, "omarchy-ice");

        app.apply_settings_action(SettingsAction::ImportTheme);
        assert!(themes_dir.join("aurora-smoke.toml").is_file());
        assert_eq!(app.active_theme.name, "aurora-smoke");
        assert_eq!(app.active_theme.display_name, "Aurora Smoke");
        assert!((app.active_theme.glass.fresnel_strength - 1.75).abs() < 1e-5);
        assert!((app.active_theme.glass.glow_intensity - 1.40).abs() < 1e-5);
        assert!((app.window_opacity - 0.84).abs() < 1e-5);
        assert!(app.reduced_transparency);
        assert!(app.available_themes.contains(&"aurora-smoke".to_string()));
        assert_eq!(
            PrismConfig::load_from_path(&cfg_path).active_theme,
            "aurora-smoke"
        );
        assert_eq!(
            app.current_toast(Instant::now()).as_deref(),
            Some(tr(prism_term::Lang::Pl, TextKey::ToastThemeImported))
        );

        // ResetPreset on custom theme with base="amber-hud" restores built-in amber-hud defaults
        app.apply_settings_action(SettingsAction::ResetPreset);
        assert_eq!(app.active_theme.name, "amber-hud");
        assert!((app.active_theme.glass.fresnel_strength - 1.05).abs() < 1e-5);
        assert!(!app.reduced_transparency);
        assert_eq!(
            app.current_toast(Instant::now()).as_deref(),
            Some(tr(prism_term::Lang::Pl, TextKey::ToastPresetReset))
        );

        // Invalid / corrupt import.toml shows ToastThemeImportFailed cleanly and never panics
        std::fs::write(themes_dir.join("import.toml"), "not valid [[[ toml").unwrap();
        app.apply_settings_action(SettingsAction::ImportTheme);
        assert_eq!(app.active_theme.name, "amber-hud");
        assert_eq!(
            app.current_toast(Instant::now()).as_deref(),
            Some(tr(prism_term::Lang::Pl, TextKey::ToastThemeImportFailed))
        );
    }
}
