//! PRISM Terminal v0.3.2: Real 2-Pass wgpu Vulkan + glyphon 0.5 + winit 0.30 Desktop Application
//! Renders live 3D beveled glass terminal panels with real PTY scrollback & search,
//! full i18n (EN/PL/DE/ES/FR), config persistence, text selection, URL opening,
//! glass context menu, drag-and-drop, and multi-touch gestures.

mod app_actions;
mod app_input;
mod input;

use crate::app_actions::empty_snapshot;
use log::{error, info, warn};
use prism_term::panel_pass::{PANEL_TEX_HEIGHT, PANEL_TEX_WIDTH};
use prism_term::{
    compute_terminal_grid_with_line_height, default_themes_dir, detect_system_language,
    list_available_themes, parse_cli_args, resolve_theme, rgb_u8_to_f32, shell_quote_path, CliArgs,
    ContextMenuView, HudInfo, Lang, LayoutEngine, OrbitInertia, PanelDrawItem, PanelHeaderInfo,
    PanelOverlay, PanelRenderCache, PanelRenderer, PanelThemeStyle, PrismConfig, ScenePass,
    SearchBarView, SearchMatch, SettingsPanelView, TerminalSnapshot, TextSelection, ThemeProfile,
    TouchManager, ViewMode, Workspace,
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowAttributes};

#[cfg(target_os = "linux")]
use winit::platform::wayland::WindowAttributesExtWayland;

pub(crate) struct GpuState {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    panel_renderer: PanelRenderer,
    scene_pass: ScenePass,
    panel_caches: HashMap<u64, PanelRenderCache>,
}

