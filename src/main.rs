//! PRISM Terminal v0.3: Real 2-Pass wgpu Vulkan + glyphon 0.5 + winit 0.30 Desktop Application
//! Renders live 3D beveled glass terminal panels with real PTY scrollback & search,
//! full i18n (EN/PL/DE/ES/FR), config persistence, text selection, URL opening,
//! glass context menu, drag-and-drop, and multi-touch gestures.

use log::{error, info, warn};
use prism_term::panel_pass::{PANEL_TEX_HEIGHT, PANEL_TEX_WIDTH, TAB_BAR_HEIGHT};
use prism_term::scene_pass::{HUD_BAR_HEIGHT, HUD_BOTTOM_MARGIN};
use prism_term::{
    accent_rgb_f32, compute_terminal_grid, detect_system_language, extract_selected_text,
    parse_cli_args, pick_context_menu_index, pick_context_menu_item, pick_tab_index_for_size,
    select_line_at, select_word_at, shell_quote_path, tr, url_at_cell, uv_to_cell, CliArgs,
    ContextMenuAction, ContextMenuView, HudAction, HudInfo, Lang, LayoutEngine, OrbitInertia,
    PanelDrawItem, PanelHeaderInfo, PanelOverlay, PanelRenderCache, PanelRenderer, PrismConfig,
    ScenePass, SearchBarView, SearchMatch, TerminalSession, TerminalSnapshot, TextKey,
    TextSelection, TouchGesture, TouchManager, ViewMode, Workspace,
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::event::{
    ElementState, KeyEvent, MouseButton, MouseScrollDelta, Touch, TouchPhase, WindowEvent,
};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, KeyCode, NamedKey, PhysicalKey};
use winit::window::{Window, WindowAttributes};

#[cfg(target_os = "linux")]
use winit::platform::wayland::WindowAttributesExtWayland;

struct GpuState {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    panel_renderer: PanelRenderer,
    scene_pass: ScenePass,
    panel_caches: HashMap<u64, PanelRenderCache>,
}

struct PrismTerminalApp {
    window: Option<Arc<Window>>,
    gpu: Option<GpuState>,
    workspace: Workspace,
    layout_engine: LayoutEngine,
    cached_snapshots: Vec<Option<TerminalSnapshot>>,
    cached_panel_ids: Vec<u64>,
    accent_rgb: [f32; 3],
    start_time: Instant,
    last_frame: Instant,
    last_cwd_sync: Instant,
    frame_count: u64,
    view_mode: ViewMode,
    lang: Lang,
    startup_panels: usize,
    startup_cwd: Option<PathBuf>,
    config_path: Option<PathBuf>,
    cursor_pos: (f32, f32),
    rmb_pressed: bool,
    rmb_press_pos: Option<(f32, f32)>,
    mouse_tracking: bool,
    mods: winit::keyboard::ModifiersState,
    needs_redraw: bool,
    font_size: f32,
    show_help: bool,
    last_lmb_click: Option<(f32, f32, Instant)>,
    lmb_click_count: u8,
    lmb_dragging_selection: bool,
    selection: Option<TextSelection>,
    hovered_url: Option<(usize, usize, usize)>,
    context_menu: Option<ContextMenuView>,
    search_open: bool,
    search_query: String,
    search_matches: Vec<SearchMatch>,
    search_active_idx: usize,
    touch_manager: TouchManager,
    orbit_inertia: OrbitInertia,
    last_touch_swipe_dx: f32,
    flip_swipe_accum: f32,
    toast: Option<(String, Instant)>,
}

impl PrismTerminalApp {
    #[cfg(test)]
    fn new() -> Self {
        Self::from_cli_and_config(CliArgs::default(), PrismConfig::default(), None)
    }

    fn from_cli_and_config(cli: CliArgs, cfg: PrismConfig, config_path: Option<PathBuf>) -> Self {
        let now = Instant::now();
        let lang = detect_system_language(cli.lang.as_deref(), cfg.language);
        let mut workspace = Workspace::new();
        workspace.set_glass_density(cfg.glass_density);
        workspace.auto_panel_on_project_change = cfg.auto_panel_on_project_change;

        let view_mode = cfg.default_view;
        let startup_panels = if cli.single {
            1
        } else {
            cfg.startup_panels.clamp(1, 16)
        };
        let font_size = cfg.font_size.clamp(10.0, 28.0);

        PrismTerminalApp {
            window: None,
            gpu: None,
            workspace,
            layout_engine: LayoutEngine::new(0, view_mode),
            cached_snapshots: Vec::new(),
            cached_panel_ids: Vec::new(),
            accent_rgb: accent_rgb_f32(),
            start_time: now,
            last_frame: now,
            last_cwd_sync: now,
            frame_count: 0,
            view_mode,
            lang,
            startup_panels,
            startup_cwd: cli.cwd,
            config_path,
            cursor_pos: (0.0, 0.0),
            rmb_pressed: false,
            rmb_press_pos: None,
            mouse_tracking: false,
            mods: winit::keyboard::ModifiersState::default(),
            needs_redraw: true,
            font_size,
            show_help: false,
            last_lmb_click: None,
            lmb_click_count: 0,
            lmb_dragging_selection: false,
            selection: None,
            hovered_url: None,
            context_menu: None,
            search_open: false,
            search_query: String::new(),
            search_matches: Vec::new(),
            search_active_idx: 0,
            touch_manager: TouchManager::new(),
            orbit_inertia: OrbitInertia::new(),
            last_touch_swipe_dx: 0.0,
            flip_swipe_accum: 0.0,
            toast: None,
        }
    }

    fn save_config(&self) {
        let Some(ref path) = self.config_path else {
            return;
        };
        let cfg = PrismConfig {
            language: Some(self.lang),
            font_size: self.font_size,
            glass_density: self.workspace.glass_density,
            default_view: self.view_mode,
            startup_panels: self.startup_panels,
            auto_panel_on_project_change: self.workspace.auto_panel_on_project_change,
        };
        if let Err(e) = PrismConfig::save_to_path(path, &cfg) {
            warn!("Failed to save config to {:?}: {}", path, e);
        }
    }

