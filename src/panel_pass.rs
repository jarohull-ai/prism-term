//! Pass 1: Offscreen 2D Panel Rendering
//! Renders each terminal panel (tab bar, ANSI backgrounds, cursor, glyphon 0.5 text)
//! into a cached 1024x640 Rgba8UnormSrgb texture only when dirty.

use crate::pty::TerminalSnapshot;
use crate::selection::{CellMetrics, TextSelection};
use bytemuck::{Pod, Zeroable};
use glyphon::{
    Attrs, Buffer as GlyphonBuffer, Color as GlyphonColor, Family, FontSystem, Metrics, Resolution,
    Shaping, SwashCache, TextArea, TextAtlas, TextBounds, TextRenderer, Wrap,
};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use wgpu::util::DeviceExt;

pub const PANEL_TEX_WIDTH: u32 = 1024;
pub const PANEL_TEX_HEIGHT: u32 = 640;
pub const TAB_BAR_HEIGHT: f32 = 42.0;
pub const TERM_PAD_X: f32 = 14.0;
pub const TERM_PAD_Y: f32 = 50.0;
pub const TERM_FONT_SIZE: f32 = 15.0;
pub const TERM_LINE_HEIGHT: f32 = 20.0;

/// 2D colored quad vertex in pixel coordinates (`panel_2d.wgsl`).
#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub struct QuadVertex {
    pub position: [f32; 2],
    pub color: [f32; 4],
}

impl QuadVertex {
    pub const fn buffer_layout() -> wgpu::VertexBufferLayout<'static> {
        const ATTRIBS: [wgpu::VertexAttribute; 2] = wgpu::vertex_attr_array![
            0 => Float32x2,
            1 => Float32x4,
        ];
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<QuadVertex>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &ATTRIBS,
        }
    }
}

/// Push two CCW triangles representing an axis-aligned rectangle in pixel coordinates.
pub fn push_quad(vertices: &mut Vec<QuadVertex>, x: f32, y: f32, w: f32, h: f32, color: [f32; 4]) {
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let x1 = x + w;
    let y1 = y + h;
    vertices.extend_from_slice(&[
        QuadVertex {
            position: [x, y],
            color,
        },
        QuadVertex {
            position: [x, y1],
            color,
        },
        QuadVertex {
            position: [x1, y1],
            color,
        },
        QuadVertex {
            position: [x, y],
            color,
        },
        QuadVertex {
            position: [x1, y1],
            color,
        },
        QuadVertex {
            position: [x1, y],
            color,
        },
    ]);
}

/// Header metadata rendered in a panel's recessed top tab bar.
pub struct PanelHeaderInfo<'a> {
    pub display_label: &'a str,
    pub git_branch: Option<&'a str>,
    pub tab_titles: &'a [String],
    pub active_tab: usize,
    pub accent_rgb: [f32; 3],
}

impl PanelHeaderInfo<'_> {
    /// Hash header fields without needing a `TerminalSnapshot` (used by `needs_rerender`).
    pub fn compute_hash(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        self.display_label.hash(&mut hasher);
        self.git_branch.hash(&mut hasher);
        self.tab_titles.hash(&mut hasher);
        self.active_tab.hash(&mut hasher);
        for c in self.accent_rgb {
            c.to_bits().hash(&mut hasher);
        }
        hasher.finish()
    }
}

/// Interactive visual overlays rendered in Pass 1 for a panel.
#[derive(Clone, Debug, Default)]
pub struct PanelOverlay<'a> {
    pub selection: Option<&'a TextSelection>,
    /// Visible search matches: `(visible_row, start_col, end_col_inclusive, is_active_match)`.
    pub search_highlights: &'a [(usize, usize, usize, bool)],
    /// Hovered URL span when Ctrl is held: `(visible_row, start_col, end_col_inclusive)`.
    pub hovered_url: Option<(usize, usize, usize)>,
    /// Unread activity indicator per tab (parallel to `tab_titles`).
    pub tab_activity: &'a [bool],
    /// True when an inactive panel has unread output or bell activity.
    pub panel_has_activity: bool,
}

