//! Real GPU End-to-End Integration Test for PRISM 2-Pass Vulkan Renderer
//! Compiles both WGSL shaders, renders Pass 1 (glyphon 0.5 + 2D quads) into 3 panel caches,
//! renders Pass 2 (3D beveled glass slabs in Orbit3D + bottom HUD) into a 640x480 offscreen target,
//! reads pixels back to CPU, and asserts non-zero rendered output with zero validation errors.

use prism_term::panel_pass::{PANEL_TEX_HEIGHT, PANEL_TEX_WIDTH};
use prism_term::{
    accent_rgb_f32, compute_terminal_grid, compute_terminal_grid_with_line_height,
    context_menu_rect, pick_context_menu_item, rgb_u8_to_f32, ContextMenuAction, ContextMenuView,
    GridPoint, HudAction, HudInfo, Lang, LayoutEngine, PanelDrawItem, PanelHeaderInfo,
    PanelOverlay, PanelRenderer, PanelThemeStyle, ScenePass, SearchBarView, SettingsPanelView,
    TerminalCell, TerminalSnapshot, TextSelection, ThemeProfile, ViewMode, BUILTIN_THEME_NAMES,
};
use std::path::PathBuf;

fn readback_pixel_stats(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    target_tex: &wgpu::Texture,
    width: u32,
    height: u32,
) -> (usize, usize, u64) {
    let bytes_per_pixel = 4u32;
    let unpadded_bytes_per_row = width * bytes_per_pixel;
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let padded_bytes_per_row = unpadded_bytes_per_row.div_ceil(align) * align;
    let buffer_size = (padded_bytes_per_row * height) as u64;

    let staging_buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("offscreen_readback_buffer"),
        size: buffer_size,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });

    let mut copy_encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("offscreen_readback_encoder"),
    });
    copy_encoder.copy_texture_to_buffer(
        wgpu::ImageCopyTexture {
            texture: target_tex,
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
    queue.submit(std::iter::once(copy_encoder.finish()));

    let slice = staging_buffer.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.send(res);
    });
    device.poll(wgpu::Maintain::Wait);
    rx.recv()
        .expect("map_async callback channel closed")
        .expect("Failed to map readback buffer");

    let mapped = slice.get_mapped_range();
    let mut non_zero_pixels = 0usize;
    let mut bright_pixels = 0usize;
    let mut fnv_hash = 0xcbf29ce484222325_u64;
    for y in 0..height as usize {
        let row_start = y * padded_bytes_per_row as usize;
        let row = &mapped[row_start..row_start + (width * bytes_per_pixel) as usize];
        for px in row.as_chunks::<4>().0 {
            if px[0] > 0 || px[1] > 0 || px[2] > 0 || px[3] > 0 {
                non_zero_pixels += 1;
            }
            if px[0] > 100 || px[1] > 100 || px[2] > 100 {
                bright_pixels += 1;
            }
            for &b in px {
                fnv_hash ^= b as u64;
                fnv_hash = fnv_hash.wrapping_mul(0x100000001b3);
            }
        }
    }
    drop(mapped);
    staging_buffer.unmap();
    (non_zero_pixels, bright_pixels, fnv_hash)
}

fn make_test_snapshot(label: &str, generation: u64) -> TerminalSnapshot {
    let text_lines = [
        format!("PRISM_GPU_OK :: {} :: Vulkan 2-Pass Live", label),
        "Zażółć gęślą jaźń — UTF-8 Polish diacritics OK".to_string(),
        "$ cargo test --all-targets  [PASS]".to_string(),
    ];

    let mut lines = Vec::new();
    for (row_i, text) in text_lines.iter().enumerate() {
        let mut row = Vec::new();
        for (col_i, ch) in text.chars().enumerate() {
            let fg = match row_i {
                0 => (120, 230, 255),
                1 => (235, 245, 255),
                _ => (110, 255, 160),
            };
            let bg = if row_i == 0 && col_i < 12 {
                (20, 75, 110)
            } else {
                (0, 0, 0)
            };
            row.push(TerminalCell { ch, fg, bg });
        }
        lines.push(row);
    }

    TerminalSnapshot {
        lines,
        cursor: (12, 2),
        cursor_visible: true,
        title: format!("PRISM {}", label),
        cwd: PathBuf::from(env!("CARGO_MANIFEST_DIR")),
        git_branch: Some("main".to_string()),
        mouse_tracking: false,
        generation,
        display_offset: 0,
        history_size: 0,
        bell_count: 0,
    }
}