pub(crate) struct PrismTerminalApp {
    window: Option<Arc<Window>>,
    gpu: Option<GpuState>,
    workspace: Workspace,
    layout_engine: LayoutEngine,
    cached_snapshots: Vec<Option<TerminalSnapshot>>,
    cached_panel_ids: Vec<u64>,
    active_theme: ThemeProfile,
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
    themes_dir: Option<PathBuf>,
    clipboard_enabled: bool,
    cursor_pos: (f32, f32),
    rmb_pressed: bool,
    rmb_press_pos: Option<(f32, f32)>,
    mouse_tracking: bool,
    mods: winit::keyboard::ModifiersState,
    needs_redraw: bool,
    font_size: f32,
    font_family: Option<String>,
    line_height: f32,
    window_opacity: f32,
    reduced_motion: bool,
    reduced_transparency: bool,
    show_help: bool,
    show_settings: bool,
    available_themes: Vec<String>,
    available_fonts: Vec<String>,
    fonts_discovered: bool,
    dragging_settings_slider: bool,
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
    pub(crate) fn new() -> Self {
        let mut app = Self::from_cli_and_config(CliArgs::default(), PrismConfig::default(), None);
        app.themes_dir = None;
        app.clipboard_enabled = false;
        app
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
        let requested_theme = cli
            .theme
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                let s = cfg.active_theme.trim();
                (!s.is_empty()).then_some(s)
            })
            .unwrap_or("omarchy-ice");
        let themes_dir = default_themes_dir();
        let active_theme = resolve_theme(requested_theme, themes_dir.as_deref());
        let available_themes = list_available_themes(themes_dir.as_deref());
        let accent_rgb = rgb_u8_to_f32(active_theme.ui.glass_accent);
        let reduced_motion = cfg.reduced_motion || active_theme.glass.reduced_motion;
        let mut layout_engine = LayoutEngine::new(0, view_mode);
        layout_engine.set_reduced_motion(reduced_motion);
        let reduced_transparency =
            cfg.reduced_transparency || active_theme.glass.reduced_transparency;
        let font_family = cfg.font_family.and_then(|f| {
            let trimmed = f.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        });
        let line_height = if cfg.line_height.is_finite() {
            cfg.line_height.clamp(1.0, 2.2)
        } else {
            1.33
        };
        let window_opacity = if cfg.window_opacity.is_finite() {
            cfg.window_opacity.clamp(0.35, 1.0)
        } else {
            active_theme.glass.window_opacity.clamp(0.35, 1.0)
        };

        PrismTerminalApp {
            window: None,
            gpu: None,
            workspace,
            layout_engine,
            cached_snapshots: Vec::new(),
            cached_panel_ids: Vec::new(),
            active_theme,
            accent_rgb,
            start_time: now,
            last_frame: now,
            last_cwd_sync: now,
            frame_count: 0,
            view_mode,
            lang,
            startup_panels,
            startup_cwd: cli.cwd,
            config_path,
            themes_dir,
            clipboard_enabled: true,
            cursor_pos: (0.0, 0.0),
            rmb_pressed: false,
            rmb_press_pos: None,
            mouse_tracking: false,
            mods: winit::keyboard::ModifiersState::default(),
            needs_redraw: true,
            font_size,
            font_family,
            line_height,
            window_opacity,
            reduced_motion,
            reduced_transparency,
            show_help: false,
            show_settings: false,
            available_themes,
            available_fonts: Vec::new(),
            fonts_discovered: false,
            dragging_settings_slider: false,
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

    fn resize_gpu(&mut self, new_size: winit::dpi::PhysicalSize<u32>) {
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

    fn request_redraw_if_needed(&self) {
        if self.needs_redraw {
            if let Some(window) = &self.window {
                window.request_redraw();
            }
        }
    }

    fn render_frame(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        let dt = (now - self.last_frame).as_secs_f32().clamp(0.0001, 0.1);
        self.last_frame = now;

        let Some((animating, inertia_active)) =
            self.step_frame_workspace_state(now, dt, event_loop)
        else {
            return;
        };

        let active_toast = self.current_toast(now);

        let Some(gpu) = self.gpu.as_mut() else {
            return;
        };

        let viewport_w = gpu.config.width;
        let viewport_h = gpu.config.height;

        // Pass 1: Dynamically size textures & PTY grids, skip snapshot() for clean panels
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

            let (cols, rows) = compute_terminal_grid_with_line_height(
                target_w,
                target_h,
                self.font_size,
                self.line_height,
            );
            let style = PanelThemeStyle::from_theme(
                &self.active_theme,
                self.workspace.glass_density,
                self.font_family.as_deref(),
                self.line_height,
                self.window_opacity,
                self.reduced_transparency,
            );
            let style_hash = style.compute_hash();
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

            let visible_search_highlights = Self::visible_search_highlights_for_panel(
                self.search_open,
                &self.search_matches,
                self.search_active_idx,
                is_active,
                rows,
                display_offset,
            );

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
                    style_hash,
                    is_active,
                    tab_header_hash,
                    overlay_hash,
                ) || self
                    .cached_snapshots
                    .get(idx)
                    .and_then(|s| s.as_ref())
                    .is_none();

                if needs_render {
                    let snapshot = session_ref
                        .map(|s| s.snapshot_with_theme(&self.active_theme))
                        .unwrap_or_else(|| {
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
                            &self.active_theme,
                            self.workspace.glass_density,
                            self.font_size,
                            self.font_family.as_deref(),
                            self.line_height,
                            self.window_opacity,
                            self.reduced_transparency,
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

        // Pass 2: Acquire swapchain surface & render 3D beveled glass scene + HUD + overlays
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

        let settings_view = self.show_settings.then(|| SettingsPanelView {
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
        });

        let elapsed_secs = now.duration_since(self.start_time).as_secs_f32();
        if let Err(e) = gpu.scene_pass.render_scene(
            &gpu.device,
            &gpu.queue,
            &surface_view,
            &draw_items,
            &self.active_theme,
            self.window_opacity,
            self.reduced_transparency,
            &hud,
            elapsed_secs,
            self.show_help,
            self.context_menu.as_ref(),
            search_view.as_ref(),
            settings_view.as_ref(),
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
                self.resize_gpu(new_size);
            }
            WindowEvent::ModifiersChanged(mods) => {
                self.mods = mods.state();
                if !self.mods.control_key() && self.hovered_url.is_some() {
                    self.hovered_url = None;
                    self.needs_redraw = true;
                    self.request_redraw_if_needed();
                }
            }
            WindowEvent::Focused(false) => {
                self.mods = winit::keyboard::ModifiersState::default();
                self.rmb_pressed = false;
                self.rmb_press_pos = None;
                self.lmb_dragging_selection = false;
                self.dragging_settings_slider = false;
                self.hovered_url = None;
                self.layout_engine.rmb_drag_state = None;
            }
            WindowEvent::RedrawRequested => {
                self.render_frame(event_loop);
            }
            WindowEvent::KeyboardInput { event, .. } => {
                self.on_keyboard_event(&event, event_loop);
                self.request_redraw_if_needed();
            }
            WindowEvent::MouseInput { state, button, .. } => {
                self.on_mouse_button(button, state, event_loop);
                self.request_redraw_if_needed();
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.on_mouse_move((position.x as f32, position.y as f32));
                self.request_redraw_if_needed();
            }
            WindowEvent::MouseWheel { delta, .. } => {
                self.on_scroll(delta);
                self.request_redraw_if_needed();
            }
            WindowEvent::DroppedFile(path) => {
                let quoted = format!("{} ", shell_quote_path(&path));
                self.write_to_active_pty(quoted.as_bytes());
                self.needs_redraw = true;
                self.request_redraw_if_needed();
            }
            WindowEvent::Touch(touch) => {
                self.on_touch(touch, event_loop);
                self.request_redraw_if_needed();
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

fn main() {
    env_logger::Builder::from_default_env()
        .filter_level(log::LevelFilter::Info)
        .init();

    info!(
        "PRISM Terminal v{} — Real 2-Pass wgpu Vulkan + glyphon 0.5 Renderer",
        env!("CARGO_PKG_VERSION")
    );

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
        assert_eq!(app.active_theme.name, "omarchy-ice");
    }

    #[test]
    fn test_cli_theme_priority_and_config_resolution() {
        // 1. CLI --theme overrides config.active_theme
        let cli = CliArgs {
            theme: Some("amber-hud".to_string()),
            ..CliArgs::default()
        };
        let cfg = PrismConfig {
            active_theme: "obsidian-smoke".to_string(),
            ..PrismConfig::default()
        };
        let app = PrismTerminalApp::from_cli_and_config(cli, cfg, None);
        assert_eq!(app.active_theme.name, "amber-hud");
        assert_eq!(
            app.accent_rgb,
            rgb_u8_to_f32(app.active_theme.ui.glass_accent)
        );

        // 2. Without CLI --theme, config.active_theme is used
        let cfg = PrismConfig {
            active_theme: "high-contrast".to_string(),
            ..PrismConfig::default()
        };
        let app = PrismTerminalApp::from_cli_and_config(CliArgs::default(), cfg, None);
        assert_eq!(app.active_theme.name, "high-contrast");

        // 3. Unknown/empty theme falls back cleanly to omarchy-ice
        let cli = CliArgs {
            theme: Some("nonexistent-theme".to_string()),
            ..CliArgs::default()
        };
        let app = PrismTerminalApp::from_cli_and_config(cli, PrismConfig::default(), None);
        assert_eq!(app.active_theme.name, "omarchy-ice");
    }
}
