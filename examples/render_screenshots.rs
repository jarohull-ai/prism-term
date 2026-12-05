//! Generate 4 high-resolution Vulkan screenshots for PRISM Terminal marketing.
//! Renders at 1440×860, composites over a dark cyber-aurora wallpaper gradient.
//!
//! Run with: cargo run --example render_screenshots
//! Output: docs/screenshots/{orbit-3d,flip-3d,grid-mode,focus-help}.png

use prism_term::{
    accent_rgb_f32, HudInfo, Lang, LayoutEngine, PanelDrawItem, PanelHeaderInfo, PanelOverlay,
    PanelRenderer, ScenePass, TerminalCell, TerminalSnapshot, ThemeProfile, ViewMode,
};
use std::path::PathBuf;

const WIDTH: u32 = 1440;
const HEIGHT: u32 = 860;
const FONT_SIZE: f32 = 15.0;

struct ScreenshotContext {
    device: wgpu::Device,
    queue: wgpu::Queue,
    panel_renderer: PanelRenderer,
    scene_pass: ScenePass,
}

impl ScreenshotContext {
    fn new() -> Self {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::all(),
            ..Default::default()
        });

        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
        }))
        .or_else(|| {
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                compatible_surface: None,
                force_fallback_adapter: true,
            }))
        })
        .expect("wgpu adapter required");

        eprintln!(
            "[render_screenshots] Using GPU: {} ({:?})",
            adapter.get_info().name,
            adapter.get_info().backend
        );

        let (device, queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("screenshot_device"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::default(),
            },
            None,
        ))
        .expect("Failed to create wgpu device");

        let panel_renderer = PanelRenderer::new(&device, &queue);
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;

        let scene_pass = ScenePass::new(
            &device,
            &queue,
            format,
            panel_renderer.panel_bind_group_layout(),
            WIDTH,
            HEIGHT,
        )
        .expect("ScenePass creation failed");

        Self {
            device,
            queue,
            panel_renderer,
            scene_pass,
        }
    }

    fn render_screenshot(
        &mut self,
        filename: &str,
        view_mode: ViewMode,
        panels: &[TerminalSnapshot],
    ) -> std::io::Result<()> {
        // Create panel caches and render Pass 1
        let mut caches: Vec<_> = (0..panels.len())
            .map(|_| self.panel_renderer.create_cache(&self.device))
            .collect();

        let tab_titles = vec!["shell".to_string(), "logs".to_string()];
        let accent = accent_rgb_f32();
        let glass_density = 0.78_f32;
        let empty_overlay = PanelOverlay::default();

        let headers = [
            PanelHeaderInfo {
                display_label: "prism-term",
                git_branch: Some("main"),
                tab_titles: &tab_titles,
                active_tab: 0,
                accent_rgb: accent,
            },
            PanelHeaderInfo {
                display_label: "astra-2.0",
                git_branch: Some("glass-hud"),
                tab_titles: &tab_titles,
                active_tab: 0,
                accent_rgb: accent,
            },
            PanelHeaderInfo {
                display_label: "kernel-lab",
                git_branch: Some("rust-ipc"),
                tab_titles: &tab_titles,
                active_tab: 0,
                accent_rgb: accent,
            },
        ];

        // Pass 1: Render all panel textures
        let theme = ThemeProfile::default();
        for (idx, (cache, snapshot)) in caches.iter_mut().zip(panels.iter()).enumerate() {
            let header = headers.get(idx).unwrap_or(&headers[0]);
            let _ = self.panel_renderer.render_if_dirty(
                &self.device,
                &self.queue,
                cache,
                snapshot,
                header,
                &empty_overlay,
                &theme,
                glass_density,
                FONT_SIZE,
                None,
                1.33,
                0.95,
                false,
                idx == 0,
            );
        }

        // Set up layout
        let mut layout = LayoutEngine::new(panels.len(), view_mode);
        layout.set_viewport_size(WIDTH, HEIGHT);
        layout.update_targets(panels.len(), 0);

        // Converge animation
        for _ in 0..300 {
            if !layout.step(0.016) {
                break;
            }
        }
        layout.apply_front_snap(0);

        // Create target texture
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let target_tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("screenshot_target"),
            size: wgpu::Extent3d {
                width: WIDTH,
                height: HEIGHT,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let target_view = target_tex.create_view(&wgpu::TextureViewDescriptor::default());

        // Build draw items
        let draw_items: Vec<PanelDrawItem<'_>> = caches
            .iter()
            .enumerate()
            .map(|(idx, cache)| PanelDrawItem {
                transform: layout.transforms[idx],
                bind_group: &cache.bind_group,
                is_active: idx == 0,
            })
            .collect();

        let hud = HudInfo {
            view_mode,
            active_path: env!("CARGO_MANIFEST_DIR"),
            git_branch: Some("main"),
            glass_density,
            font_size: FONT_SIZE,
            accent_rgb: accent,
            toast: None,
            lang: Lang::En,
        };

        // Pass 2: Render 3D scene
        self.scene_pass
            .render_scene(
                &self.device,
                &self.queue,
                &target_view,
                &draw_items,
                &theme,
                theme.glass.window_opacity,
                theme.glass.reduced_transparency,
                &hud,
                1.25,
                false,
                None,
                None,
                None,
            )
            .expect("Pass 2 render failed");

        // Read pixels back
        self.write_png_composite(filename, &target_tex, WIDTH, HEIGHT)?;

        Ok(())
    }

    fn write_png_composite(
        &self,
        filename: &str,
        texture: &wgpu::Texture,
        width: u32,
        height: u32,
    ) -> std::io::Result<()> {
        // Read pixels from GPU
        let rgba = self.read_texture_rgba(texture, width, height);

        // Create wallpaper gradient (dark cyber-aurora: indigo/teal/cyan)
        let wallpaper = self.create_wallpaper_gradient(width, height);

        // Composite RGBA over wallpaper
        let mut composite = vec![0u8; (width * height * 4) as usize];
        for y in 0..height as usize {
            for x in 0..width as usize {
                let idx = (y * width as usize + x) * 4;
                let (wr, wg, wb, _) = (
                    wallpaper[idx] as f32,
                    wallpaper[idx + 1] as f32,
                    wallpaper[idx + 2] as f32,
                    255.0,
                );

                // Premultiplied RGBA from GPU
                let (r, g, b, a) = (
                    rgba[idx] as f32,
                    rgba[idx + 1] as f32,
                    rgba[idx + 2] as f32,
                    rgba[idx + 3] as f32 / 255.0,
                );

                // Over blend: out = src + dst * (1 - alpha)
                composite[idx] = ((r + wr * (1.0 - a)).min(255.0)) as u8;
                composite[idx + 1] = ((g + wg * (1.0 - a)).min(255.0)) as u8;
                composite[idx + 2] = ((b + wb * (1.0 - a)).min(255.0)) as u8;
                composite[idx + 3] = 255;
            }
        }

        // Write PNG
        std::fs::create_dir_all("docs/screenshots")?;
        let path = format!("docs/screenshots/{}", filename);

        let file = std::fs::File::create(&path)?;
        let mut encoder = png::Encoder::new(file, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&composite)?;
        writer.finish()?;

        let file_size = std::fs::metadata(&path)?.len();
        eprintln!(
            "[render_screenshots] Wrote {}: {} bytes ({:.1} KB)",
            path,
            file_size,
            file_size as f64 / 1024.0
        );

        Ok(())
    }

    fn read_texture_rgba(&self, texture: &wgpu::Texture, width: u32, height: u32) -> Vec<u8> {
        let bytes_per_pixel = 4u32;
        let unpadded_bytes_per_row = width * bytes_per_pixel;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded_bytes_per_row = unpadded_bytes_per_row.div_ceil(align) * align;
        let buffer_size = (padded_bytes_per_row * height) as u64;

        let staging_buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("screenshot_readback"),
            size: buffer_size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("screenshot_readback_encoder"),
            });

        encoder.copy_texture_to_buffer(
            wgpu::ImageCopyTexture {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::ImageCopyBuffer {
                buffer: &staging_buffer,
                layout: wgpu::ImageDataLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_bytes_per_row),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );

        self.queue.submit(std::iter::once(encoder.finish()));

        let slice = staging_buffer.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        self.device.poll(wgpu::Maintain::Wait);
        rx.recv()
            .expect("readback channel closed")
            .expect("failed to map readback buffer");

        let mapped = slice.get_mapped_range();
        let mut result = vec![0u8; (width * height * 4) as usize];

        for y in 0..height as usize {
            let row_start = y * padded_bytes_per_row as usize;
            let src_row = &mapped[row_start..row_start + (width * bytes_per_pixel) as usize];
            let dst_row = &mut result[y * (width as usize) * 4..(y + 1) * (width as usize) * 4];
            dst_row.copy_from_slice(src_row);
        }

        drop(mapped);
        staging_buffer.unmap();

        result
    }

    fn create_wallpaper_gradient(&self, width: u32, height: u32) -> Vec<u8> {
        let mut pixels = vec![0u8; (width * height * 4) as usize];

        for y in 0..height as usize {
            for x in 0..width as usize {
                let idx = (y * width as usize + x) * 4;

                // Cyber-aurora gradient: deep midnight indigo -> teal -> cyan with soft bokeh
                let fx = (x as f32 / width as f32).clamp(0.0, 1.0);
                let fy = (y as f32 / height as f32).clamp(0.0, 1.0);

                // Add some bokeh blobs (soft circular gradients)
                let bokeh1 = (-((fx - 0.3).powi(2) + (fy - 0.2).powi(2)) * 8.0).exp();
                let bokeh2 = (-((fx - 0.7).powi(2) + (fy - 0.8).powi(2)) * 6.0).exp();
                let bokeh3 = (-((fx - 0.5).powi(2) + (fy - 0.5).powi(2)) * 10.0).exp();

                // Base gradient: indigo -> teal -> cyan
                let r = (20.0 + bokeh1 * 60.0 + bokeh2 * 40.0) as u8;
                let g = (25.0 + fx * 60.0 + bokeh2 * 50.0 + bokeh3 * 40.0) as u8;
                let b = (45.0 + fx * 100.0 + fy * 80.0 + bokeh1 * 80.0 + bokeh3 * 60.0) as u8;

                pixels[idx] = r;
                pixels[idx + 1] = g;
                pixels[idx + 2] = b;
                pixels[idx + 3] = 255;
            }
        }

        pixels
    }
}

