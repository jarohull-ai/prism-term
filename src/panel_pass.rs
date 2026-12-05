//! Pass 1: Offscreen 2D Panel Rendering
//! Renders each terminal panel (tab bar, ANSI backgrounds, cursor, glyphon 0.5 text)
//! into a cached 1024x640 Rgba8UnormSrgb texture only when dirty.

pub use crate::panel_cache::*;

use crate::panel_cache::{
    build_panel_quads, clamp_line_height_factor, measure_monospace_advance, resolve_font_family,
    rgb_u8_to_linear, PanelHeaderLayout,
};
use crate::pty::TerminalSnapshot;
use crate::selection::CellMetrics;
use crate::theme::ThemeProfile;
use glyphon::{
    Attrs, Buffer as GlyphonBuffer, Color as GlyphonColor, Family, FontSystem, Metrics, Resolution,
    Shaping, SwashCache, TextArea, TextAtlas, TextBounds, TextRenderer, Wrap,
};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use wgpu::util::DeviceExt;

/// Shared Pass 1 renderer owning `glyphon 0.5` state and the `panel_2d.wgsl` colored-quad pipeline.
pub struct PanelRenderer {
    font_system: FontSystem,
    swash_cache: SwashCache,
    text_atlas: TextAtlas,
    text_renderer: TextRenderer,
    quad_pipeline: wgpu::RenderPipeline,
    quad_uniform_buffer: wgpu::Buffer,
    quad_bind_group: wgpu::BindGroup,
    quad_vertex_buffer: wgpu::Buffer,
    quad_vertex_capacity: usize,
    panel_bind_group_layout: wgpu::BindGroupLayout,
    panel_sampler: wgpu::Sampler,
    cell_width: f32,
    measured_font_tenths: u32,
    measured_font_family_hash: u64,
}

impl PanelRenderer {
    /// Initialize Pass 1 GPU pipelines, linear sampler, and `glyphon 0.5` text state.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let mut font_system = FontSystem::new();
        let swash_cache = SwashCache::new();
        let mut text_atlas = TextAtlas::new(device, queue, wgpu::TextureFormat::Rgba8UnormSrgb);
        let text_renderer = TextRenderer::new(
            &mut text_atlas,
            device,
            wgpu::MultisampleState::default(),
            None,
        );