#[test]
fn test_gpu_2pass_offscreen_render() {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::all(),
        ..Default::default()
    });

    // Prefer a real GPU (for example RX 9060 XT). Headless CI has only Mesa Lavapipe,
    // which wgpu exposes when force_fallback_adapter is true.
    let hardware = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface: None,
        force_fallback_adapter: false,
    }));
    let adapter = if let Some(adapter) = hardware {
        adapter
    } else {
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: None,
            force_fallback_adapter: true,
        }))
        .expect(
            "A hardware GPU or software Vulkan ICD (Mesa Lavapipe) is required for the GPU 2-pass test",
        )
    };
    let adapter_kind = match adapter.get_info().device_type {
        wgpu::DeviceType::DiscreteGpu | wgpu::DeviceType::IntegratedGpu => "hardware",
        wgpu::DeviceType::Cpu => "software",
        wgpu::DeviceType::VirtualGpu => "virtual",
        wgpu::DeviceType::Other => "other",
    };

    eprintln!(
        "[test_gpu_2pass_offscreen_render] Using {} adapter: {} ({:?})",
        adapter_kind,
        adapter.get_info().name,
        adapter.get_info().backend
    );

    let (device, queue) = pollster::block_on(adapter.request_device(
        &wgpu::DeviceDescriptor {
            label: Some("prism_test_device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default(),
        },
        None,
    ))
    .expect("Failed to create wgpu device");

    device.push_error_scope(wgpu::ErrorFilter::Validation);

    const WIDTH: u32 = 640;
    const HEIGHT: u32 = 480;
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;

    // Build BOTH Pass 1 (PanelRenderer) and Pass 2 (ScenePass)
    let mut panel_renderer = PanelRenderer::new(&device, &queue);
    let mut scene_pass = ScenePass::new(
        &device,
        &queue,
        format,
        panel_renderer.panel_bind_group_layout(),
        WIDTH,
        HEIGHT,
    )
    .expect("ScenePass creation should succeed");

    // Create 3 panels + caches
    let mut caches = [
        panel_renderer.create_cache(&device),
        panel_renderer.create_cache(&device),
        panel_renderer.create_cache(&device),
    ];

    let accent = accent_rgb_f32();
    let theme = ThemeProfile::default();
    let tab_titles = vec!["shell".to_string(), "logs".to_string()];
    let labels = ["prism-term", "Work", "home"];
    let glass_density = 0.78_f32;
    let style = PanelThemeStyle::from_theme(&theme, glass_density, None, 1.33, 0.95, false);
    let style_hash = style.compute_hash();

    // Pass 1: render all 3 panels containing "PRISM_GPU_OK"
    let empty_overlay = PanelOverlay::default();
    for (idx, cache) in caches.iter_mut().enumerate() {
        let snapshot = make_test_snapshot(labels[idx], (idx + 1) as u64);
        let header = PanelHeaderInfo {
            display_label: labels[idx],
            git_branch: Some("main"),
            tab_titles: &tab_titles,
            active_tab: 0,
            accent_rgb: accent,
        };

        let rendered_first = panel_renderer
            .render_if_dirty(
                &device,
                &queue,
                cache,
                &snapshot,
                &header,
                &empty_overlay,
                &theme,
                glass_density,
                15.0,
                None,
                1.33,
                0.95,
                false,
                idx == 0,
            )
            .expect("Pass 1 initial render should succeed");
        assert!(rendered_first, "Panel {} should render on first pass", idx);

        // Verify pre-snapshot needs_rerender skips clean panel
        let (cw, ch) = cache.size();
        assert!(
            !cache.needs_rerender(
                snapshot.generation,
                snapshot.display_offset,
                cw,
                ch,
                15.0,
                style_hash,
                idx == 0,
                header.compute_hash(),
                empty_overlay.compute_hash(),
            ),
            "needs_rerender must return false for clean panel {}",
            idx
        );

        // Verify dirty tracking skips clean panel
        let rendered_second = panel_renderer
            .render_if_dirty(
                &device,
                &queue,
                cache,
                &snapshot,
                &header,
                &empty_overlay,
                &theme,
                glass_density,
                15.0,
                None,
                1.33,
                0.95,
                false,
                idx == 0,
            )
            .expect("Pass 1 clean check should succeed");
        assert!(
            !rendered_second,
            "Idle panel {} must skip Pass 1 when clean",
            idx
        );
    }

    // Converge 3-panel Orbit3D layout
    let mut layout = LayoutEngine::new(3, ViewMode::Orbit3D);
    layout.update_targets(3, 0);
    for _ in 0..180 {
        if !layout.step(0.016) {
            break;
        }
    }
    layout.apply_front_snap(0);

    // Offscreen 640x480 target texture
    let target_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("offscreen_scene_target"),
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
        view_mode: ViewMode::Orbit3D,
        active_path: env!("CARGO_MANIFEST_DIR"),
        git_branch: Some("main"),
        glass_density,
        font_size: 15.0,
        accent_rgb: accent,
        toast: None,
        lang: Lang::En,
    };

    // Pass 2: render all 3 panels in Orbit3D + clickable bottom HUD
    scene_pass
        .render_scene(
            &device,
            &queue,
            &target_view,
            &draw_items,
            &theme,
            0.95,
            false,
            &hud,
            1.25,
            false,
            None,
            None,
            None,
        )
        .expect("Pass 2 Orbit3D render_scene should succeed");

    let (non_zero_pixels, bright_pixels, ice_hash) =
        readback_pixel_stats(&device, &queue, &target_tex, WIDTH, HEIGHT);

    eprintln!(
        "[test_gpu_2pass_offscreen_render] Orbit3D 640x480 PASS: non_zero_pixels={}/{} ({:.1}%), bright_glyph_bevel_pixels={}",
        non_zero_pixels,
        WIDTH * HEIGHT,
        (non_zero_pixels as f64) * 100.0 / ((WIDTH * HEIGHT) as f64),
        bright_pixels
    );

    assert!(
        non_zero_pixels > 10_000,
        "Expected >10,000 non-zero rendered pixels in 640x480 frame, got {}",
        non_zero_pixels
    );
    assert!(
        bright_pixels > 200,
        "Expected bright rendered glyph/bevel/HUD pixels (>200), got {}",
        bright_pixels
    );

    // === Part 2: Real Focus Mode + dynamic ensure_size(1280, 720) + font_size=20.0 + HUD pills + Help modal ===
    const FOCUS_W: u32 = 1280;
    const FOCUS_H: u32 = 720;
    const FOCUS_FONT_SIZE: f32 = 20.0;

    let (focus_cols, focus_rows) = compute_terminal_grid(FOCUS_W, FOCUS_H, FOCUS_FONT_SIZE);
    assert!(focus_cols >= 80 && focus_rows >= 20);

    // Resize active panel's Pass 1 offscreen texture to 1280x720 and re-render with font_size=20.0
    caches[0].ensure_size(
        &device,
        panel_renderer.panel_bind_group_layout(),
        panel_renderer.panel_sampler(),
        FOCUS_W,
        FOCUS_H,
    );
    assert_eq!(caches[0].size(), (FOCUS_W, FOCUS_H));

    let mut focus_snapshot = make_test_snapshot("prism-focus", 99);
    // Populate scrollback fields so the translucent glass scrollbar renders in Pass 1
    focus_snapshot.history_size = 80;
    focus_snapshot.display_offset = 24;

    let focus_header = PanelHeaderInfo {
        display_label: "prism-term",
        git_branch: Some("main"),
        tab_titles: &tab_titles,
        active_tab: 0,
        accent_rgb: accent,
    };

    let sel = TextSelection::new(GridPoint::new(0, 0), GridPoint::new(1, 12), false);
    let search_highlights = [
        (0usize, 0usize, 11usize, true),
        (2usize, 2usize, 6usize, false),
    ];
    let tab_activity = [false, true];
    let rich_overlay = PanelOverlay {
        selection: Some(&sel),
        search_highlights: &search_highlights,
        hovered_url: Some((1, 0, 18)),
        tab_activity: &tab_activity,
        panel_has_activity: true,
    };

    let rendered_focus_p1 = panel_renderer
        .render_if_dirty(
            &device,
            &queue,
            &mut caches[0],
            &focus_snapshot,
            &focus_header,
            &rich_overlay,
            &theme,
            glass_density,
            FOCUS_FONT_SIZE,
            None,
            1.33,
            0.95,
            false,
            true,
        )
        .expect("Pass 1 Focus render with overlays+scrollbar at 1280x720 font=20px should succeed");
    assert!(
        rendered_focus_p1,
        "Active panel must re-render after ensure_size(1280, 720) and overlays"
    );

    // Also render inactive panel with panel_has_activity=true so inactive header dot path runs on GPU
    let inactive_snap = make_test_snapshot("Work", 42);
    let inactive_header = PanelHeaderInfo {
        display_label: "Work",
        git_branch: Some("main"),
        tab_titles: &tab_titles,
        active_tab: 0,
        accent_rgb: accent,
    };
    let inactive_overlay = PanelOverlay {
        selection: None,
        search_highlights: &[],
        hovered_url: None,
        tab_activity: &tab_activity,
        panel_has_activity: true,
    };
    assert!(panel_renderer
        .render_if_dirty(
            &device,
            &queue,
            &mut caches[1],
            &inactive_snap,
            &inactive_header,
            &inactive_overlay,
            &theme,
            glass_density,
            15.0,
            None,
            1.33,
            0.95,
            false,
            false,
        )
        .expect("Pass 1 inactive panel activity render should succeed"));

    // Changing only font_size again must mark panel dirty
    let rendered_font_dirty = panel_renderer
        .render_if_dirty(
            &device,
            &queue,
            &mut caches[0],
            &focus_snapshot,
            &focus_header,
            &rich_overlay,
            &theme,
            glass_density,
            21.5,
            None,
            1.33,
            0.95,
            false,
            true,
        )
        .expect("Pass 1 font change dirty re-render should succeed");
    assert!(
        rendered_font_dirty,
        "Changing font_size must trigger Pass 1 re-render"
    );

    // Verify CellMetrics from PanelRenderer match expected dimensions
    let metrics = panel_renderer.cell_metrics(FOCUS_FONT_SIZE);
    assert!(metrics.cell_width > 5.0 && metrics.line_height > 15.0);

    // Resize ScenePass and converge Focus layout for 1280x720
    scene_pass.resize(&device, &queue, FOCUS_W, FOCUS_H);

    // Verify all 9 localized HUD pills are clickable and non-overlapping across all 5 languages at 1280x720
    for lang in [Lang::En, Lang::Pl, Lang::De, Lang::Es, Lang::Fr] {
        let hud_buttons = ScenePass::hud_buttons_for_viewport(FOCUS_W, FOCUS_H, lang);
        assert_eq!(hud_buttons.len(), 9);
        for pair in hud_buttons.windows(2) {
            assert!(
                pair[0].x + pair[0].w < pair[1].x,
                "HUD pills in {:?} must not overlap: {:?} vs {:?}",
                lang,
                pair[0],
                pair[1]
            );
        }
        for btn in &hud_buttons {
            assert_eq!(
                scene_pass.pick_hud_button(lang, btn.x + btn.w * 0.5, btn.y + btn.h * 0.5),
                Some(btn.action)
            );
        }
        assert_eq!(
            scene_pass.pick_hud_button(
                lang,
                hud_buttons[6].x + hud_buttons[6].w * 0.5,
                hud_buttons[6].y + hud_buttons[6].h * 0.5,
            ),
            Some(HudAction::CycleLanguage)
        );
        assert_eq!(
            scene_pass.pick_hud_button(
                lang,
                hud_buttons[7].x + hud_buttons[7].w * 0.5,
                hud_buttons[7].y + hud_buttons[7].h * 0.5,
            ),
            Some(HudAction::ToggleHelp)
        );
        assert_eq!(
            scene_pass.pick_hud_button(
                lang,
                hud_buttons[8].x + hud_buttons[8].w * 0.5,
                hud_buttons[8].y + hud_buttons[8].h * 0.5,
            ),
            Some(HudAction::ToggleSettings)
        );
    }

    layout.set_viewport_size(FOCUS_W, FOCUS_H);
    layout.view_mode = ViewMode::Focus;
    layout.update_targets(3, 0);
    for _ in 0..240 {
        if !layout.step(0.016) {
            break;
        }
    }
    layout.apply_front_snap(0);

    let focus_target_tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("offscreen_focus_help_target"),
        size: wgpu::Extent3d {
            width: FOCUS_W,
            height: FOCUS_H,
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

    let focus_draw_items: Vec<PanelDrawItem<'_>> = caches
        .iter()
        .enumerate()
        .map(|(idx, cache)| PanelDrawItem {
            transform: layout.transforms[idx],
            bind_group: &cache.bind_group,
            is_active: idx == 0,
        })
        .collect();

    let focus_hud = HudInfo {
        view_mode: ViewMode::Focus,
        active_path: env!("CARGO_MANIFEST_DIR"),
        git_branch: Some("main"),
        glass_density,
        font_size: FOCUS_FONT_SIZE,
        accent_rgb: accent,
        toast: Some("Schriftart: 20.0px"),
        lang: Lang::De,
    };

    let ctx_menu = ContextMenuView {
        x: 420.0,
        y: 220.0,
        hovered_idx: Some(2),
    };
    let (cmx, cmy, cmw, cmh) =
        context_menu_rect(ctx_menu.x, ctx_menu.y, FOCUS_W, FOCUS_H, Lang::De);
    assert!(cmx + cmw <= FOCUS_W as f32 && cmy + cmh <= FOCUS_H as f32);
    assert_eq!(
        pick_context_menu_item(
            &ctx_menu,
            FOCUS_W,
            FOCUS_H,
            Lang::De,
            cmx + 20.0,
            cmy + 16.0
        ),
        Some(ContextMenuAction::Copy)
    );

    let search_bar = SearchBarView {
        query: "PRISM_GPU_OK",
        match_count: 12,
        active_match: 2,
    };

    scene_pass
        .render_scene(
            &device,
            &queue,
            &focus_target_view,
            &focus_draw_items,
            &theme,
            0.95,
            false,
            &focus_hud,
            2.5,
            true,
            Some(&ctx_menu),
            Some(&search_bar),
            None,
        )
        .expect("Pass 2 Focus + i18n HUD + Help + Context Menu + Search Bar should succeed");

    let (focus_non_zero, focus_bright, _) =
        readback_pixel_stats(&device, &queue, &focus_target_tex, FOCUS_W, FOCUS_H);

    eprintln!(
        "[test_gpu_2pass_offscreen_render] Focus+Help 1280x720 PASS: non_zero_pixels={}/{} ({:.1}%), bright_pixels={}",
        focus_non_zero,
        FOCUS_W * FOCUS_H,
        (focus_non_zero as f64) * 100.0 / ((FOCUS_W * FOCUS_H) as f64),
        focus_bright
    );

    assert!(
        focus_non_zero > 500_000,
        "Expected Focus 1280x720 + Help modal frame to fill >500,000 non-zero pixels, got {}",
        focus_non_zero
    );
    assert!(
        focus_bright > 1_000,
        "Expected >1,000 bright glyph/HUD/Help modal pixels in Focus frame, got {}",
        focus_bright
    );

    // === Part 3: Multi-Theme Vulkan Render Verification (amber-hud + high-contrast) ===
    caches[0].ensure_size(
        &device,
        panel_renderer.panel_bind_group_layout(),
        panel_renderer.panel_sampler(),
        PANEL_TEX_WIDTH,
        PANEL_TEX_HEIGHT,
    );
    scene_pass.resize(&device, &queue, WIDTH, HEIGHT);
    layout.set_viewport_size(WIDTH, HEIGHT);
    layout.view_mode = ViewMode::Orbit3D;
    layout.update_targets(3, 0);
    for _ in 0..180 {
        if !layout.step(0.016) {
            break;
        }
    }
    layout.apply_front_snap(0);

    // 3A. Render `amber-hud` preset with line_height = 1.5 and font_family = Some("DejaVu Sans Mono")
    let amber_theme = ThemeProfile::builtin("amber-hud").expect("amber-hud preset");
    let amber_accent = rgb_u8_to_f32(amber_theme.ui.glass_accent);
    let (amber_cols, amber_rows) =
        compute_terminal_grid_with_line_height(PANEL_TEX_WIDTH, PANEL_TEX_HEIGHT, 15.0, 1.5);
    assert!(amber_cols >= 80 && amber_rows >= 20);
    let amber_metrics = panel_renderer.cell_metrics_for(15.0, Some("DejaVu Sans Mono"), 1.5);
    assert!(amber_metrics.line_height >= 22.0);

    for (idx, cache) in caches.iter_mut().enumerate() {
        let snapshot = make_test_snapshot(labels[idx], (200 + idx) as u64);
        let header = PanelHeaderInfo {
            display_label: labels[idx],
            git_branch: Some("main"),
            tab_titles: &tab_titles,
            active_tab: 0,
            accent_rgb: amber_accent,
        };
        let rendered = panel_renderer
            .render_if_dirty(
                &device,
                &queue,
                cache,
                &snapshot,
                &header,
                &empty_overlay,
                &amber_theme,
                amber_theme.glass.glass_density,
                15.0,
                Some("DejaVu Sans Mono"),
                1.5,
                amber_theme.glass.window_opacity,
                amber_theme.glass.reduced_transparency,
                idx == 0,
            )
            .expect("Pass 1 amber-hud render should succeed");
        assert!(
            rendered,
            "Panel {} must re-render when switching to amber-hud + line_height=1.5",
            idx
        );
    }

    let amber_draw_items: Vec<PanelDrawItem<'_>> = caches
        .iter()
        .enumerate()
        .map(|(idx, cache)| PanelDrawItem {
            transform: layout.transforms[idx],
            bind_group: &cache.bind_group,
            is_active: idx == 0,
        })
        .collect();
    let amber_hud = HudInfo {
        view_mode: ViewMode::Orbit3D,
        active_path: env!("CARGO_MANIFEST_DIR"),
        git_branch: Some("main"),
        glass_density: amber_theme.glass.glass_density,
        font_size: 15.0,
        accent_rgb: amber_accent,
        toast: Some("Theme: Amber HUD"),
        lang: Lang::En,
    };
    scene_pass
        .render_scene(
            &device,
            &queue,
            &target_view,
            &amber_draw_items,
            &amber_theme,
            amber_theme.glass.window_opacity,
            amber_theme.glass.reduced_transparency,
            &amber_hud,
            1.25,
            false,
            None,
            None,
            None,
        )
        .expect("Pass 2 amber-hud Orbit3D render_scene should succeed");

    let (amber_non_zero, amber_bright, amber_hash) =
        readback_pixel_stats(&device, &queue, &target_tex, WIDTH, HEIGHT);
    eprintln!(
        "[test_gpu_2pass_offscreen_render] Amber HUD (lh=1.5, DejaVu Sans Mono) 640x480 PASS: non_zero={}/{}, bright={}, hash=0x{:016x}",
        amber_non_zero,
        WIDTH * HEIGHT,
        amber_bright,
        amber_hash
    );
    assert!(amber_non_zero > 10_000);
    assert!(amber_bright > 200);
    assert_ne!(
        amber_hash, ice_hash,
        "amber-hud frame must produce distinct pixels from omarchy-ice"
    );

    // 3B. Render `high-contrast` preset with reduced_transparency = true, window_opacity = 0.90
    let hc_theme = ThemeProfile::builtin("high-contrast").expect("high-contrast preset");
    let hc_accent = rgb_u8_to_f32(hc_theme.ui.glass_accent);
    for (idx, cache) in caches.iter_mut().enumerate() {
        let snapshot = make_test_snapshot(labels[idx], (300 + idx) as u64);
        let header = PanelHeaderInfo {
            display_label: labels[idx],
            git_branch: Some("main"),
            tab_titles: &tab_titles,
            active_tab: 0,
            accent_rgb: hc_accent,
        };
        let rendered = panel_renderer
            .render_if_dirty(
                &device,
                &queue,
                cache,
                &snapshot,
                &header,
                &empty_overlay,
                &hc_theme,
                hc_theme.glass.glass_density,
                15.0,
                None,
                1.33,
                0.90,
                true,
                idx == 0,
            )
            .expect("Pass 1 high-contrast render should succeed");
        assert!(
            rendered,
            "Panel {} must re-render when switching to high-contrast",
            idx
        );
    }

    let hc_draw_items: Vec<PanelDrawItem<'_>> = caches
        .iter()
        .enumerate()
        .map(|(idx, cache)| PanelDrawItem {
            transform: layout.transforms[idx],
            bind_group: &cache.bind_group,
            is_active: idx == 0,
        })
        .collect();
    let hc_hud = HudInfo {
        view_mode: ViewMode::Orbit3D,
        active_path: env!("CARGO_MANIFEST_DIR"),
        git_branch: Some("main"),
        glass_density: hc_theme.glass.glass_density,
        font_size: 15.0,
        accent_rgb: hc_accent,
        toast: Some("Theme: High Contrast"),
        lang: Lang::En,
    };
    scene_pass
        .render_scene(
            &device,
            &queue,
            &target_view,
            &hc_draw_items,
            &hc_theme,
            0.90,
            true,
            &hc_hud,
            1.25,
            false,
            None,
            None,
            None,
        )
        .expect("Pass 2 high-contrast Orbit3D render_scene should succeed");

    let (hc_non_zero, hc_bright, hc_hash) =
        readback_pixel_stats(&device, &queue, &target_tex, WIDTH, HEIGHT);
    eprintln!(
        "[test_gpu_2pass_offscreen_render] High Contrast (reduced_transparency=true, window_opacity=0.90) 640x480 PASS: non_zero={}/{}, bright={}, hash=0x{:016x}",
        hc_non_zero,
        WIDTH * HEIGHT,
        hc_bright,
        hc_hash
    );
    assert!(hc_non_zero > 10_000);
    assert!(hc_bright > 200);
    assert_ne!(
        hc_hash, ice_hash,
        "high-contrast frame must produce distinct pixels from omarchy-ice"
    );
    assert_ne!(
        hc_hash, amber_hash,
        "high-contrast frame must produce distinct pixels from amber-hud"
    );

    // === Part 4: SettingsPanelView Vulkan GPU Render (1280x720, obsidian-smoke, Lang::Pl & Lang::De) ===
    scene_pass.resize(&device, &queue, FOCUS_W, FOCUS_H);
    layout.set_viewport_size(FOCUS_W, FOCUS_H);
    layout.view_mode = ViewMode::Orbit3D;
    layout.update_targets(3, 0);
    for _ in 0..180 {
        if !layout.step(0.016) {
            break;
        }
    }
    layout.apply_front_snap(0);

    let obs_theme = ThemeProfile::builtin("obsidian-smoke").expect("obsidian-smoke preset");
    let obs_accent = rgb_u8_to_f32(obs_theme.ui.glass_accent);
    for (idx, cache) in caches.iter_mut().enumerate() {
        let snapshot = make_test_snapshot(labels[idx], (400 + idx) as u64);
        let header = PanelHeaderInfo {
            display_label: labels[idx],
            git_branch: Some("main"),
            tab_titles: &tab_titles,
            active_tab: 0,
            accent_rgb: obs_accent,
        };
        panel_renderer
            .render_if_dirty(
                &device,
                &queue,
                cache,
                &snapshot,
                &header,
                &empty_overlay,
                &obs_theme,
                obs_theme.glass.glass_density,
                15.0,
                Some("DejaVu Sans Mono"),
                1.33,
                obs_theme.glass.window_opacity,
                obs_theme.glass.reduced_transparency,
                idx == 0,
            )
            .expect("Pass 1 obsidian-smoke render should succeed");
    }

    let obs_draw_items: Vec<PanelDrawItem<'_>> = caches
        .iter()
        .enumerate()
        .map(|(idx, cache)| PanelDrawItem {
            transform: layout.transforms[idx],
            bind_group: &cache.bind_group,
            is_active: idx == 0,
        })
        .collect();

    let obs_hud_base = HudInfo {
        view_mode: ViewMode::Orbit3D,
        active_path: env!("CARGO_MANIFEST_DIR"),
        git_branch: Some("main"),
        glass_density: obs_theme.glass.glass_density,
        font_size: 15.0,
        accent_rgb: obs_accent,
        toast: None,
        lang: Lang::Pl,
    };
    scene_pass
        .render_scene(
            &device,
            &queue,
            &focus_target_view,
            &obs_draw_items,
            &obs_theme,
            obs_theme.glass.window_opacity,
            obs_theme.glass.reduced_transparency,
            &obs_hud_base,
            1.5,
            false,
            None,
            None,
            None,
        )
        .expect("Pass 2 obsidian-smoke baseline 1280x720 render_scene should succeed");
    let (_, _, obs_base_hash) =
        readback_pixel_stats(&device, &queue, &focus_target_tex, FOCUS_W, FOCUS_H);

    let available_themes: Vec<String> = BUILTIN_THEME_NAMES.iter().map(|s| s.to_string()).collect();

    // 4A. Render SettingsPanelView open with obsidian-smoke in Lang::Pl
    let settings_pl = SettingsPanelView {
        theme: &obs_theme,
        available_themes: &available_themes,
        font_family: Some("DejaVu Sans Mono"),
        font_size: 15.0,
        line_height: 1.33,
        glass_density: obs_theme.glass.glass_density,
        window_opacity: obs_theme.glass.window_opacity,
        reduced_motion: obs_theme.glass.reduced_motion,
        reduced_transparency: obs_theme.glass.reduced_transparency,
        lang: Lang::Pl,
        cursor_pos: Some((640.0, 360.0)),
    };
    scene_pass
        .render_scene(
            &device,
            &queue,
            &focus_target_view,
            &obs_draw_items,
            &obs_theme,
            obs_theme.glass.window_opacity,
            obs_theme.glass.reduced_transparency,
            &obs_hud_base,
            1.5,
            false,
            None,
            None,
            Some(&settings_pl),
        )
        .expect(
            "Pass 2 SettingsPanelView (obsidian-smoke, Lang::Pl) 1280x720 render should succeed",
        );
    let (pl_non_zero, pl_bright, pl_hash) =
        readback_pixel_stats(&device, &queue, &focus_target_tex, FOCUS_W, FOCUS_H);
    eprintln!(
        "[test_gpu_2pass_offscreen_render] SettingsPanel (obsidian-smoke, Lang::Pl) 1280x720 PASS: non_zero={}/{}, bright={}, hash=0x{:016x}",
        pl_non_zero,
        FOCUS_W * FOCUS_H,
        pl_bright,
        pl_hash
    );
    assert!(
        pl_non_zero > 500_000,
        "Expected >500,000 non-zero pixels with SettingsPanelView (Lang::Pl) at 1280x720, got {}",
        pl_non_zero
    );
    assert!(pl_bright > 1_000);
    assert_ne!(
        pl_hash, obs_base_hash,
        "SettingsPanelView (Lang::Pl) must alter rendered pixels vs closed state"
    );

    // 4B. Render SettingsPanelView open with obsidian-smoke in Lang::De
    let obs_hud_de = HudInfo {
        lang: Lang::De,
        ..obs_hud_base
    };
    let settings_de = SettingsPanelView {
        lang: Lang::De,
        ..settings_pl
    };
    scene_pass
        .render_scene(
            &device,
            &queue,
            &focus_target_view,
            &obs_draw_items,
            &obs_theme,
            obs_theme.glass.window_opacity,
            obs_theme.glass.reduced_transparency,
            &obs_hud_de,
            1.5,
            false,
            None,
            None,
            Some(&settings_de),
        )
        .expect(
            "Pass 2 SettingsPanelView (obsidian-smoke, Lang::De) 1280x720 render should succeed",
        );
    let (de_non_zero, de_bright, de_hash) =
        readback_pixel_stats(&device, &queue, &focus_target_tex, FOCUS_W, FOCUS_H);
    eprintln!(
        "[test_gpu_2pass_offscreen_render] SettingsPanel (obsidian-smoke, Lang::De) 1280x720 PASS: non_zero={}/{}, bright={}, hash=0x{:016x}",
        de_non_zero,
        FOCUS_W * FOCUS_H,
        de_bright,
        de_hash
    );
    assert!(
        de_non_zero > 500_000,
        "Expected >500,000 non-zero pixels with SettingsPanelView (Lang::De) at 1280x720, got {}",
        de_non_zero
    );
    assert!(de_bright > 1_000);
    assert_ne!(de_hash, obs_base_hash);
    assert_ne!(
        de_hash, pl_hash,
        "SettingsPanelView in Lang::De must produce distinct glyph pixels from Lang::Pl"
    );

    let validation_err = pollster::block_on(device.pop_error_scope());
    assert!(
        validation_err.is_none(),
        "WGPU validation error during multi-theme 2-pass render: {:?}",
        validation_err
    );
}