fn make_snapshot(label: &str, branch: &str, cwd: &str, generation: u64) -> TerminalSnapshot {
    let outputs = match label {
        "prism-term" => vec![
            "$ cargo test --all-targets",
            "   Compiling prism-term v0.3.0",
            "    Finished `test` profile [unoptimized + debuginfo]",
            "",
            "running 98 tests",
            "test gpu_pipeline::test_gpu_2pass_offscreen_render ... ok",
            "test layout::test_animation_step ... ok",
            "test mesh::test_build_beveled_slab ... ok",
            "test i18n::test_lang_parse_loose ... ok",
            "test input::test_key_bindings ... ok",
            "test panel::test_panel_resize ... ok",
            "test render::test_text_metrics ... ok",
            "",
            "test result: ok. 98 passed; 0 failed",
        ],
        "astra-2.0" => vec![
            "$ git status",
            "On branch glass-hud",
            "Your branch is up to date with 'origin/glass-hud'.",
            "",
            "nothing to commit, working tree clean",
            "",
            "$ git log --oneline -3",
            "a7c2f1e (HEAD -> glass-hud) HUD pill animations",
            "b3d9e2c Context menu picker",
            "c5f1a8b Glass thickness control",
        ],
        _ => vec![
            "$ htop",
            "PID  USER      PR NI    VIRT   RES  COMMAND",
            "1    root      20  0  28.6M  3.5M /sbin/init",
            "1234 dev       20  0 2.1G  450M /usr/bin/prism-term",
            "5678 dev       20  0 1.2G  280M cargo test",
            "",
            "Tasks: 42 running  CPU: 12.5%  Mem: 2.1G / 15.8G",
            "",
        ],
    };

    let mut lines = Vec::new();

    for (row_i, text) in outputs.iter().enumerate() {
        let mut row = Vec::new();
        for (col_i, ch) in text.chars().enumerate() {
            let (fg, bg) = if text.starts_with('$') && col_i < 2 {
                // Prompt
                ((80, 200, 100), (0, 0, 0))
            } else if text.contains("test result") || text.contains("ok.") {
                // Test results - green
                ((100, 240, 100), (0, 0, 0))
            } else if text.contains("running") || text.contains("Compiling") {
                // Status - cyan
                ((120, 230, 255), (0, 0, 0))
            } else if text.contains("branch") || text.contains("on branch") {
                // Git info - magenta
                ((220, 150, 255), (0, 0, 0))
            } else if text.contains("COMMAND") || text.contains("prism") {
                // Header/process - yellow
                ((255, 200, 50), (0, 0, 0))
            } else if row_i == 0 && col_i < 15 {
                // Label highlight
                ((50, 150, 255), (10, 40, 70))
            } else {
                // Normal text
                ((200, 200, 200), (0, 0, 0))
            };

            row.push(TerminalCell { ch, fg, bg });
        }
        lines.push(row);
    }

    TerminalSnapshot {
        lines,
        cursor: (0, (outputs.len().saturating_sub(1)) as u16),
        cursor_visible: true,
        title: format!("{} - {}", label, branch),
        cwd: PathBuf::from(cwd),
        git_branch: Some(branch.to_string()),
        mouse_tracking: false,
        generation,
        display_offset: 0,
        history_size: 50,
        bell_count: 0,
    }
}