impl PanelOverlay<'_> {
    /// Hash all overlay state for dirty/cache tracking.
    pub fn compute_hash(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        self.selection.hash(&mut hasher);
        self.search_highlights.hash(&mut hasher);
        self.hovered_url.hash(&mut hasher);
        self.tab_activity.hash(&mut hasher);
        self.panel_has_activity.hash(&mut hasher);
        hasher.finish()
    }
}

/// Compute default `CellMetrics` from `font_size` using the shared panel padding & tab bar geometry.
pub fn default_cell_metrics(font_size: f32) -> CellMetrics {
    let fs = font_size.clamp(8.0, 48.0);
    CellMetrics {
        cell_width: (fs * 0.60).max(4.0),
        line_height: (fs * 1.33).round().max(8.0),
        pad_x: TERM_PAD_X,
        pad_y: TERM_PAD_Y - TAB_BAR_HEIGHT,
        tab_bar_h: TAB_BAR_HEIGHT,
    }
}

/// Compute terminal grid `(cols, rows)` fitting inside a Pass 1 texture of `(tex_w, tex_h)`
/// at the given `font_size` using shared `CellMetrics`.
/// Always clamped to at least `20×6`.
pub fn compute_terminal_grid(tex_w: u32, tex_h: u32, font_size: f32) -> (u16, u16) {
    let metrics = default_cell_metrics(font_size);
    let (cols, rows) = metrics.grid_size(tex_w, tex_h);
    (cols.clamp(20, 500), rows.clamp(6, 200))
}

/// Compute pixel rectangles `(x, y, w, h)` for each tab pill in a `tex_w × 42` top tab bar.
/// Shared by Pass 1 drawing and Pass 2 LMB tab-bar click hit-testing.
pub fn tab_bar_rects_for_width(
    display_label: &str,
    git_branch: Option<&str>,
    tab_count: usize,
    tex_w: u32,
) -> Vec<(f32, f32, f32, f32)> {
    if tab_count == 0 {
        return Vec::new();
    }

    let tex_w_f = tex_w.max(320) as f32;
    let label_w = (display_label.chars().count().min(20) as f32) * 8.6 + 24.0;
    let branch_w = git_branch
        .map(|b| (b.chars().count().min(18) as f32) * 7.8 + 26.0)
        .unwrap_or(0.0);

    let start_x = (14.0 + label_w + branch_w + 14.0).min(460.0);
    let avail_w = (tex_w_f - start_x - 14.0).max(120.0);
    let gap = 6.0;
    let max_tab_w = 152.0_f32;
    let tab_w = ((avail_w - gap * (tab_count.saturating_sub(1) as f32)) / tab_count as f32)
        .clamp(68.0, max_tab_w);

    let mut rects = Vec::with_capacity(tab_count);
    for i in 0..tab_count {
        let x = start_x + (i as f32) * (tab_w + gap);
        if x + 20.0 > tex_w_f {
            break;
        }
        let clipped_w = tab_w.min(tex_w_f - 10.0 - x);
        rects.push((x, 8.0, clipped_w, 26.0));
    }
    rects
}

/// Compute pixel rectangles `(x, y, w, h)` for each tab pill in the default 1024×42 top tab bar.
pub fn tab_bar_rects(
    display_label: &str,
    git_branch: Option<&str>,
    tab_count: usize,
) -> Vec<(f32, f32, f32, f32)> {
    tab_bar_rects_for_width(display_label, git_branch, tab_count, PANEL_TEX_WIDTH)
}

/// Tracks a panel's offscreen texture, Pass 2 bind group, and dirty state.
pub struct PanelRenderCache {
    pub texture: wgpu::Texture,
    pub texture_view: wgpu::TextureView,
    pub bind_group: wgpu::BindGroup,
    pub last_generation: u64,
    pub last_display_offset: usize,
    pub last_tex_size: (u32, u32),
    pub last_header_hash: u64,
    pub last_tab_header_hash: u64,
    pub last_overlay_hash: u64,
    pub last_glass_bits: u32,
    pub last_font_size_tenths: u32,
    pub last_active: bool,
    pub has_rendered: bool,
}