    fn show_toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now() + Duration::from_secs(2)));
        self.needs_redraw = true;
    }

    fn current_toast(&mut self, now: Instant) -> Option<String> {
        if let Some((ref msg, deadline)) = self.toast {
            if now < deadline {
                return Some(msg.clone());
            }
            self.toast = None;
        }
        None
    }

    fn active_session(&self) -> Option<&TerminalSession> {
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

    fn clear_panel_interactive_state(&mut self) {
        self.selection = None;
        self.hovered_url = None;
        self.lmb_dragging_selection = false;
        self.search_matches.clear();
        self.search_active_idx = 0;
        if self.search_open {
            self.recompute_search();
        }
    }

    fn create_new_panel_from_active_cwd(&mut self) {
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

    fn create_new_tab_in_active_panel(&mut self) {
        if let Err(e) = self.workspace.new_tab_in_active_panel() {
            warn!("Failed to create tab: {}", e);
        } else {
            self.clear_panel_interactive_state();
            self.show_toast(tr(self.lang, TextKey::HudNewTab));
        }
    }

    fn close_active_tab_or_panel(&mut self, event_loop: &ActiveEventLoop) {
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

    fn cycle_language(&mut self) {
        self.lang = self.lang.next();
        self.save_config();
        let msg = format!(
            "{}{}",
            tr(self.lang, TextKey::ToastLanguagePrefix),
            self.lang.badge()
        );
        self.show_toast(msg);
    }

    fn init_gpu(&mut self, window: Arc<Window>) -> Result<(), String> {
        let size = window.inner_size();
        let width = size.width.max(1);
        let height = size.height.max(1);

        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN | wgpu::Backends::GL,
            ..Default::default()
        });

        let surface = instance
            .create_surface(Arc::clone(&window))
            .map_err(|e| format!("Failed to create wgpu surface: {}", e))?;

        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
        }))
        .ok_or_else(|| "Failed to find a compatible Vulkan/GPU adapter".to_string())?;

        info!("PRISM GPU adapter: {:?}", adapter.get_info());

        let (device, queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("prism_wgpu_device"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::default(),
            },
            None,
        ))
        .map_err(|e| format!("Failed to create wgpu device: {}", e))?;

        let caps = surface.get_capabilities(&adapter);
        let format = if caps.formats.contains(&wgpu::TextureFormat::Bgra8UnormSrgb) {
            wgpu::TextureFormat::Bgra8UnormSrgb
        } else {
            caps.formats
                .iter()
                .copied()
                .find(|f| f.is_srgb())
                .or_else(|| caps.formats.first().copied())
                .ok_or_else(|| "Surface reported no supported texture formats".to_string())?
        };

        let alpha_mode = if caps
            .alpha_modes
            .contains(&wgpu::CompositeAlphaMode::PreMultiplied)
        {
            wgpu::CompositeAlphaMode::PreMultiplied
        } else if caps
            .alpha_modes
            .contains(&wgpu::CompositeAlphaMode::PostMultiplied)
        {
            wgpu::CompositeAlphaMode::PostMultiplied
        } else if caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::Auto) {
            wgpu::CompositeAlphaMode::Auto
        } else {
            caps.alpha_modes
                .first()
                .copied()
                .unwrap_or(wgpu::CompositeAlphaMode::Auto)
        };

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width,
            height,
            present_mode: wgpu::PresentMode::Fifo,
            alpha_mode,
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&device, &config);

        info!(
            "PRISM surface configured: {}x{}, format={:?}, alpha={:?}",
            width, height, format, alpha_mode
        );

        let panel_renderer = PanelRenderer::new(&device, &queue);
        let scene_pass = ScenePass::new(
            &device,
            &queue,
            format,
            panel_renderer.panel_bind_group_layout(),
            width,
            height,
        )?;

        self.layout_engine.set_viewport_size(width, height);
        self.window = Some(window);
        self.gpu = Some(GpuState {
            surface,
            device,
            queue,
            config,
            panel_renderer,
            scene_pass,
            panel_caches: HashMap::new(),
        });

        Ok(())
    }

    fn setup_initial_panels(&mut self) {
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
        if let Some(gpu) = self.gpu.as_ref() {
            self.layout_engine
                .set_viewport_size(gpu.config.width, gpu.config.height);
        }
        self.layout_engine
            .update_targets(self.workspace.panels.len(), self.workspace.active_panel);
        self.sync_panel_caches();
    }

    fn sync_panel_caches(&mut self) {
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

    fn sync_live_cwds(&mut self) {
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

    fn any_panel_pty_dirty(&self) -> bool {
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

    fn write_to_active_pty(&self, bytes: &[u8]) {
        if let Some(session) = self.active_session() {
            let _ = session.write_bytes(bytes);
        }
    }

    fn open_search(&mut self) {
        self.search_open = true;
        self.context_menu = None;
        self.recompute_search();
        self.needs_redraw = true;
    }

    fn close_search(&mut self) {
        self.search_open = false;
        self.search_matches.clear();
        self.search_active_idx = 0;
        self.needs_redraw = true;
    }

    fn recompute_search(&mut self) {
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

    fn step_search_match(&mut self, backwards: bool) {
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

    fn on_keyboard_event(&mut self, event: &KeyEvent, event_loop: &ActiveEventLoop) {
        if event.state != ElementState::Pressed {
            return;
        }

        let ctrl = self.mods.control_key();
        let shift = self.mods.shift_key();
        let alt = self.mods.alt_key();

        // Intercept keyboard input while glass search bar is open
        if self.search_open {
            match event.physical_key {
                PhysicalKey::Code(KeyCode::Escape) => {
                    self.close_search();
                    return;
                }
                PhysicalKey::Code(KeyCode::Enter) | PhysicalKey::Code(KeyCode::NumpadEnter) => {
                    self.step_search_match(shift);
                    return;
                }
                PhysicalKey::Code(KeyCode::Backspace) => {
                    self.search_query.pop();
                    self.recompute_search();
                    return;
                }
                PhysicalKey::Code(KeyCode::KeyF) if ctrl && shift => {
                    self.close_search();
                    return;
                }
                _ => {
                    if !ctrl && !alt {
                        if let Some(ref text) = event.text {
                            let filtered: String =
                                text.chars().filter(|c| !c.is_control()).collect();
                            if !filtered.is_empty() {
                                self.search_query.push_str(&filtered);
                                self.recompute_search();
                            }
                        }
                    }
                    return;
                }
            }
        }

        // Close context menu on Escape or any shortcut
        if self.context_menu.is_some()
            && matches!(event.physical_key, PhysicalKey::Code(KeyCode::Escape))
        {
            self.context_menu = None;
            self.needs_redraw = true;
            return;
        }

        match event.physical_key {
            PhysicalKey::Code(KeyCode::F1) => {
                self.set_view_mode(ViewMode::Orbit3D);
                return;
            }
            PhysicalKey::Code(KeyCode::F2) => {
                self.set_view_mode(ViewMode::Flip3D);
                return;
            }
            PhysicalKey::Code(KeyCode::F3) => {
                self.set_view_mode(ViewMode::Grid);
                return;
            }
            PhysicalKey::Code(KeyCode::F4) => {
                self.toggle_focus_mode();
                return;
            }
            PhysicalKey::Code(KeyCode::F12) => {
                self.show_help = !self.show_help;
                self.needs_redraw = true;
                return;
            }
            PhysicalKey::Code(KeyCode::KeyH) if ctrl && shift => {
                self.show_help = !self.show_help;
                self.needs_redraw = true;
                return;
            }
            PhysicalKey::Code(KeyCode::Escape) if self.show_help => {
                self.show_help = false;
                self.needs_redraw = true;
                return;
            }
            PhysicalKey::Code(KeyCode::Digit1) if alt => {
                self.set_view_mode(ViewMode::Orbit3D);
                return;
            }
            PhysicalKey::Code(KeyCode::Digit2) if alt => {
                self.set_view_mode(ViewMode::Flip3D);
                return;
            }
            PhysicalKey::Code(KeyCode::Digit3) if alt => {
                self.set_view_mode(ViewMode::Grid);
                return;
            }
            PhysicalKey::Code(KeyCode::Enter) if alt => {
                self.toggle_focus_mode();
                return;
            }
            PhysicalKey::Code(KeyCode::ArrowLeft) if alt => {
                self.workspace.cycle_panel(-1);
                self.layout_engine
                    .update_targets(self.workspace.panels.len(), self.workspace.active_panel);
                self.clear_panel_interactive_state();
                self.needs_redraw = true;
                return;
            }
            PhysicalKey::Code(KeyCode::ArrowRight) if alt => {
                self.workspace.cycle_panel(1);
                self.layout_engine
                    .update_targets(self.workspace.panels.len(), self.workspace.active_panel);
                self.clear_panel_interactive_state();
                self.needs_redraw = true;
                return;
            }
            PhysicalKey::Code(KeyCode::PageUp) if shift => {
                let page_rows = self.active_panel_rows().max(6) as i32;
                if let Some(session) = self.active_session() {
                    session.scroll_display(page_rows);
                    self.needs_redraw = true;
                }
                return;
            }
            PhysicalKey::Code(KeyCode::PageDown) if shift => {
                let page_rows = self.active_panel_rows().max(6) as i32;
                if let Some(session) = self.active_session() {
                    session.scroll_display(-page_rows);
                    self.needs_redraw = true;
                }
                return;
            }
            PhysicalKey::Code(KeyCode::Home) if shift => {
                if let Some(session) = self.active_session() {
                    session.scroll_to_top();
                    self.needs_redraw = true;
                }
                return;
            }
            PhysicalKey::Code(KeyCode::End) if shift => {
                if let Some(session) = self.active_session() {
                    session.scroll_to_bottom();
                    self.needs_redraw = true;
                }
                return;
            }
            PhysicalKey::Code(KeyCode::KeyN) if ctrl && shift => {
                self.create_new_panel_from_active_cwd();
                return;
            }
            PhysicalKey::Code(KeyCode::KeyT) if ctrl && shift => {
                self.create_new_tab_in_active_panel();
                return;
            }
            PhysicalKey::Code(KeyCode::KeyW) if ctrl && shift => {
                self.close_active_tab_or_panel(event_loop);
                return;
            }
            PhysicalKey::Code(KeyCode::KeyQ) if ctrl && shift => {
                info!("Exiting PRISM Terminal");
                event_loop.exit();
                return;
            }
            PhysicalKey::Code(KeyCode::KeyF) if ctrl && shift => {
                self.open_search();
                return;
            }
            PhysicalKey::Code(KeyCode::KeyL) if ctrl && shift => {
                self.cycle_language();
                return;
            }
            PhysicalKey::Code(KeyCode::Tab) if ctrl => {
                if let Some(panel) = self.workspace.panels.get(self.workspace.active_panel) {
                    let count = panel.tabs.len();
                    if count > 1 {
                        let next = if shift {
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
                return;
            }
            PhysicalKey::Code(KeyCode::BracketLeft) if ctrl && shift => {
                self.workspace
                    .set_glass_density(self.workspace.glass_density - 0.05);
                self.save_config();
                let pct = (self.workspace.glass_density * 100.0).round() as u32;
                let msg = format!("{}{}%", tr(self.lang, TextKey::ToastGlassPrefix), pct);
                self.show_toast(msg);
                return;
            }
            PhysicalKey::Code(KeyCode::BracketRight) if ctrl && shift => {
                self.workspace
                    .set_glass_density(self.workspace.glass_density + 0.05);
                self.save_config();
                let pct = (self.workspace.glass_density * 100.0).round() as u32;
                let msg = format!("{}{}%", tr(self.lang, TextKey::ToastGlassPrefix), pct);
                self.show_toast(msg);
                return;
            }
            PhysicalKey::Code(KeyCode::KeyA) if ctrl && shift => {
                self.workspace.auto_panel_on_project_change =
                    !self.workspace.auto_panel_on_project_change;
                self.save_config();
                let key = if self.workspace.auto_panel_on_project_change {
                    TextKey::ToastAutoPanelOn
                } else {
                    TextKey::ToastAutoPanelOff
                };
                self.show_toast(tr(self.lang, key));
                return;
            }
            PhysicalKey::Code(KeyCode::KeyC) if ctrl && shift => {
                self.handle_copy_to_clipboard();
                return;
            }
            PhysicalKey::Code(KeyCode::KeyV) if ctrl && shift => {
                self.handle_paste_from_clipboard(false);
                return;
            }
            PhysicalKey::Code(KeyCode::Equal) | PhysicalKey::Code(KeyCode::NumpadAdd) if ctrl => {
                let new_size = (self.font_size + 1.5).min(28.0);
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
                return;
            }
            PhysicalKey::Code(KeyCode::Minus) | PhysicalKey::Code(KeyCode::NumpadSubtract)
                if ctrl =>
            {
                let new_size = (self.font_size - 1.5).max(10.0);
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
                return;
            }
            PhysicalKey::Code(KeyCode::Digit0) if ctrl => {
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
                return;
            }
            _ => {}
        }

        // Forward VT/ANSI/UTF-8 bytes to active PTY
        if let Some(bytes) = key_event_to_vt_bytes(event, ctrl, alt, shift) {
            self.selection = None;
            self.write_to_active_pty(&bytes);
            self.needs_redraw = true;
        }
    }

    fn active_panel_rows(&self) -> u16 {
        let active_idx = self.workspace.active_panel;
        self.workspace
            .panels
            .get(active_idx)
            .and_then(|p| p.tabs.get(p.active_tab))
            .map(|t| t.last_grid_size.1)
            .unwrap_or(24)
    }

    fn set_view_mode(&mut self, mode: ViewMode) {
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

    fn toggle_focus_mode(&mut self) {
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

    fn ensure_active_snapshot_lines(&mut self) -> Option<Vec<Vec<prism_term::TerminalCell>>> {
        let active_idx = self.workspace.active_panel;
        if let Some(Some(ref snap)) = self.cached_snapshots.get(active_idx) {
            return Some(snap.lines.clone());
        }
        let snap = self.active_session().map(|s| s.snapshot())?;
        let lines = snap.lines.clone();
        if active_idx < self.cached_snapshots.len() {
            self.cached_snapshots[active_idx] = Some(snap);
        }
        Some(lines)
    }

    fn handle_copy_to_clipboard(&mut self) {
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

    fn handle_paste_from_clipboard(&mut self, primary: bool) {
        let mut cmd = std::process::Command::new("wl-paste");
        if primary {
            cmd.arg("--primary");
        }
        cmd.arg("--no-newline");

        match cmd.output() {
            Ok(output) if output.status.success() => {
                if let Ok(text) = String::from_utf8(output.stdout) {
                    if !text.is_empty() {
                        let bracketed = self
                            .active_session()
                            .is_some_and(|s| s.bracketed_paste_enabled());
                        let formatted = TerminalSession::format_paste_bytes(&text, bracketed);
                        self.write_to_active_pty(&formatted);
                        self.show_toast(tr(self.lang, TextKey::ToastPasted));
                    }
                }
            }
            Ok(_) => {
                self.show_toast(tr(self.lang, TextKey::ToastClipboardUnavailable));
            }
            Err(_) => {
                self.show_toast(tr(self.lang, TextKey::ToastClipboardUnavailable));
            }
        }
    }

    fn handle_hud_action(&mut self, action: HudAction) {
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
                self.needs_redraw = true;
            }
        }
    }

    fn handle_context_menu_action(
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

    fn active_panel_cell_at_uv(&mut self, u: f32, v: f32) -> Option<prism_term::GridPoint> {
        let active_idx = self.workspace.active_panel;
        let panel_id = self.workspace.panels.get(active_idx)?.id;
        let (tex_w, tex_h, metrics) = {
            let gpu = self.gpu.as_mut()?;
            let (tw, th) = gpu
                .panel_caches
                .get(&panel_id)
                .map(|c| c.size())
                .unwrap_or((PANEL_TEX_WIDTH, PANEL_TEX_HEIGHT));
            let metrics = gpu.panel_renderer.cell_metrics(self.font_size);
            (tw, th, metrics)
        };

        let px = u * tex_w as f32;
        let py = v * tex_h as f32;
        if py < metrics.tab_bar_h + metrics.pad_y {
            return None;
        }
        let (cols, rows) = if let Some(Some(ref snap)) = self.cached_snapshots.get(active_idx) {
            let r = snap.lines.len();
            let c = snap.lines.first().map(|l| l.len()).unwrap_or(0);
            if r > 0 && c > 0 {
                (c, r)
            } else {
                let (gc, gr) = metrics.grid_size(tex_w, tex_h);
                (gc as usize, gr as usize)
            }
        } else {
            let (gc, gr) = metrics.grid_size(tex_w, tex_h);
            (gc as usize, gr as usize)
        };

        uv_to_cell(px, py, tex_w, tex_h, metrics, cols, rows)
    }

    fn handle_tap_at(&mut self, pos: (f32, f32), is_double: bool, event_loop: &ActiveEventLoop) {
        // 1. Context menu item if open (else close menu)
        if let Some(menu) = self.context_menu.take() {
            let action = self.gpu.as_ref().and_then(|gpu| {
                pick_context_menu_item(
                    &menu,
                    gpu.config.width,
                    gpu.config.height,
                    self.lang,
                    pos.0,
                    pos.1,
                )
            });
            self.needs_redraw = true;
            if let Some(act) = action {
                self.handle_context_menu_action(act, event_loop);
            }
            return;
        }

        // 2. HUD button
        if let Some(action) = self
            .gpu
            .as_ref()
            .and_then(|gpu| gpu.scene_pass.pick_hud_button(self.lang, pos.0, pos.1))
        {
            self.handle_hud_action(action);
            return;
        }

        // 3. Help modal outside click
        if self.show_help {
            let inside_modal = self.gpu.as_ref().is_some_and(|gpu| {
                gpu.scene_pass
                    .is_point_in_help_modal(self.lang, pos.0, pos.1)
            });
            if !inside_modal {
                self.show_help = false;
                self.needs_redraw = true;
            }
            return;
        }

        // 4. 3D panel hit-test
        let hit = self.gpu.as_ref().and_then(|gpu| {
            gpu.scene_pass.pick_panel_uv(
                pos.0,
                pos.1,
                &self.layout_engine.transforms,
                self.view_mode,
            )
        });
        if let Some((panel_idx, u, v)) = hit {
            if panel_idx == self.workspace.active_panel {
                let (tex_w, tex_h, label, branch, tab_count) = {
                    let Some(panel) = self.workspace.panels.get(panel_idx) else {
                        return;
                    };
                    let (tw, th) = self
                        .gpu
                        .as_ref()
                        .and_then(|gpu| gpu.panel_caches.get(&panel.id))
                        .map(|c| c.size())
                        .unwrap_or((PANEL_TEX_WIDTH, PANEL_TEX_HEIGHT));
                    (
                        tw,
                        th,
                        panel.display_label.clone(),
                        panel.git_branch.clone(),
                        panel.tabs.len(),
                    )
                };
                if v * tex_h as f32 <= TAB_BAR_HEIGHT {
                    if is_double {
                        self.toggle_focus_mode();
                    } else if let Some(tab_idx) = pick_tab_index_for_size(
                        (u, v),
                        &label,
                        branch.as_deref(),
                        tab_count,
                        tex_w,
                        tex_h,
                    ) {
                        let _ = self.workspace.select_tab(tab_idx);
                        self.workspace.clear_active_tab_activity();
                        self.clear_panel_interactive_state();
                        self.needs_redraw = true;
                    }
                }
            } else if self.workspace.select_panel(panel_idx).is_ok() {
                self.workspace.clear_active_tab_activity();
                self.layout_engine
                    .update_targets(self.workspace.panels.len(), self.workspace.active_panel);
                self.clear_panel_interactive_state();
                self.needs_redraw = true;
            }
        }
    }

    fn on_mouse_button(
        &mut self,
        button: MouseButton,
        state: ElementState,
        event_loop: &ActiveEventLoop,
    ) {
        let pos = self.cursor_pos;
        let now = Instant::now();
        match button {
            MouseButton::Middle if state == ElementState::Pressed => {
                self.context_menu = None;
                self.handle_paste_from_clipboard(true);
            }
            MouseButton::Right => {
                if state == ElementState::Pressed {
                    self.rmb_pressed = true;
                    self.rmb_press_pos = Some(pos);
                    self.context_menu = None;
                    let on_chrome = self.is_cursor_on_chrome_or_outside(pos);
                    let modifier_override = self.mods.alt_key() || self.mods.super_key();
                    self.layout_engine.on_rmb_press_with_state(
                        pos,
                        self.mouse_tracking,
                        modifier_override,
                        on_chrome,
                    );
                } else {
                    self.rmb_pressed = false;
                    let was_dragging = self.layout_engine.is_rmb_dragging();
                    let short_click = self
                        .rmb_press_pos
                        .take()
                        .is_some_and(|start| (pos.0 - start.0).hypot(pos.1 - start.1) < 6.0);
                    if let Some(new_panel) = self
                        .layout_engine
                        .on_rmb_release(self.workspace.panels.len(), self.workspace.active_panel)
                    {
                        let _ = self.workspace.select_panel(new_panel);
                        self.workspace.clear_active_tab_activity();
                        self.clear_panel_interactive_state();
                    }
                    if !was_dragging && short_click {
                        let on_chrome = self.is_cursor_on_chrome_or_outside(pos);
                        let modifier_override = self.mods.alt_key() || self.mods.super_key();
                        if !self.mouse_tracking || modifier_override || on_chrome {
                            self.context_menu = Some(ContextMenuView {
                                x: pos.0,
                                y: pos.1,
                                hovered_idx: None,
                            });
                        }
                    }
                    self.needs_redraw = true;
                }
            }
            MouseButton::Left if state == ElementState::Pressed => {
                // 1. Context menu item if open (else close menu)
                if let Some(menu) = self.context_menu.take() {
                    let action = self.gpu.as_ref().and_then(|gpu| {
                        pick_context_menu_item(
                            &menu,
                            gpu.config.width,
                            gpu.config.height,
                            self.lang,
                            pos.0,
                            pos.1,
                        )
                    });
                    self.needs_redraw = true;
                    if let Some(act) = action {
                        self.handle_context_menu_action(act, event_loop);
                    }
                    return;
                }

                // 2. Clickable bottom HUD pills FIRST before 3D panel raycasting
                if let Some(action) = self
                    .gpu
                    .as_ref()
                    .and_then(|gpu| gpu.scene_pass.pick_hud_button(self.lang, pos.0, pos.1))
                {
                    self.handle_hud_action(action);
                    return;
                }

                // 3. Help modal outside click
                if self.show_help {
                    let inside_modal = self.gpu.as_ref().is_some_and(|gpu| {
                        gpu.scene_pass
                            .is_point_in_help_modal(self.lang, pos.0, pos.1)
                    });
                    if !inside_modal {
                        self.show_help = false;
                        self.needs_redraw = true;
                    }
                    return;
                }

                // 4. 3D panel raycasting via pick_panel_uv
                let hit = self.gpu.as_ref().and_then(|gpu| {
                    gpu.scene_pass.pick_panel_uv(
                        pos.0,
                        pos.1,
                        &self.layout_engine.transforms,
                        self.view_mode,
                    )
                });
                if let Some((panel_idx, u, v)) = hit {
                    // Multi-click detection (<350ms, <8px)
                    let is_consecutive =
                        if let Some((last_x, last_y, last_time)) = self.last_lmb_click {
                            let dt = now.duration_since(last_time).as_millis();
                            let dx = (pos.0 - last_x).abs();
                            let dy = (pos.1 - last_y).abs();
                            dt < 350 && dx < 8.0 && dy < 8.0
                        } else {
                            false
                        };
                    self.lmb_click_count = if is_consecutive {
                        (self.lmb_click_count % 3) + 1
                    } else {
                        1
                    };
                    self.last_lmb_click = Some((pos.0, pos.1, now));

                    if panel_idx == self.workspace.active_panel {
                        let (tex_w, tex_h, label, branch, tab_count) = {
                            let Some(panel) = self.workspace.panels.get(panel_idx) else {
                                return;
                            };
                            let (tw, th) = self
                                .gpu
                                .as_ref()
                                .and_then(|gpu| gpu.panel_caches.get(&panel.id))
                                .map(|c| c.size())
                                .unwrap_or((PANEL_TEX_WIDTH, PANEL_TEX_HEIGHT));
                            (
                                tw,
                                th,
                                panel.display_label.clone(),
                                panel.git_branch.clone(),
                                panel.tabs.len(),
                            )
                        };
                        let uv_y = v * tex_h as f32;
                        if uv_y <= TAB_BAR_HEIGHT {
                            if self.lmb_click_count >= 2 {
                                self.toggle_focus_mode();
                            } else if let Some(tab_idx) = pick_tab_index_for_size(
                                (u, v),
                                &label,
                                branch.as_deref(),
                                tab_count,
                                tex_w,
                                tex_h,
                            ) {
                                let _ = self.workspace.select_tab(tab_idx);
                                self.workspace.clear_active_tab_activity();
                                self.clear_panel_interactive_state();
                                self.needs_redraw = true;
                            }
                        } else if let Some(cell) = self.active_panel_cell_at_uv(u, v) {
                            let lines = self.ensure_active_snapshot_lines().unwrap_or_default();
                            if self.mods.control_key() {
                                if let Some((url, _, _)) = url_at_cell(&lines, cell) {
                                    open_url_detached(url);
                                    self.show_toast(tr(self.lang, TextKey::ToastUrlOpened));
                                    return;
                                }
                            }
                            match self.lmb_click_count {
                                1 => {
                                    self.selection = Some(TextSelection::new(cell, cell, true));
                                    self.lmb_dragging_selection = true;
                                }
                                2 => {
                                    self.selection = select_word_at(&lines, cell);
                                    self.lmb_dragging_selection = false;
                                }
                                _ => {
                                    self.selection = select_line_at(&lines, cell.row);
                                    self.lmb_dragging_selection = false;
                                }
                            }
                            self.needs_redraw = true;
                        }
                    } else if self.workspace.select_panel(panel_idx).is_ok() {
                        self.workspace.clear_active_tab_activity();
                        self.layout_engine.update_targets(
                            self.workspace.panels.len(),
                            self.workspace.active_panel,
                        );
                        self.clear_panel_interactive_state();
                        self.needs_redraw = true;
                    }
                } else {
                    self.selection = None;
                    self.needs_redraw = true;
                }
            }
            MouseButton::Left if state == ElementState::Released && self.lmb_dragging_selection => {
                self.lmb_dragging_selection = false;
                if let Some(ref mut sel) = self.selection {
                    sel.dragging = false;
                    if sel.anchor == sel.head {
                        self.selection = None;
                    }
                }
                self.needs_redraw = true;
            }
            _ => {}
        }
    }

    fn is_cursor_on_chrome_or_outside(&self, pos: (f32, f32)) -> bool {
        let Some(gpu) = self.gpu.as_ref() else {
            return true;
        };
        let vh = gpu.config.height as f32;
        if pos.1 >= vh - HUD_BAR_HEIGHT - HUD_BOTTOM_MARGIN {
            return true;
        }
        let hit = gpu.scene_pass.pick_panel_uv(
            pos.0,
            pos.1,
            &self.layout_engine.transforms,
            self.view_mode,
        );
        match hit {
            None => true,
            Some((panel_idx, _u, v)) => {
                if panel_idx != self.workspace.active_panel {
                    return true;
                }
                let tex_h = self
                    .workspace
                    .panels
                    .get(panel_idx)
                    .and_then(|p| gpu.panel_caches.get(&p.id))
                    .map(|c| c.size().1)
                    .unwrap_or(PANEL_TEX_HEIGHT);
                (v * tex_h as f32) <= TAB_BAR_HEIGHT
            }
        }
    }

    fn on_mouse_move(&mut self, position: (f32, f32)) {
        self.cursor_pos = position;

        // Update hovered item in glass context menu
        if let Some(ref mut menu) = self.context_menu {
            if let Some(gpu) = self.gpu.as_ref() {
                let new_hover = pick_context_menu_index(
                    menu,
                    gpu.config.width,
                    gpu.config.height,
                    self.lang,
                    position.0,
                    position.1,
                );
                if menu.hovered_idx != new_hover {
                    menu.hovered_idx = new_hover;
                    self.needs_redraw = true;
                }
            }
        }

        if self.rmb_pressed {
            self.layout_engine.on_rmb_drag(
                position,
                self.workspace.panels.len(),
                self.workspace.active_panel,
            );
            self.needs_redraw = true;
        }

        if self.lmb_dragging_selection {
            let hit = self.gpu.as_ref().and_then(|gpu| {
                gpu.scene_pass.pick_panel_uv(
                    position.0,
                    position.1,
                    &self.layout_engine.transforms,
                    self.view_mode,
                )
            });
            if let Some((panel_idx, u, v)) = hit {
                if panel_idx == self.workspace.active_panel {
                    if let Some(cell) = self.active_panel_cell_at_uv(u, v) {
                        if let Some(ref mut sel) = self.selection {
                            if sel.head != cell {
                                sel.head = cell;
                                self.needs_redraw = true;
                            }
                        }
                    }
                }
            }
            return;
        }

        // Update hovered URL underline when Ctrl is held over active panel
        if self.mods.control_key() && self.context_menu.is_none() && !self.show_help {
            let hit = self.gpu.as_ref().and_then(|gpu| {
                gpu.scene_pass.pick_panel_uv(
                    position.0,
                    position.1,
                    &self.layout_engine.transforms,
                    self.view_mode,
                )
            });
            let mut next_hover = None;
            if let Some((panel_idx, u, v)) = hit {
                if panel_idx == self.workspace.active_panel {
                    if let Some(cell) = self.active_panel_cell_at_uv(u, v) {
                        if let Some(lines) = self.ensure_active_snapshot_lines() {
                            if let Some((_, s_col, e_col)) = url_at_cell(&lines, cell) {
                                next_hover = Some((cell.row, s_col, e_col));
                            }
                        }
                    }
                }
            }
            if self.hovered_url != next_hover {
                self.hovered_url = next_hover;
                self.needs_redraw = true;
            }
        } else if self.hovered_url.is_some() {
            self.hovered_url = None;
            self.needs_redraw = true;
        }
    }

    fn on_scroll(&mut self, delta: MouseScrollDelta) {
        let dy = match delta {
            MouseScrollDelta::LineDelta(_, y) => y,
            MouseScrollDelta::PixelDelta(p) => (p.y as f32) / 18.0,
        };
        if dy.abs() < 0.01 {
            return;
        }

        let pos = self.cursor_pos;
        let on_active_panel = self.gpu.as_ref().is_some_and(|gpu| {
            gpu.scene_pass
                .pick_panel_uv(pos.0, pos.1, &self.layout_engine.transforms, self.view_mode)
                .is_some_and(|(idx, _, _)| idx == self.workspace.active_panel)
        });

        let should_cycle =
            self.mods.alt_key() || (!on_active_panel && self.view_mode != ViewMode::Focus);

        if should_cycle {
            let step = if dy > 0.0 { -1 } else { 1 };
            self.workspace.cycle_panel(step);
            self.workspace.clear_active_tab_activity();
            self.layout_engine
                .update_targets(self.workspace.panels.len(), self.workspace.active_panel);
            self.clear_panel_interactive_state();
            self.needs_redraw = true;
            return;
        }

        if let Some(session) = self.active_session() {
            if !session.mouse_tracking_enabled() {
                let mut lines = (dy * 3.0).round() as i32;
                if lines == 0 {
                    lines = if dy > 0.0 { 1 } else { -1 };
                }
                session.scroll_display(lines);
                self.needs_redraw = true;
            }
        }
    }

    fn on_touch(&mut self, touch: Touch, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        let x = touch.location.x as f32;
        let y = touch.location.y as f32;

        let gestures = match touch.phase {
            TouchPhase::Started => {
                self.last_touch_swipe_dx = 0.0;
                self.flip_swipe_accum = 0.0;
                self.orbit_inertia.stop();
                self.touch_manager.on_touch_start(touch.id, x, y, now);
                Vec::new()
            }
            TouchPhase::Moved => self.touch_manager.on_touch_move(touch.id, x, y, now),
            TouchPhase::Ended => self.touch_manager.on_touch_end(touch.id, x, y, now),
            TouchPhase::Cancelled => {
                self.touch_manager.on_touch_cancel(touch.id);
                self.last_touch_swipe_dx = 0.0;
                self.flip_swipe_accum = 0.0;
                Vec::new()
            }
        };

        for gesture in gestures {
            match gesture {
                TouchGesture::Tap { x, y } => {
                    self.handle_tap_at((x, y), false, event_loop);
                }
                TouchGesture::DoubleTap { x, y } => {
                    self.handle_tap_at((x, y), true, event_loop);
                }
                TouchGesture::HorizontalSwipe { dx, velocity_x: _ } => {
                    let delta_x = dx - self.last_touch_swipe_dx;
                    self.last_touch_swipe_dx = dx;
                    match self.view_mode {
                        ViewMode::Orbit3D => {
                            self.layout_engine.orbit_offset_rad += delta_x * 0.0065;
                            self.layout_engine.update_targets(
                                self.workspace.panels.len(),
                                self.workspace.active_panel,
                            );
                            self.needs_redraw = true;
                        }
                        ViewMode::Flip3D => {
                            self.flip_swipe_accum += delta_x;
                            if self.flip_swipe_accum.abs() >= 90.0 {
                                let step = if self.flip_swipe_accum > 0.0 { -1 } else { 1 };
                                self.flip_swipe_accum = 0.0;
                                self.workspace.cycle_panel(step);
                                self.workspace.clear_active_tab_activity();
                                self.layout_engine.update_targets(
                                    self.workspace.panels.len(),
                                    self.workspace.active_panel,
                                );
                                self.clear_panel_interactive_state();
                                self.needs_redraw = true;
                            }
                        }
                        _ => {}
                    }
                }
                TouchGesture::HorizontalSwipeEnd { velocity_x } => {
                    self.last_touch_swipe_dx = 0.0;
                    self.flip_swipe_accum = 0.0;
                    match self.view_mode {
                        ViewMode::Orbit3D => {
                            let initial_vel = (velocity_x * 0.00035).clamp(-0.28, 0.28);
                            if initial_vel.abs() > 0.015 {
                                self.orbit_inertia.kick(initial_vel);
                            } else {
                                self.snap_orbit_to_nearest_panel();
                            }
                            self.needs_redraw = true;
                        }
                        ViewMode::Flip3D if velocity_x.abs() > 120.0 => {
                            let step = if velocity_x > 0.0 { -1 } else { 1 };
                            self.workspace.cycle_panel(step);
                            self.workspace.clear_active_tab_activity();
                            self.layout_engine.update_targets(
                                self.workspace.panels.len(),
                                self.workspace.active_panel,
                            );
                            self.clear_panel_interactive_state();
                            self.needs_redraw = true;
                        }
                        _ => {}
                    }
                }
                TouchGesture::VerticalSwipeScroll { delta_lines } => {
                    if let Some(session) = self.active_session() {
                        if !session.mouse_tracking_enabled() {
                            session.scroll_display(delta_lines);
                            self.needs_redraw = true;
                        }
                    }
                }
                TouchGesture::PinchOut => {
                    if self.view_mode != ViewMode::Focus {
                        self.toggle_focus_mode();
                    }
                }
                TouchGesture::PinchIn => {
                    if self.view_mode == ViewMode::Focus {
                        self.toggle_focus_mode();
                    }
                }
            }
        }
    }

    fn snap_orbit_to_nearest_panel(&mut self) {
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

    fn render_frame(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        let dt = (now - self.last_frame).as_secs_f32().clamp(0.0001, 0.1);
        self.last_frame = now;

        // 0. Auto-close exited PTY sessions and exit if workspace becomes empty
        let prev_panel_count = self.workspace.panels.len();
        if self.workspace.prune_exited_sessions() {
            info!("All terminal sessions exited, closing PRISM Terminal");
            event_loop.exit();
            return;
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

        // Step touch OrbitInertia coasting & snap to 0° when settled
        let mut inertia_active = false;
        if self.orbit_inertia.is_active() {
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
            self.accent_rgb = accent_rgb_f32();
        }

        self.sync_panel_caches();

        let active_toast = self.current_toast(now);

        let Some(gpu) = self.gpu.as_mut() else {
            return;
        };

        let viewport_w = gpu.config.width;
        let viewport_h = gpu.config.height;

        // 3. Pass 1: Dynamically size textures & PTY grids, skip snapshot() for clean panels
        let mut any_pass1_rendered = false;
        let active_panel_idx = self.workspace.active_panel;
        for (idx, panel) in self.workspace.panels.iter_mut().enumerate() {
            let is_active = idx == active_panel_idx;
            let (target_w, target_h) = if self.view_mode == ViewMode::Focus && is_active {
                (
                    viewport_w.clamp(640, 2560),
                    viewport_h.saturating_sub(44).clamp(400, 1440),
                )
            } else {
                (PANEL_TEX_WIDTH, PANEL_TEX_HEIGHT)
            };

            let (cols, rows) = compute_terminal_grid(target_w, target_h, self.font_size);
            let pty_resized = panel.sync_pty_grid(cols, rows);

            let session_ref = panel
                .tabs
                .get(panel.active_tab)
                .and_then(|t| t.session.as_ref());

            let (gen, display_offset) = if let Some(s) = session_ref {
                if is_active {
                    self.mouse_tracking = s.mouse_tracking_enabled();
                }
                (s.generation(), s.display_offset())
            } else {
                (0, 0)
            };

            let tab_titles: Vec<String> = panel.tabs.iter().map(|t| t.title.clone()).collect();
            let tab_activity: Vec<bool> = panel.tabs.iter().map(|t| t.has_activity).collect();
            let header = PanelHeaderInfo {
                display_label: &panel.display_label,
                git_branch: panel.git_branch.as_deref(),
                tab_titles: &tab_titles,
                active_tab: panel.active_tab,
                accent_rgb: self.accent_rgb,
            };

            // Compute visible search highlights for active panel
            let mut visible_search_highlights: Vec<(usize, usize, usize, bool)> = Vec::new();
            if is_active && self.search_open && !self.search_matches.is_empty() {
                let max_vis = rows as i32;
                for (m_idx, m) in self.search_matches.iter().enumerate() {
                    let vis_row = m.grid_line + display_offset as i32;
                    if vis_row >= 0 && vis_row < max_vis {
                        visible_search_highlights.push((
                            vis_row as usize,
                            m.start_col,
                            m.end_col,
                            m_idx == self.search_active_idx,
                        ));
                    }
                }
            }

            let overlay = PanelOverlay {
                selection: if is_active {
                    self.selection.as_ref()
                } else {
                    None
                },
                search_highlights: &visible_search_highlights,
                hovered_url: if is_active { self.hovered_url } else { None },
                tab_activity: &tab_activity,
                panel_has_activity: panel.has_activity,
            };

            let tab_header_hash = header.compute_hash();
            let overlay_hash = overlay.compute_hash();

            if let Some(cache) = gpu.panel_caches.get_mut(&panel.id) {
                cache.ensure_size(
                    &gpu.device,
                    gpu.panel_renderer.panel_bind_group_layout(),
                    gpu.panel_renderer.panel_sampler(),
                    target_w,
                    target_h,
                );
                if pty_resized {
                    cache.has_rendered = false;
                }

                let needs_render = cache.needs_rerender(
                    gen,
                    display_offset,
                    target_w,
                    target_h,
                    self.font_size,
                    self.workspace.glass_density,
                    is_active,
                    tab_header_hash,
                    overlay_hash,
                ) || self
                    .cached_snapshots
                    .get(idx)
                    .and_then(|s| s.as_ref())
                    .is_none();

                if needs_render {
                    let snapshot = session_ref.map(|s| s.snapshot()).unwrap_or_else(|| {
                        empty_snapshot(panel.root_dir.clone(), panel.git_branch.clone())
                    });
                    if is_active {
                        self.mouse_tracking = snapshot.mouse_tracking;
                    }
                    if idx < self.cached_snapshots.len() {
                        self.cached_snapshots[idx] = Some(snapshot);
                    }
                    if let Some(Some(ref snap)) = self.cached_snapshots.get(idx) {
                        match gpu.panel_renderer.render_if_dirty(
                            &gpu.device,
                            &gpu.queue,
                            cache,
                            snap,
                            &header,
                            &overlay,
                            self.workspace.glass_density,
                            self.font_size,
                            is_active,
                        ) {
                            Ok(rendered) => {
                                if rendered {
                                    any_pass1_rendered = true;
                                }
                            }
                            Err(e) => warn!("Pass 1 render failed for panel {}: {}", panel.id, e),
                        }
                    }
                }
            }
        }

        // 4. Pass 2: Acquire swapchain surface & render 3D beveled glass scene + HUD + overlays
        let output = match gpu.surface.get_current_texture() {
            Ok(frame) => frame,
            Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                gpu.surface.configure(&gpu.device, &gpu.config);
                self.needs_redraw = true;
                return;
            }
            Err(wgpu::SurfaceError::OutOfMemory) => {
                error!("GPU surface out of memory, exiting");
                event_loop.exit();
                return;
            }
            Err(wgpu::SurfaceError::Timeout) => {
                warn!("GPU surface acquisition timed out, skipping frame");
                return;
            }
        };

        let surface_view = output
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        let mut draw_items: Vec<PanelDrawItem<'_>> =
            Vec::with_capacity(self.workspace.panels.len());
        for (idx, panel) in self.workspace.panels.iter().enumerate() {
            if let (Some(transform), Some(cache)) = (
                self.layout_engine.transforms.get(idx),
                gpu.panel_caches.get(&panel.id),
            ) {
                draw_items.push(PanelDrawItem {
                    transform: *transform,
                    bind_group: &cache.bind_group,
                    is_active: idx == active_panel_idx,
                });
            }
        }

        let (active_path, active_branch) = self
            .workspace
            .panels
            .get(active_panel_idx)
            .map(|p| (p.root_dir.display().to_string(), p.git_branch.as_deref()))
            .unwrap_or_else(|| ("~".to_string(), None));

        let hud = HudInfo {
            view_mode: self.view_mode,
            active_path: &active_path,
            git_branch: active_branch,
            glass_density: self.workspace.glass_density,
            font_size: self.font_size,
            accent_rgb: self.accent_rgb,
            toast: active_toast.as_deref(),
            lang: self.lang,
        };

        let search_view = if self.search_open {
            Some(SearchBarView {
                query: &self.search_query,
                match_count: self.search_matches.len(),
                active_match: self.search_active_idx,
            })
        } else {
            None
        };

        let elapsed_secs = now.duration_since(self.start_time).as_secs_f32();
        if let Err(e) = gpu.scene_pass.render_scene(
            &gpu.device,
            &gpu.queue,
            &surface_view,
            &draw_items,
            &hud,
            elapsed_secs,
            self.show_help,
            self.context_menu.as_ref(),
            search_view.as_ref(),
        ) {
            error!("Pass 2 render_scene error: {}", e);
        }

        output.present();

        self.frame_count += 1;
        self.needs_redraw = animating
            || inertia_active
            || any_pass1_rendered
            || self.layout_engine.is_rmb_dragging();
    }
}

impl ApplicationHandler for PrismTerminalApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_none() {
            let window_attrs = {
                let attrs = WindowAttributes::default()
                    .with_title("PRISM Terminal")
                    .with_transparent(true)
                    .with_decorations(false)
                    .with_inner_size(winit::dpi::LogicalSize::new(1440u32, 860u32));

                #[cfg(target_os = "linux")]
                {
                    attrs.with_name("prism-term", "prism-term")
                }

                #[cfg(not(target_os = "linux"))]
                {
                    attrs
                }
            };

            let window = Arc::new(
                event_loop
                    .create_window(window_attrs)
                    .expect("Failed to create PRISM window"),
            );

            if let Err(e) = self.init_gpu(Arc::clone(&window)) {
                error!("PRISM GPU initialization failed: {}", e);
                event_loop.exit();
                return;
            }

            self.setup_initial_panels();
            info!(
                "PRISM Terminal ready with {} live PTY panels (lang={})",
                self.workspace.panels.len(),
                self.lang.code()
            );
            window.request_redraw();
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: winit::window::WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => {
                event_loop.exit();
            }
            WindowEvent::Resized(new_size) => {
                let width = new_size.width.max(1);
                let height = new_size.height.max(1);
                if let Some(gpu) = self.gpu.as_mut() {
                    gpu.config.width = width;
                    gpu.config.height = height;
                    gpu.surface.configure(&gpu.device, &gpu.config);
                    gpu.scene_pass
                        .resize(&gpu.device, &gpu.queue, width, height);
                }
                self.layout_engine.set_viewport_size(width, height);
                self.needs_redraw = true;
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
            }
            WindowEvent::ModifiersChanged(mods) => {
                self.mods = mods.state();
                if !self.mods.control_key() && self.hovered_url.is_some() {
                    self.hovered_url = None;
                    self.needs_redraw = true;
                    if let Some(window) = &self.window {
                        window.request_redraw();
                    }
                }
            }
            WindowEvent::Focused(false) => {
                self.mods = winit::keyboard::ModifiersState::default();
                self.rmb_pressed = false;
                self.rmb_press_pos = None;
                self.lmb_dragging_selection = false;
                self.hovered_url = None;
                self.layout_engine.rmb_drag_state = None;
            }
            WindowEvent::RedrawRequested => {
                self.render_frame(event_loop);
            }
            WindowEvent::KeyboardInput { event, .. } => {
                self.on_keyboard_event(&event, event_loop);
                if self.needs_redraw {
                    if let Some(window) = &self.window {
                        window.request_redraw();
                    }
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                self.on_mouse_button(button, state, event_loop);
                if self.needs_redraw {
                    if let Some(window) = &self.window {
                        window.request_redraw();
                    }
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.on_mouse_move((position.x as f32, position.y as f32));
                if self.needs_redraw {
                    if let Some(window) = &self.window {
                        window.request_redraw();
                    }
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                self.on_scroll(delta);
                if self.needs_redraw {
                    if let Some(window) = &self.window {
                        window.request_redraw();
                    }
                }
            }
            WindowEvent::DroppedFile(path) => {
                let quoted = format!("{} ", shell_quote_path(&path));
                self.write_to_active_pty(quoted.as_bytes());
                self.needs_redraw = true;
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
            }
            WindowEvent::Touch(touch) => {
                self.on_touch(touch, event_loop);
                if self.needs_redraw {
                    if let Some(window) = &self.window {
                        window.request_redraw();
                    }
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let toast_expired = self
            .toast
            .as_ref()
            .is_some_and(|(_, deadline)| Instant::now() >= *deadline);
        if toast_expired {
            self.toast = None;
            self.needs_redraw = true;
        }
        if self.needs_redraw
            || self.layout_engine.is_animating()
            || self.orbit_inertia.is_active()
            || self.any_panel_pty_dirty()
        {
            if let Some(window) = &self.window {
                window.request_redraw();
            }
            event_loop.set_control_flow(ControlFlow::WaitUntil(
                Instant::now() + Duration::from_millis(16),
            ));
        } else {
            event_loop.set_control_flow(ControlFlow::WaitUntil(
                Instant::now() + Duration::from_millis(33),
            ));
        }
    }
}

/// Copy text to Wayland clipboard via `wl-copy`, explicitly closing stdin and reaping child (zero zombies).
fn copy_text_to_clipboard(text: &str) -> bool {
    let Ok(mut child) = std::process::Command::new("wl-copy")
        .stdin(std::process::Stdio::piped())
        .spawn()
    else {
        return false;
    };
    if let Some(mut stdin) = child.stdin.take() {
        use std::io::Write;
        let write_ok = stdin.write_all(text.as_bytes()).is_ok();
        drop(stdin);
        let wait_ok = child.wait().map(|s| s.success()).unwrap_or(false);
        return write_ok && wait_ok;
    }
    child.wait().map(|s| s.success()).unwrap_or(false)
}

/// Spawn `xdg-open` in a tiny background reaper thread so no zombie child processes ever accumulate.
fn open_url_detached(url: String) {
    std::thread::spawn(move || {
        if let Ok(mut child) = std::process::Command::new("xdg-open")
            .arg(&url)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            let _ = child.wait();
        }
    });
}

/// Encode logical key + optional text + modifiers into VT100/ANSI/UTF-8 bytes.
/// Prepend `0x1b` ONLY when `alt && !ctrl` AND `text` is a single ASCII byte (`text.len() == 1 && text.is_ascii()`).
/// Never prepend `0x1b` for non-ASCII UTF-8 characters (e.g. AltGr Polish/German/French/Spanish diacritics).
pub fn encode_key_to_vt_bytes(
    logical_key: &Key,
    text: Option<&str>,
    ctrl: bool,
    alt: bool,
    shift: bool,
) -> Option<Vec<u8>> {
    // Handle Ctrl+<ASCII> combinations first (Ctrl+C, Ctrl+D, Ctrl+L, Ctrl+Z, etc.)
    if ctrl && !alt {
        if let Key::Character(ref s) = logical_key {
            if let Some(ch) = s.chars().next() {
                let lower = ch.to_ascii_lowercase();
                if lower.is_ascii_lowercase() {
                    return Some(vec![(lower as u8) - b'a' + 1]);
                }
                match ch {
                    '[' | '3' => return Some(vec![0x1b]),
                    '\\' | '4' => return Some(vec![0x1c]),
                    ']' | '5' => return Some(vec![0x1d]),
                    '^' | '6' => return Some(vec![0x1e]),
                    '_' | '7' => return Some(vec![0x1f]),
                    ' ' | '@' | '2' => return Some(vec![0x00]),
                    _ => {}
                }
            }
        }
    }

    let named: Option<&[u8]> = match logical_key {
        Key::Named(NamedKey::Enter) => Some(b"\r"),
        Key::Named(NamedKey::Backspace) => Some(&[0x7f]),
        Key::Named(NamedKey::Tab) => Some(if shift { b"\x1b[Z" } else { b"\t" }),
        Key::Named(NamedKey::Escape) => Some(&[0x1b]),
        Key::Named(NamedKey::ArrowUp) => Some(b"\x1b[A"),
        Key::Named(NamedKey::ArrowDown) => Some(b"\x1b[B"),
        Key::Named(NamedKey::ArrowRight) => Some(b"\x1b[C"),
        Key::Named(NamedKey::ArrowLeft) => Some(b"\x1b[D"),
        Key::Named(NamedKey::Home) => Some(b"\x1b[H"),
        Key::Named(NamedKey::End) => Some(b"\x1b[F"),
        Key::Named(NamedKey::Insert) => Some(b"\x1b[2~"),
        Key::Named(NamedKey::Delete) => Some(b"\x1b[3~"),
        Key::Named(NamedKey::PageUp) => Some(b"\x1b[5~"),
        Key::Named(NamedKey::PageDown) => Some(b"\x1b[6~"),
        Key::Named(NamedKey::F4) => Some(b"\x1bOS"),
        Key::Named(NamedKey::F5) => Some(b"\x1b[15~"),
        Key::Named(NamedKey::F6) => Some(b"\x1b[17~"),
        Key::Named(NamedKey::F7) => Some(b"\x1b[18~"),
        Key::Named(NamedKey::F8) => Some(b"\x1b[19~"),
        Key::Named(NamedKey::F9) => Some(b"\x1b[20~"),
        Key::Named(NamedKey::F10) => Some(b"\x1b[21~"),
        Key::Named(NamedKey::F11) => Some(b"\x1b[23~"),
        Key::Named(NamedKey::F12) => Some(b"\x1b[24~"),
        _ => None,
    };

    if let Some(seq) = named {
        return Some(seq.to_vec());
    }

    if let Some(text) = text {
        if !text.is_empty() {
            if alt && !ctrl && text.len() == 1 && text.is_ascii() {
                let mut out = Vec::with_capacity(2);
                out.push(0x1b);
                out.extend_from_slice(text.as_bytes());
                return Some(out);
            }
            return Some(text.as_bytes().to_vec());
        }
    }

    None
}

/// Convert a winit `KeyEvent` into VT100/ANSI/UTF-8 bytes for PTY forwarding.
pub fn key_event_to_vt_bytes(
    event: &KeyEvent,
    ctrl: bool,
    alt: bool,
    shift: bool,
) -> Option<Vec<u8>> {
    encode_key_to_vt_bytes(&event.logical_key, event.text.as_deref(), ctrl, alt, shift)
}

fn empty_snapshot(cwd: PathBuf, git_branch: Option<String>) -> TerminalSnapshot {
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

fn main() {
    env_logger::Builder::from_default_env()
        .filter_level(log::LevelFilter::Info)
        .init();

    info!("PRISM Terminal v0.3 — Real 2-Pass wgpu Vulkan + glyphon 0.5 Renderer");

    let cli = parse_cli_args(std::env::args().skip(1));
    let config_path = PrismConfig::default_config_path();
    let cfg = config_path
        .as_deref()
        .map(PrismConfig::load_from_path)
        .unwrap_or_default();

    let event_loop = EventLoop::new().expect("Failed to create winit event loop");
    let mut app = PrismTerminalApp::from_cli_and_config(cli, cfg, config_path);

    if let Err(e) = event_loop.run_app(&mut app) {
        error!("Event loop terminated with error: {}", e);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_app_creation() {
        let app = PrismTerminalApp::new();
        assert_eq!(app.workspace.panels.len(), 0);
        assert_eq!(app.frame_count, 0);
        assert_eq!(app.view_mode, ViewMode::Orbit3D);
    }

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
    fn test_altgr_utf8_no_escape() {
        // AltGr on European keyboards frequently reports alt=true (or ctrl+alt) alongside UTF-8 text.
        // Non-ASCII diacritics MUST NEVER be prefixed with 0x1b (ESC).
        let diacritics = [
            "ą", "ć", "ę", "ł", "ń", "ó", "ś", "ź", "ż", "ä", "ö", "ü", "ß", "é", "è", "ç", "ñ",
        ];
        for ch in diacritics {
            let key = Key::Character(ch.into());
            let bytes_alt = encode_key_to_vt_bytes(&key, Some(ch), false, true, false)
                .expect("UTF-8 diacritic should produce bytes");
            assert_eq!(
                bytes_alt,
                ch.as_bytes(),
                "AltGr '{}' must NOT prepend 0x1b when alt=true",
                ch
            );
            assert_ne!(bytes_alt[0], 0x1b);

            let bytes_ctrl_alt = encode_key_to_vt_bytes(&key, Some(ch), true, true, false)
                .expect("UTF-8 diacritic with ctrl+alt should produce bytes");
            assert_eq!(
                bytes_ctrl_alt,
                ch.as_bytes(),
                "AltGr '{}' must NOT prepend 0x1b when ctrl+alt=true",
                ch
            );
        }
    }

    #[test]
    fn test_alt_ascii_prepends_escape() {
        for ch in ["a", "b", "f", "x", "1"] {
            let key = Key::Character(ch.into());
            let bytes = encode_key_to_vt_bytes(&key, Some(ch), false, true, false)
                .expect("Alt+ASCII should produce ESC-prefixed bytes");
            assert_eq!(bytes, vec![0x1b, ch.as_bytes()[0]]);
        }

        // Ctrl+Alt+ASCII must NOT prepend ESC (only alt && !ctrl)
        let key = Key::Character("a".into());
        let bytes = encode_key_to_vt_bytes(&key, Some("a"), true, true, false)
            .expect("Ctrl+Alt+a should produce raw byte");
        assert_eq!(bytes, b"a");
    }

    #[test]
    fn test_vt_key_mapping() {
        let enter = encode_key_to_vt_bytes(&Key::Named(NamedKey::Enter), None, false, false, false);
        assert_eq!(enter, Some(vec![0x0d]));

        let esc = encode_key_to_vt_bytes(&Key::Named(NamedKey::Escape), None, false, false, false);
        assert_eq!(esc, Some(vec![0x1b]));

        let ctrl_c =
            encode_key_to_vt_bytes(&Key::Character("c".into()), Some("c"), true, false, false);
        assert_eq!(ctrl_c, Some(vec![0x03]));
    }
}