fn main() -> std::io::Result<()> {
    env_logger::init();

    eprintln!("[render_screenshots] Initializing PRISM Terminal screenshot generator...");
    eprintln!("[render_screenshots] Target: 1440x860 PNG with cyber-aurora wallpaper composite");

    let mut ctx = ScreenshotContext::new();

    let cwd = env!("CARGO_MANIFEST_DIR");

    // Create 3 test snapshots
    let snapshot1 = make_snapshot("prism-term", "main", cwd, 1);
    let snapshot2 = make_snapshot("astra-2.0", "glass-hud", cwd, 2);
    let snapshot3 = make_snapshot("kernel-lab", "rust-ipc", cwd, 3);

    let snapshots = vec![snapshot1, snapshot2, snapshot3];

    eprintln!("[render_screenshots] Rendering: Orbit3D mode...");
    ctx.render_screenshot("orbit-3d.png", ViewMode::Orbit3D, &snapshots)?;

    eprintln!("[render_screenshots] Rendering: Flip3D mode...");
    ctx.render_screenshot("flip-3d.png", ViewMode::Flip3D, &snapshots)?;

    eprintln!("[render_screenshots] Rendering: Grid mode...");
    ctx.render_screenshot("grid-mode.png", ViewMode::Grid, &snapshots)?;

    eprintln!("[render_screenshots] Rendering: Focus mode (1280x720)...");
    // For Focus mode, need 1280x720 render
    let focus_width = 1280u32;
    let focus_height = 720u32;

    // Recreate scene_pass for different resolution
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let mut scene_pass_focus = ScenePass::new(
        &ctx.device,
        &ctx.queue,
        format,
        ctx.panel_renderer.panel_bind_group_layout(),
        focus_width,
        focus_height,
    )
    .expect("ScenePass focus creation failed");

    let mut cache = ctx.panel_renderer.create_cache(&ctx.device);
    cache.ensure_size(
        &ctx.device,
        ctx.panel_renderer.panel_bind_group_layout(),
        ctx.panel_renderer.panel_sampler(),
        focus_width,
        focus_height,
    );

    let tab_titles = vec!["shell".to_string(), "logs".to_string()];
    let accent = accent_rgb_f32();
    let glass_density = 0.78_f32;

    let header = PanelHeaderInfo {
        display_label: "prism-term",
        git_branch: Some("main"),
        tab_titles: &tab_titles,
        active_tab: 0,
        accent_rgb: accent,
    };

    let theme = ThemeProfile::default();
    let empty_overlay = PanelOverlay::default();
    ctx.panel_renderer
        .render_if_dirty(
            &ctx.device,
            &ctx.queue,
            &mut cache,
            &snapshots[0],
            &header,
            &empty_overlay,
            &theme,
            glass_density,
            FONT_SIZE,
            None,
            1.33,
            0.95,
            false,
            true,
        )
        .expect("Focus panel render failed");

    let mut layout = LayoutEngine::new(1, ViewMode::Focus);
    layout.set_viewport_size(focus_width, focus_height);
    layout.update_targets(1, 0);
    for _ in 0..300 {
        if !layout.step(0.016) {
            break;
        }
    }
    layout.apply_front_snap(0);

    let focus_target_tex = ctx.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("screenshot_focus_target"),
        size: wgpu::Extent3d {
            width: focus_width,
            height: focus_height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let focus_target_view = focus_target_tex.create_view(&wgpu::TextureViewDescriptor::default());

    let draw_items = vec![PanelDrawItem {
        transform: layout.transforms[0],
        bind_group: &cache.bind_group,
        is_active: true,
    }];

    let hud = HudInfo {
        view_mode: ViewMode::Focus,
        active_path: env!("CARGO_MANIFEST_DIR"),
        git_branch: Some("main"),
        glass_density,
        font_size: FONT_SIZE,
        accent_rgb: accent,
        toast: Some("F12: Help Modal"),
        lang: Lang::En,
    };

    scene_pass_focus
        .render_scene(
            &ctx.device,
            &ctx.queue,
            &focus_target_view,
            &draw_items,
            &theme,
            theme.glass.window_opacity,
            theme.glass.reduced_transparency,
            &hud,
            2.0,
            true,
            None,
            None,
            None,
        )
        .expect("Focus pass 2 render failed");

    ctx.write_png_composite(
        "focus-help.png",
        &focus_target_tex,
        focus_width,
        focus_height,
    )?;

    eprintln!("[render_screenshots] ✓ All 4 screenshots generated successfully!");
    eprintln!("[render_screenshots] Output: docs/screenshots/{{orbit-3d,flip-3d,grid-mode,focus-help}}.png");

    Ok(())
}