impl PanelRenderCache {
    /// Create a new cached offscreen render target (`1024×640`, `Rgba8UnormSrgb`)
    /// with a Pass 2 bind group binding `@binding(0)` texture view and `@binding(1)` linear sampler.
    pub fn new(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
    ) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("panel_render_target"),
            size: wgpu::Extent3d {
                width: PANEL_TEX_WIDTH,
                height: PANEL_TEX_HEIGHT,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });

        let texture_view = texture.create_view(&wgpu::TextureViewDescriptor::default());

        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("panel_texture_bind_group"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&texture_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        });

        PanelRenderCache {
            texture,
            texture_view,
            bind_group,
            last_generation: u64::MAX,
            last_display_offset: usize::MAX,
            last_tex_size: (PANEL_TEX_WIDTH, PANEL_TEX_HEIGHT),
            last_header_hash: 0,
            last_tab_header_hash: 0,
            last_overlay_hash: 0,
            last_glass_bits: u32::MAX,
            last_font_size_tenths: u32::MAX,
            last_active: false,
            has_rendered: false,
        }
    }

    /// Current offscreen texture dimensions `(width, height)`.
    pub fn size(&self) -> (u32, u32) {
        let sz = self.texture.size();
        (sz.width, sz.height)
    }

    fn compute_header_hash(snapshot: &TerminalSnapshot, header: &PanelHeaderInfo<'_>) -> u64 {
        let mut hasher = DefaultHasher::new();
        header.compute_hash().hash(&mut hasher);
        snapshot.title.hash(&mut hasher);
        snapshot.git_branch.hash(&mut hasher);
        snapshot.cwd.hash(&mut hasher);
        snapshot.cursor.hash(&mut hasher);
        snapshot.cursor_visible.hash(&mut hasher);
        snapshot.display_offset.hash(&mut hasher);
        snapshot.history_size.hash(&mut hasher);
        hasher.finish()
    }

    /// Fast pre-snapshot dirty check so `main.rs` can skip `session.snapshot()` for unchanged panels.
    #[allow(clippy::too_many_arguments)]
    pub fn needs_rerender(
        &self,
        gen: u64,
        display_offset: usize,
        tex_w: u32,
        tex_h: u32,
        font_size: f32,
        glass_density: f32,
        is_active: bool,
        tab_header_hash: u64,
        overlay_hash: u64,
    ) -> bool {
        if !self.has_rendered {
            return true;
        }
        let glass_bits = (glass_density * 100.0).round() as u32;
        let font_bits = (font_size * 10.0).round() as u32;

        gen != self.last_generation
            || display_offset != self.last_display_offset
            || (tex_w, tex_h) != self.last_tex_size
            || font_bits != self.last_font_size_tenths
            || glass_bits != self.last_glass_bits
            || is_active != self.last_active
            || tab_header_hash != self.last_tab_header_hash
            || overlay_hash != self.last_overlay_hash
    }

    /// Check if panel needs Pass 1 re-rendering.
    pub fn is_dirty(
        &self,
        snapshot: &TerminalSnapshot,
        header: &PanelHeaderInfo<'_>,
        overlay: &PanelOverlay<'_>,
        glass_density: f32,
        font_size: f32,
        is_active: bool,
    ) -> bool {
        if !self.has_rendered {
            return true;
        }
        let header_hash = Self::compute_header_hash(snapshot, header);
        let tab_header_hash = header.compute_hash();
        let overlay_hash = overlay.compute_hash();
        let glass_bits = (glass_density * 100.0).round() as u32;
        let font_bits = (font_size * 10.0).round() as u32;

        snapshot.generation != self.last_generation
            || snapshot.display_offset != self.last_display_offset
            || self.size() != self.last_tex_size
            || header_hash != self.last_header_hash
            || tab_header_hash != self.last_tab_header_hash
            || overlay_hash != self.last_overlay_hash
            || glass_bits != self.last_glass_bits
            || font_bits != self.last_font_size_tenths
            || is_active != self.last_active
    }

    /// Mark cache clean after a successful Pass 1 render.
    pub fn mark_clean(
        &mut self,
        snapshot: &TerminalSnapshot,
        header: &PanelHeaderInfo<'_>,
        overlay: &PanelOverlay<'_>,
        glass_density: f32,
        font_size: f32,
        is_active: bool,
    ) {
        self.last_generation = snapshot.generation;
        self.last_display_offset = snapshot.display_offset;
        self.last_tex_size = self.size();
        self.last_header_hash = Self::compute_header_hash(snapshot, header);
        self.last_tab_header_hash = header.compute_hash();
        self.last_overlay_hash = overlay.compute_hash();
        self.last_glass_bits = (glass_density * 100.0).round() as u32;
        self.last_font_size_tenths = (font_size * 10.0).round() as u32;
        self.last_active = is_active;
        self.has_rendered = true;
    }

    /// Resize offscreen texture if dimensions changed.
    pub fn ensure_size(
        &mut self,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        width: u32,
        height: u32,
    ) {
        let width = width.max(1);
        let height = height.max(1);
        let current_size = self.texture.size();
        if current_size.width != width || current_size.height != height {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("panel_render_target_resized"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });

            let texture_view = texture.create_view(&wgpu::TextureViewDescriptor::default());

            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("panel_texture_bind_group_resized"),
                layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&texture_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(sampler),
                    },
                ],
            });

            self.texture = texture;
            self.texture_view = texture_view;
            self.bind_group = bind_group;
            self.has_rendered = false;
        }
    }
}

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

        let cell_width = measure_monospace_advance(&mut font_system, TERM_FONT_SIZE);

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
        }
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
        let fs = font_size.clamp(8.0, 48.0);
        let font_tenths = (fs * 10.0).round() as u32;
        if font_tenths != self.measured_font_tenths {
            self.cell_width = measure_monospace_advance(&mut self.font_system, fs);
            self.measured_font_tenths = font_tenths;
        }
        CellMetrics {
            cell_width: self.cell_width,
            line_height: (fs * 1.33).round().max(8.0),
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
        glass_density: f32,
        font_size: f32,
        is_active: bool,
    ) -> Result<bool, String> {
        let font_size = font_size.clamp(8.0, 48.0);
        if !cache.is_dirty(
            snapshot,
            header,
            overlay,
            glass_density,
            font_size,
            is_active,
        ) {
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

        let metrics = self.cell_metrics(font_size);
        let cell_width = metrics.cell_width;
        let line_height = metrics.line_height;
        let origin_x = metrics.pad_x;
        let origin_y = metrics.tab_bar_h + metrics.pad_y;

        let a = glass_density.clamp(0.45, 0.98);
        let accent = header.accent_rgb;

        // 1. Build 2D quads: accent bar, tab bar, git badge, tab pills, activity dots,
        // ANSI bg cells, selection/search highlights, URL underline, cursor, glass scrollbar
        let mut quads: Vec<QuadVertex> = Vec::with_capacity(256);

        // Top 2px accent bar
        let accent_alpha = if is_active { 0.96 } else { 0.34 };
        push_quad(
            &mut quads,
            0.0,
            0.0,
            w,
            2.0,
            [accent[0], accent[1], accent[2], accent_alpha],
        );

        // Recessed top tab bar (y = 2..42)
        push_quad(
            &mut quads,
            0.0,
            2.0,
            w,
            metrics.tab_bar_h - 2.0,
            [0.012, 0.022, 0.038, (a * 0.95).min(0.96)],
        );

        // Subtle separator line below tab bar
        push_quad(
            &mut quads,
            0.0,
            metrics.tab_bar_h - 1.0,
            w,
            1.0,
            [
                accent[0] * 0.7,
                accent[1] * 0.7,
                accent[2] * 0.7,
                if is_active { 0.42 } else { 0.16 },
            ],
        );

        // Git branch badge pill background
        let label_text = if header.display_label.is_empty() {
            "terminal"
        } else {
            header.display_label
        };
        let effective_branch = header.git_branch.or(snapshot.git_branch.as_deref());
        let label_x = 14.0;
        let label_w = (label_text.chars().count().min(20) as f32) * 8.6 + 14.0;
        let branch_x = label_x + label_w + 6.0;
        if let Some(branch) = effective_branch {
            let branch_w = (branch.chars().count().min(18) as f32) * 7.8 + 18.0;
            push_quad(
                &mut quads,
                branch_x,
                10.0,
                branch_w,
                22.0,
                [accent[0] * 0.32, accent[1] * 0.32, accent[2] * 0.32, 0.55],
            );
        }

        // Glowing Omarchy accent dot on inactive panel header when unread activity is present
        if overlay.panel_has_activity && !is_active {
            push_quad(
                &mut quads,
                (w - 20.0).max(4.0),
                15.0,
                10.0,
                10.0,
                [accent[0], accent[1], accent[2], 0.36],
            );
            push_quad(
                &mut quads,
                (w - 18.0).max(6.0),
                17.0,
                6.0,
                6.0,
                [accent[0], accent[1], accent[2], 0.98],
            );
        }

        // Tab pills
        let tab_rects =
            tab_bar_rects_for_width(label_text, effective_branch, header.tab_titles.len(), tex_w);
        for (idx, &(tx, ty, tw, th)) in tab_rects.iter().enumerate() {
            let is_tab_active = idx == header.active_tab;
            if is_tab_active {
                push_quad(
                    &mut quads,
                    tx,
                    ty,
                    tw,
                    th,
                    [accent[0] * 0.35, accent[1] * 0.35, accent[2] * 0.35, 0.65],
                );
                // Crisp 2px highlight under active tab pill
                push_quad(
                    &mut quads,
                    tx,
                    ty + th - 2.0,
                    tw,
                    2.0,
                    [
                        accent[0],
                        accent[1],
                        accent[2],
                        if is_active { 0.95 } else { 0.5 },
                    ],
                );
            } else {
                push_quad(&mut quads, tx, ty, tw, th, [0.05, 0.08, 0.12, 0.45]);
                // Glowing accent dot on inactive tabs with unread output/bell
                if overlay.tab_activity.get(idx).copied().unwrap_or(false) && tw >= 22.0 {
                    let dot_x = tx + tw - 14.0;
                    let dot_y = ty + (th - 10.0) * 0.5;
                    push_quad(
                        &mut quads,
                        dot_x,
                        dot_y,
                        10.0,
                        10.0,
                        [accent[0], accent[1], accent[2], 0.35],
                    );
                    push_quad(
                        &mut quads,
                        dot_x + 2.0,
                        dot_y + 2.0,
                        6.0,
                        6.0,
                        [accent[0], accent[1], accent[2], 0.98],
                    );
                }
            }
        }

        // Non-default ANSI cell backgrounds (merge contiguous cells per row)
        let max_rows = ((h - origin_y - metrics.pad_y).max(0.0) / line_height).floor() as usize;
        for (row_idx, line) in snapshot.lines.iter().take(max_rows).enumerate() {
            let y = origin_y + (row_idx as f32) * line_height;
            let mut col = 0usize;
            while col < line.len() {
                let bg = line[col].bg;
                if bg == (0, 0, 0) {
                    col += 1;
                    continue;
                }
                let start_col = col;
                while col < line.len() && line[col].bg == bg {
                    col += 1;
                }
                let x = origin_x + (start_col as f32) * cell_width;
                let span_w = ((col - start_col) as f32) * cell_width;
                if x < w - 8.0 {
                    let clipped_w = span_w.min(w - 8.0 - x);
                    push_quad(
                        &mut quads,
                        x,
                        y,
                        clipped_w,
                        line_height,
                        [
                            srgb_u8_to_linear(bg.0),
                            srgb_u8_to_linear(bg.1),
                            srgb_u8_to_linear(bg.2),
                            0.85,
                        ],
                    );
                }
            }
        }

        // Selection highlight quads (translucent Omarchy accent fill)
        if let Some(sel) = overlay.selection {
            let (start, end) = sel.normalized();
            if max_rows > 0 && start.row < max_rows {
                let last_row = end.row.min(max_rows - 1);
                for row_idx in start.row..=last_row {
                    let line_cols = snapshot.lines.get(row_idx).map(|l| l.len()).unwrap_or(0);
                    if line_cols == 0 {
                        continue;
                    }
                    let c0 = if row_idx == start.row { start.col } else { 0 };
                    let c1 = if row_idx == end.row {
                        end.col.min(line_cols.saturating_sub(1))
                    } else {
                        line_cols.saturating_sub(1)
                    };
                    if c0 <= c1 {
                        let x = origin_x + (c0 as f32) * cell_width;
                        let span_w = ((c1 - c0 + 1) as f32) * cell_width;
                        let y = origin_y + (row_idx as f32) * line_height;
                        if x < w - 8.0 {
                            let clipped_w = span_w.min(w - 8.0 - x);
                            push_quad(
                                &mut quads,
                                x,
                                y,
                                clipped_w,
                                line_height,
                                [accent[0], accent[1], accent[2], 0.38],
                            );
                        }
                    }
                }
            }
        }

        // Search highlight quads (amber for matches, bright Omarchy accent for active match)
        for &(row_idx, start_col, end_col, is_active_match) in overlay.search_highlights {
            if row_idx < max_rows && start_col <= end_col {
                let x = origin_x + (start_col as f32) * cell_width;
                let span_w = ((end_col - start_col + 1) as f32) * cell_width;
                let y = origin_y + (row_idx as f32) * line_height;
                if x < w - 8.0 {
                    let clipped_w = span_w.min(w - 8.0 - x);
                    let color = if is_active_match {
                        [accent[0], accent[1], accent[2], 0.64]
                    } else {
                        [0.95, 0.65, 0.12, 0.42]
                    };
                    push_quad(&mut quads, x, y, clipped_w, line_height, color);
                    if is_active_match {
                        push_quad(
                            &mut quads,
                            x,
                            y + line_height - 2.0,
                            clipped_w,
                            2.0,
                            [accent[0], accent[1], accent[2], 0.98],
                        );
                    }
                }
            }
        }

        // 2px Omarchy accent underline under hovered URL (when Ctrl is held)
        if let Some((row_idx, start_col, end_col)) = overlay.hovered_url {
            if row_idx < max_rows && start_col <= end_col {
                let x = origin_x + (start_col as f32) * cell_width;
                let span_w = ((end_col - start_col + 1) as f32) * cell_width;
                let y = origin_y + ((row_idx + 1) as f32) * line_height - 2.0;
                if x < w - 8.0 {
                    let clipped_w = span_w.min(w - 8.0 - x);
                    push_quad(
                        &mut quads,
                        x,
                        y,
                        clipped_w,
                        2.0,
                        [accent[0], accent[1], accent[2], 0.96],
                    );
                }
            }
        }

        // Bright block cursor at snapshot.cursor
        if snapshot.cursor_visible {
            let (cur_col, cur_row) = snapshot.cursor;
            if (cur_row as usize) < max_rows {
                let cx = origin_x + (cur_col as f32) * cell_width;
                let cy = origin_y + (cur_row as f32) * line_height;
                if cx + cell_width <= w - 4.0 {
                    let cur_color = if is_active {
                        [
                            (accent[0] * 0.45 + 0.55).min(1.0),
                            (accent[1] * 0.45 + 0.55).min(1.0),
                            (accent[2] * 0.45 + 0.55).min(1.0),
                            0.82,
                        ]
                    } else {
                        [0.45, 0.55, 0.65, 0.35]
                    };
                    push_quad(&mut quads, cx, cy, cell_width, line_height, cur_color);
                }
            }
        }

        // Subtle translucent glass scrollbar on right edge (6px wide, proportional thumb)
        if snapshot.history_size > 0 && snapshot.display_offset > 0 {
            let track_w = 6.0_f32;
            let track_x = (w - track_w - 4.0).max(origin_x);
            let track_y = origin_y;
            let track_h = (h - origin_y - metrics.pad_y).max(20.0);
            push_quad(
                &mut quads,
                track_x,
                track_y,
                track_w,
                track_h,
                [0.10, 0.16, 0.24, 0.32],
            );

            let visible_rows = max_rows.max(1) as f32;
            let total_rows = snapshot.history_size as f32 + visible_rows;
            let thumb_h = (track_h * (visible_rows / total_rows)).clamp(24.0, track_h);
            let scroll_frac = (snapshot.display_offset as f32
                / snapshot.history_size.max(1) as f32)
                .clamp(0.0, 1.0);
            let top_frac = 1.0 - scroll_frac;
            let thumb_y = track_y + (track_h - thumb_h) * top_frac;
            push_quad(
                &mut quads,
                track_x,
                thumb_y,
                track_w,
                thumb_h,
                [
                    (accent[0] * 0.65 + 0.35).min(1.0),
                    (accent[1] * 0.65 + 0.35).min(1.0),
                    (accent[2] * 0.65 + 0.35).min(1.0),
                    0.68,
                ],
            );
        }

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
            (accent[0].clamp(0.0, 1.0) * 255.0) as u8,
            (accent[1].clamp(0.0, 1.0) * 255.0) as u8,
            (accent[2].clamp(0.0, 1.0) * 255.0) as u8,
        );

        // Folder label buffer
        let mut label_buf = GlyphonBuffer::new(&mut self.font_system, Metrics::new(14.0, 20.0));
        label_buf.set_wrap(&mut self.font_system, Wrap::None);
        label_buf.set_size(&mut self.font_system, label_w + 12.0, 24.0);
        label_buf.set_text(
            &mut self.font_system,
            label_text,
            Attrs::new().family(Family::Monospace).color(if is_active {
                GlyphonColor::rgb(235, 246, 255)
            } else {
                GlyphonColor::rgb(175, 195, 212)
            }),
            Shaping::Advanced,
        );
        label_buf.shape_until_scroll(&mut self.font_system);

        // Optional Git branch badge buffer
        let branch_buf = effective_branch.map(|branch| {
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
            Vec::with_capacity(tab_rects.len());
        for (idx, &rect) in tab_rects.iter().enumerate() {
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
                    .color(if is_tab_active {
                        GlyphonColor::rgb(245, 251, 255)
                    } else {
                        GlyphonColor::rgb(155, 175, 195)
                    }),
                Shaping::Advanced,
            );
            buf.shape_until_scroll(&mut self.font_system);
            tab_buffers.push((buf, rect));
        }

        // Terminal content buffer: group contiguous color spans per row
        let mut term_spans: Vec<(String, (u8, u8, u8))> = Vec::with_capacity(max_rows * 4);
        for (row_idx, line) in snapshot.lines.iter().take(max_rows).enumerate() {
            if row_idx > 0 {
                term_spans.push(("\n".to_string(), (229, 229, 229)));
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
                        .family(Family::Monospace)
                        .color(GlyphonColor::rgb(*r, *g, *b)),
                )
            });
            term_buf.set_rich_text(&mut self.font_system, rich_iter, Shaping::Advanced);
        } else {
            term_buf.set_text(
                &mut self.font_system,
                "",
                Attrs::new().family(Family::Monospace),
                Shaping::Advanced,
            );
        }
        term_buf.shape_until_scroll(&mut self.font_system);

        // Assemble TextAreas
        let mut text_areas: Vec<TextArea<'_>> = Vec::with_capacity(2 + tab_buffers.len() + 1);
        text_areas.push(TextArea {
            buffer: &label_buf,
            left: label_x,
            top: 11.0,
            scale: 1.0,
            bounds: TextBounds {
                left: 0,
                top: 0,
                right: tex_w as i32,
                bottom: TAB_BAR_HEIGHT as i32,
            },
            default_color: GlyphonColor::rgb(235, 246, 255),
        });

        if let Some(ref bbuf) = branch_buf {
            text_areas.push(TextArea {
                buffer: bbuf,
                left: branch_x + 9.0,
                top: 12.0,
                scale: 1.0,
                bounds: TextBounds {
                    left: branch_x as i32,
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
                default_color: GlyphonColor::rgb(235, 245, 255),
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
            default_color: GlyphonColor::rgb(229, 229, 229),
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
                            r: (0.02 * a) as f64,
                            g: (0.035 * a) as f64,
                            b: (0.055 * a) as f64,
                            a: a as f64,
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

        cache.mark_clean(
            snapshot,
            header,
            overlay,
            glass_density,
            font_size,
            is_active,
        );
        Ok(true)
    }
}

/// Measure average horizontal advance of a monospace glyph at `font_size`.
fn measure_monospace_advance(font_system: &mut FontSystem, font_size: f32) -> f32 {
    let mut buf = GlyphonBuffer::new(font_system, Metrics::new(font_size, font_size * 1.33));
    buf.set_wrap(font_system, Wrap::None);
    buf.set_size(font_system, 1000.0, (font_size * 2.0).max(40.0));
    buf.set_text(
        font_system,
        "MMMMMMMMMM",
        Attrs::new().family(Family::Monospace),
        Shaping::Basic,
    );
    buf.shape_until_scroll(font_system);
    if let Some(run) = buf.layout_runs().next() {
        if !run.glyphs.is_empty() {
            let avg = run.line_w / (run.glyphs.len() as f32);
            if avg > 3.0 && avg < 48.0 {
                return avg;
            }
        }
    }
    font_size * 0.6
}

/// Approximate sRGB 0..255 channel to linear 0.0..1.0 for wgpu sRGB render targets.
fn srgb_u8_to_linear(v: u8) -> f32 {
    let s = (v as f32) / 255.0;
    if s <= 0.04045 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_dirty_tracking_hash_header() {
        let mut hasher = DefaultHasher::new();
        "test|main|/tmp".hash(&mut hasher);
        let hash1 = hasher.finish();

        let mut hasher = DefaultHasher::new();
        "test|develop|/tmp".hash(&mut hasher);
        let hash2 = hasher.finish();

        assert_ne!(hash1, hash2);
    }

    #[test]
    fn test_glass_density_quantization() {
        let bits1 = (0.78_f32 * 100.0).round() as u32;
        let bits2 = (0.78_f32 * 100.0).round() as u32;
        assert_eq!(bits1, bits2);

        let bits3 = (0.80_f32 * 100.0).round() as u32;
        assert_ne!(bits1, bits3);
    }

    #[test]
    fn test_tab_bar_rects_non_overlapping() {
        let rects = tab_bar_rects("prism-term", Some("main"), 3);
        assert_eq!(rects.len(), 3);
        for w in rects.windows(2) {
            assert!(w[0].0 + w[0].2 < w[1].0);
        }
    }

    #[test]
    fn test_compute_terminal_grid_3d_focus_and_zoom() {
        // Default 3D mode (1024x640, 15px)
        let (cols_3d, rows_3d) = compute_terminal_grid(1024, 640, 15.0);
        assert!(
            (100..=120).contains(&cols_3d) && (26..=32).contains(&rows_3d),
            "Unexpected 3D grid: {}x{}",
            cols_3d,
            rows_3d
        );

        // Focus mode (1916x976, 15px) must have substantially more cols & rows
        let (cols_focus, rows_focus) = compute_terminal_grid(1916, 976, 15.0);
        assert!(
            cols_focus > cols_3d + 60 && rows_focus > rows_3d + 10,
            "Focus grid {}x{} should exceed 3D grid {}x{}",
            cols_focus,
            rows_focus,
            cols_3d,
            rows_3d
        );

        // Zoomed-in font (22.5px) must yield fewer cols & rows than 15px
        let (cols_zoom, rows_zoom) = compute_terminal_grid(1024, 640, 22.5);
        assert!(
            cols_zoom < cols_3d && rows_zoom < rows_3d,
            "Zoomed grid {}x{} should be smaller than default {}x{}",
            cols_zoom,
            rows_zoom,
            cols_3d,
            rows_3d
        );

        // Tiny texture clamps to minimum 20x6
        assert_eq!(compute_terminal_grid(64, 64, 24.0), (20, 6));
    }
}