        let cell_width = measure_monospace_advance(&mut font_system, TERM_FONT_SIZE, None, 1.33);

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("panel_2d_shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/panel_2d.wgsl").into()),
        });

        let quad_uniform_data: [f32; 4] =
            [PANEL_TEX_WIDTH as f32, PANEL_TEX_HEIGHT as f32, 0.0, 0.0];
        let quad_uniform_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("panel_2d_viewport_uniform"),
            contents: bytemuck::cast_slice(&quad_uniform_data),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let quad_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("panel_2d_bind_group_layout"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                }],
            });

        let quad_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("panel_2d_bind_group"),
            layout: &quad_bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: quad_uniform_buffer.as_entire_binding(),
            }],
        });

        let quad_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("panel_2d_pipeline_layout"),
            bind_group_layouts: &[&quad_bind_group_layout],
            push_constant_ranges: &[],
        });

        let quad_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("panel_2d_quad_pipeline"),
            layout: Some(&quad_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: "vs_main",
                buffers: &[QuadVertex::buffer_layout()],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: None,
                unclipped_depth: false,
                polygon_mode: wgpu::PolygonMode::Fill,
                conservative: false,
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: "fs_main",
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8UnormSrgb,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview: None,
        });

        let initial_capacity = 2048usize;
        let quad_vertex_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("panel_2d_quad_vertices"),
            size: (initial_capacity * std::mem::size_of::<QuadVertex>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let panel_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("panel_pass2_texture_layout"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                ],
            });

        let panel_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("panel_linear_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });

        PanelRenderer {
            font_system,
            swash_cache,
            text_atlas,
            text_renderer,
            quad_pipeline,
            quad_uniform_buffer,
            quad_bind_group,
            quad_vertex_buffer,
            quad_vertex_capacity: initial_capacity,
            panel_bind_group_layout,
            panel_sampler,
            cell_width,
            measured_font_tenths: (TERM_FONT_SIZE * 10.0).round() as u32,
            measured_font_family_hash: Self::font_family_hash(None),
        }
    }

    fn font_family_hash(font_family: Option<&str>) -> u64 {
        let mut hasher = DefaultHasher::new();
        font_family
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .hash(&mut hasher);
        hasher.finish()
    }

    /// Bind group layout for `@group(1)` in Pass 2 (`texture_2d<f32>` + `sampler`).
    pub fn panel_bind_group_layout(&self) -> &wgpu::BindGroupLayout {
        &self.panel_bind_group_layout
    }

    /// Linear sampler shared by all Pass 1 panel textures in Pass 2.
    pub fn panel_sampler(&self) -> &wgpu::Sampler {
        &self.panel_sampler
    }

    /// Create a new `PanelRenderCache` bound to Pass 2's texture+sampler layout.
    pub fn create_cache(&self, device: &wgpu::Device) -> PanelRenderCache {
        PanelRenderCache::new(device, &self.panel_bind_group_layout, &self.panel_sampler)
    }

    /// Measured monospace character advance in pixels for the most recently rendered font size.
    pub fn cell_width(&self) -> f32 {
        self.cell_width
    }

    /// Shared `CellMetrics` (single source of truth for Pass 1 quads/text and `uv_to_cell`).
    pub fn cell_metrics(&mut self, font_size: f32) -> CellMetrics {
        self.cell_metrics_for(font_size, None, 1.33)
    }

    /// Shared `CellMetrics` with custom `font_family` and `line_height_factor`.
    pub fn cell_metrics_for(
        &mut self,
        font_size: f32,
        font_family: Option<&str>,
        line_height_factor: f32,
    ) -> CellMetrics {
        let fs = font_size.clamp(8.0, 48.0);
        let factor = clamp_line_height_factor(line_height_factor);
        let font_tenths = (fs * 10.0).round() as u32;
        let family_hash = Self::font_family_hash(font_family);
        if font_tenths != self.measured_font_tenths || family_hash != self.measured_font_family_hash
        {
            self.cell_width =
                measure_monospace_advance(&mut self.font_system, fs, font_family, factor);
            self.measured_font_tenths = font_tenths;
            self.measured_font_family_hash = family_hash;
        }
        CellMetrics {
            cell_width: self.cell_width,
            line_height: (fs * factor).round().max(fs).max(8.0),
            pad_x: TERM_PAD_X,
            pad_y: TERM_PAD_Y - TAB_BAR_HEIGHT,
            tab_bar_h: TAB_BAR_HEIGHT,
        }
    }

    /// Re-render a panel's Pass 1 offscreen texture only if dirty.
    /// Returns `Ok(true)` if rendered, `Ok(false)` if clean and skipped.
    #[allow(clippy::too_many_arguments)]
    pub fn render_if_dirty(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        cache: &mut PanelRenderCache,
        snapshot: &TerminalSnapshot,
        header: &PanelHeaderInfo<'_>,
        overlay: &PanelOverlay<'_>,
        theme: &ThemeProfile,
        glass_density: f32,
        font_size: f32,
        font_family: Option<&str>,
        line_height_factor: f32,
        window_opacity: f32,
        reduced_transparency: bool,
        is_active: bool,
    ) -> Result<bool, String> {
        let font_size = font_size.clamp(8.0, 48.0);
        let style = PanelThemeStyle::from_theme(
            theme,
            glass_density,
            font_family,
            line_height_factor,
            window_opacity,
            reduced_transparency,
        );
        if !cache.is_dirty(snapshot, header, overlay, &style, font_size, is_active) {
            return Ok(false);
        }

        let (tex_w, tex_h) = cache.size();
        let w = tex_w as f32;
        let h = tex_h as f32;

        // Update Pass 1 2D quad shader viewport uniform to match current texture size
        let quad_uniform_data: [f32; 4] = [w, h, 0.0, 0.0];
        queue.write_buffer(
            &self.quad_uniform_buffer,
            0,
            bytemuck::cast_slice(&quad_uniform_data),
        );

        let metrics = self.cell_metrics_for(
            font_size,
            style.font_family.as_deref(),
            style.line_height_factor,
        );
        let line_height = metrics.line_height;
        let origin_x = metrics.pad_x;
        let origin_y = metrics.tab_bar_h + metrics.pad_y;

        let final_alpha = style.effective_alpha();
        let bg_lin = rgb_u8_to_linear(style.background);
        let layout = PanelHeaderLayout::compute(header, snapshot, tex_w);

        // 1. Build 2D quads: accent bar, tab bar, git badge, tab pills, activity dots,
        // ANSI bg cells, selection/search highlights, URL underline, cursor, glass scrollbar
        let quads = build_panel_quads(
            snapshot,
            header,
            overlay,
            &layout,
            &metrics,
            (tex_w, tex_h),
            &style,
            is_active,
        );

        // Upload quad vertices (grow vertex buffer if needed)
        if quads.len() > self.quad_vertex_capacity {
            let new_cap = quads.len().next_power_of_two();
            self.quad_vertex_buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("panel_2d_quad_vertices"),
                size: (new_cap * std::mem::size_of::<QuadVertex>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.quad_vertex_capacity = new_cap;
        }
        if !quads.is_empty() {
            queue.write_buffer(&self.quad_vertex_buffer, 0, bytemuck::cast_slice(&quads));
        }

        // 2. Prepare glyphon 0.5 text buffers
        let accent_glyphon = GlyphonColor::rgb(
            style.glass_accent.0,
            style.glass_accent.1,
            style.glass_accent.2,
        );
        let fg_active =
            GlyphonColor::rgb(style.foreground.0, style.foreground.1, style.foreground.2);
        let fg_dimmed = lerp_glyphon_color(style.foreground, style.background, 0.35);

        // Folder label buffer
        let mut label_buf = GlyphonBuffer::new(&mut self.font_system, Metrics::new(14.0, 20.0));
        label_buf.set_wrap(&mut self.font_system, Wrap::None);
        label_buf.set_size(&mut self.font_system, layout.label_w + 12.0, 24.0);
        label_buf.set_text(
            &mut self.font_system,
            layout.label_text,
            Attrs::new().family(Family::Monospace).color(if is_active {
                fg_active
            } else {
                fg_dimmed
            }),
            Shaping::Advanced,
        );
        label_buf.shape_until_scroll(&mut self.font_system);

        // Optional Git branch badge buffer
        let branch_buf = layout.effective_branch.map(|branch| {
            let mut buf = GlyphonBuffer::new(&mut self.font_system, Metrics::new(12.5, 18.0));
            buf.set_wrap(&mut self.font_system, Wrap::None);
            buf.set_size(&mut self.font_system, 180.0, 22.0);
            buf.set_text(
                &mut self.font_system,
                branch,
                Attrs::new().family(Family::Monospace).color(accent_glyphon),
                Shaping::Advanced,
            );
            buf.shape_until_scroll(&mut self.font_system);
            buf
        });

        // Tab title buffers
        let mut tab_buffers: Vec<(GlyphonBuffer, (f32, f32, f32, f32))> =
            Vec::with_capacity(layout.tab_rects.len());
        for (idx, &rect) in layout.tab_rects.iter().enumerate() {
            let raw_title = header
                .tab_titles
                .get(idx)
                .map(String::as_str)
                .unwrap_or("shell");
            let formatted = format!("{}: {}", idx + 1, raw_title);
            let is_tab_active = idx == header.active_tab;
            let mut buf = GlyphonBuffer::new(&mut self.font_system, Metrics::new(13.0, 18.0));
            buf.set_wrap(&mut self.font_system, Wrap::None);
            buf.set_size(&mut self.font_system, (rect.2 - 12.0).max(20.0), 20.0);
            buf.set_text(
                &mut self.font_system,
                &formatted,
                Attrs::new()
                    .family(Family::Monospace)
                    .color(if is_tab_active { fg_active } else { fg_dimmed }),
                Shaping::Advanced,
            );
            buf.shape_until_scroll(&mut self.font_system);
            tab_buffers.push((buf, rect));
        }

        // Terminal content buffer: group contiguous color spans per row
        let max_rows = ((h - origin_y - metrics.pad_y).max(0.0) / line_height).floor() as usize;
        let mut term_spans: Vec<(String, (u8, u8, u8))> = Vec::with_capacity(max_rows * 4);
        for (row_idx, line) in snapshot.lines.iter().take(max_rows).enumerate() {
            if row_idx > 0 {
                term_spans.push(("\n".to_string(), style.foreground));
            }

            // Trim trailing spaces with default fg to keep shaping fast
            let mut end_col = line.len();
            while end_col > 0 {
                let c = &line[end_col - 1];
                if (c.ch == ' ' || c.ch == '\0') && c.bg == (0, 0, 0) {
                    end_col -= 1;
                } else {
                    break;
                }
            }

            if end_col == 0 {
                continue;
            }

            let mut cur_fg = line[0].fg;
            let mut cur_str = String::with_capacity(end_col);
            for cell in &line[..end_col] {
                let ch = if cell.ch == '\0' { ' ' } else { cell.ch };
                if cell.fg != cur_fg && !cur_str.is_empty() {
                    term_spans.push((std::mem::take(&mut cur_str), cur_fg));
                    cur_fg = cell.fg;
                }
                cur_str.push(ch);
            }
            if !cur_str.is_empty() {
                term_spans.push((cur_str, cur_fg));
            }
        }

        let term_family = resolve_font_family(style.font_family.as_deref());
        let mut term_buf =
            GlyphonBuffer::new(&mut self.font_system, Metrics::new(font_size, line_height));
        term_buf.set_wrap(&mut self.font_system, Wrap::None);
        term_buf.set_size(
            &mut self.font_system,
            (w - 2.0 * origin_x).max(40.0),
            (h - origin_y - 6.0).max(20.0),
        );
        if !term_spans.is_empty() {
            let rich_iter = term_spans.iter().map(|(text, (r, g, b))| {
                (
                    text.as_str(),
                    Attrs::new()
                        .family(term_family)
                        .color(GlyphonColor::rgb(*r, *g, *b)),
                )
            });
            term_buf.set_rich_text(&mut self.font_system, rich_iter, Shaping::Advanced);
        } else {
            term_buf.set_text(
                &mut self.font_system,
                "",
                Attrs::new().family(term_family),
                Shaping::Advanced,
            );
        }
        term_buf.shape_until_scroll(&mut self.font_system);

        // Assemble TextAreas
        let mut text_areas: Vec<TextArea<'_>> = Vec::with_capacity(2 + tab_buffers.len() + 1);
        text_areas.push(TextArea {
            buffer: &label_buf,
            left: layout.label_x,
            top: 11.0,
            scale: 1.0,
            bounds: TextBounds {
                left: 0,
                top: 0,
                right: tex_w as i32,
                bottom: TAB_BAR_HEIGHT as i32,
            },
            default_color: fg_active,
        });

        if let Some(ref bbuf) = branch_buf {
            text_areas.push(TextArea {
                buffer: bbuf,
                left: layout.branch_x + 9.0,
                top: 12.0,
                scale: 1.0,
                bounds: TextBounds {
                    left: layout.branch_x as i32,
                    top: 0,
                    right: tex_w as i32,
                    bottom: TAB_BAR_HEIGHT as i32,
                },
                default_color: accent_glyphon,
            });
        }

        for (buf, rect) in &tab_buffers {
            text_areas.push(TextArea {
                buffer: buf,
                left: rect.0 + 8.0,
                top: rect.1 + 4.0,
                scale: 1.0,
                bounds: TextBounds {
                    left: rect.0 as i32,
                    top: rect.1 as i32,
                    right: (rect.0 + rect.2 - 4.0) as i32,
                    bottom: (rect.1 + rect.3) as i32,
                },
                default_color: fg_active,
            });
        }

        text_areas.push(TextArea {
            buffer: &term_buf,
            left: origin_x,
            top: origin_y,
            scale: 1.0,
            bounds: TextBounds {
                left: origin_x as i32,
                top: metrics.tab_bar_h as i32,
                right: (w - 8.0) as i32,
                bottom: (h - 6.0) as i32,
            },
            default_color: fg_active,
        });

        self.text_renderer
            .prepare(
                device,
                queue,
                &mut self.font_system,
                &mut self.text_atlas,
                Resolution {
                    width: tex_w,
                    height: tex_h,
                },
                text_areas,
                &mut self.swash_cache,
            )
            .map_err(|e| format!("glyphon prepare error: {:?}", e))?;

        // 3. Encode Pass 1 render pass into cache.texture_view
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("panel_pass1_encoder"),
        });

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("panel_pass1_render_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &cache.texture_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: (bg_lin[0] * final_alpha) as f64,
                            g: (bg_lin[1] * final_alpha) as f64,
                            b: (bg_lin[2] * final_alpha) as f64,
                            a: final_alpha as f64,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });

            if !quads.is_empty() {
                pass.set_pipeline(&self.quad_pipeline);
                pass.set_bind_group(0, &self.quad_bind_group, &[]);
                pass.set_vertex_buffer(0, self.quad_vertex_buffer.slice(..));
                pass.draw(0..quads.len() as u32, 0..1);
            }

            self.text_renderer
                .render(&self.text_atlas, &mut pass)
                .map_err(|e| format!("glyphon render error: {:?}", e))?;
        }

        queue.submit(std::iter::once(encoder.finish()));
        self.text_atlas.trim();

        cache.mark_clean(snapshot, header, overlay, &style, font_size, is_active);
        Ok(true)
    }
}

fn lerp_glyphon_color(fg: (u8, u8, u8), bg: (u8, u8, u8), t: f32) -> GlyphonColor {
    let inv = 1.0 - t;
    GlyphonColor::rgb(
        (fg.0 as f32 * inv + bg.0 as f32 * t).round() as u8,
        (fg.1 as f32 * inv + bg.1 as f32 * t).round() as u8,
        (fg.2 as f32 * inv + bg.2 as f32 * t).round() as u8,
    )
}
