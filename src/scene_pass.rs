//! Pass 2: 3D Scene Rendering with Transparent Wayland Surface & Bottom HUD
//! Renders 3D beveled glass slabs back-to-front with dynamic uniform offsets,
//! Depth32Float depth buffering, Pass 1 texture sampling, and glyphon 0.5 bottom HUD.

use crate::hud::HudOverlayGpu;
use crate::i18n::Lang;
use crate::layout::{PanelTransform, ViewMode, FOCUS_CAMERA_Z, SCENE_VFOV_DEG};
use crate::mesh::{build_beveled_slab, Vertex};
use crate::panel_pass::QuadVertex;
use crate::settings_panel::SettingsPanelView;
use crate::theme::{rgb_u8_to_f32, ColorSchemeMode, ThemeProfile};
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};
use glyphon::{FontSystem, SwashCache, TextAtlas, TextRenderer};
use std::num::NonZeroU64;
use wgpu::util::DeviceExt;

pub use crate::hud::*;
pub use crate::picking::*;

pub const SLAB_WIDTH: f32 = 1.6;
pub const SLAB_HEIGHT: f32 = 1.0;
pub const SLAB_DEPTH: f32 = 0.07;
pub const SLAB_BEVEL: f32 = 0.035;

/// Uniform buffer for beveled glass shader (strictly `#[repr(C)]`, 16-byte aligned, 224 bytes).
#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub struct GlassUniforms {
    pub mvp: [f32; 16],
    pub model: [f32; 16],
    pub camera_pos: [f32; 4],
    pub accent_color: [f32; 4],
    pub params: [f32; 4], // x=glass_density, y=opacity, z=is_active, w=time
    pub border_color: [f32; 4],
    pub glass_fx: [f32; 4], // [fresnel_strength, glow_intensity, reflection_strength, border_brightness]
    pub surface_fx: [f32; 4], // [window_opacity, reduced_transparency, is_light_mode, 0.0]
}

impl GlassUniforms {
    /// Verify `#[repr(C)]` 16-byte WGSL uniform alignment and exact 224-byte layout.
    pub fn verify_alignment() {
        assert_eq!(std::mem::size_of::<Self>(), 224);
        assert_eq!(std::mem::size_of::<Self>() % 16, 0);
        assert_eq!(std::mem::align_of::<Self>(), 4);
    }

    /// Create uniforms with default glass/surface parameters from glam matrices.
    #[allow(clippy::too_many_arguments)]
    pub fn from_matrices(
        mvp: Mat4,
        model: Mat4,
        camera_pos: Vec3,
        accent_color: Vec3,
        glass_density: f32,
        opacity: f32,
        is_active: bool,
        time: f32,
    ) -> Self {
        GlassUniforms {
            mvp: mvp.to_cols_array(),
            model: model.to_cols_array(),
            camera_pos: camera_pos.extend(1.0).to_array(),
            accent_color: accent_color.extend(1.0).to_array(),
            params: [
                glass_density,
                opacity,
                if is_active { 1.0 } else { 0.0 },
                time,
            ],
            border_color: accent_color.extend(1.0).to_array(),
            glass_fx: [1.0, 1.0, 1.0, 1.0],
            surface_fx: [0.95, 0.0, 0.0, 0.0],
        }
    }

    /// Create full Stage 2 uniforms from `ThemeProfile` and live runtime overrides.
    #[allow(clippy::too_many_arguments)]
    pub fn from_theme(
        mvp: Mat4,
        model: Mat4,
        camera_pos: Vec3,
        accent_color: Vec3,
        theme: &ThemeProfile,
        glass_density: f32,
        opacity: f32,
        window_opacity: f32,
        reduced_transparency: bool,
        is_active: bool,
        time: f32,
    ) -> Self {
        let border_u8 = if is_active {
            theme.ui.active_panel_border
        } else {
            theme.ui.inactive_panel_border
        };
        let border_rgb = Vec3::from_slice(&rgb_u8_to_f32(border_u8));
        let glass = theme.glass.clamped();
        let clamped_win_opacity = if window_opacity.is_finite() {
            window_opacity.clamp(0.35, 1.0)
        } else {
            glass.window_opacity
        };
        let clamped_density = if glass_density.is_finite() {
            glass_density.clamp(0.45, 0.98)
        } else {
            glass.glass_density
        };

        GlassUniforms {
            mvp: mvp.to_cols_array(),
            model: model.to_cols_array(),
            camera_pos: camera_pos.extend(1.0).to_array(),
            accent_color: accent_color.extend(1.0).to_array(),
            params: [
                clamped_density,
                opacity,
                if is_active { 1.0 } else { 0.0 },
                time,
            ],
            border_color: border_rgb.extend(1.0).to_array(),
            glass_fx: [
                glass.fresnel_strength,
                glass.glow_intensity,
                glass.reflection_strength,
                glass.border_brightness,
            ],
            surface_fx: [
                clamped_win_opacity,
                if reduced_transparency { 1.0 } else { 0.0 },
                if theme.mode == ColorSchemeMode::Light {
                    1.0
                } else {
                    0.0
                },
                0.0,
            ],
        }
    }
}

/// Draw item describing one panel in Pass 2.
pub struct PanelDrawItem<'a> {
    pub transform: PanelTransform,
    pub bind_group: &'a wgpu::BindGroup,
    pub is_active: bool,
}

/// 3D scene pass: beveled glass pipeline, dynamic per-panel uniforms, depth buffer, and bottom HUD.
pub struct ScenePass {
    render_pipeline: wgpu::RenderPipeline,
    vertex_buffer: wgpu::Buffer,
    index_buffer: wgpu::Buffer,
    index_count: u32,
    uniform_bind_group_layout: wgpu::BindGroupLayout,
    uniform_buffer: wgpu::Buffer,
    uniform_bind_group: wgpu::BindGroup,
    uniform_stride: u64,
    uniform_capacity: usize,
    depth_texture: wgpu::Texture,
    depth_view: wgpu::TextureView,
    // Bottom HUD & Help modal 2D overlay resources
    hud_bg_pipeline: wgpu::RenderPipeline,
    hud_viewport_buffer: wgpu::Buffer,
    hud_bg_bind_group: wgpu::BindGroup,
    hud_quad_buffer: wgpu::Buffer,
    hud_quad_capacity: usize,
    hud_font_system: FontSystem,
    hud_swash_cache: SwashCache,
    hud_text_atlas: TextAtlas,
    hud_text_renderer: TextRenderer,
    pub camera_distance: f32,
    pub camera_angle: f32,
    pub viewport_size: (u32, u32),
}

impl ScenePass {
    /// Create Pass 2 pipeline, upload beveled slab mesh buffers, create depth buffer & HUD renderer.
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        surface_format: wgpu::TextureFormat,
        panel_texture_layout: &wgpu::BindGroupLayout,
        width: u32,
        height: u32,
    ) -> Result<Self, String> {
        let width = width.max(1);
        let height = height.max(1);
        GlassUniforms::verify_alignment();

        // 1. Build and upload procedural beveled glass slab mesh
        let (vertices, indices) =
            build_beveled_slab(SLAB_WIDTH, SLAB_HEIGHT, SLAB_DEPTH, SLAB_BEVEL);
        let vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("beveled_slab_vertices"),
            contents: bytemuck::cast_slice(&vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let index_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("beveled_slab_indices"),
            contents: bytemuck::cast_slice(&indices),
            usage: wgpu::BufferUsages::INDEX,
        });
        let index_count = indices.len() as u32;

        // 2. Dynamic uniform buffer for per-panel GlassUniforms (@group(0) @binding(0))
        let min_align = device.limits().min_uniform_buffer_offset_alignment.max(16) as u64;
        let uniform_size = std::mem::size_of::<GlassUniforms>() as u64;
        let uniform_stride = align_up(uniform_size, min_align);
        let uniform_capacity = 32usize;

        let uniform_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("glass_dynamic_uniform_layout"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: NonZeroU64::new(uniform_size),
                    },
                    count: None,
                }],
            });

        let (uniform_buffer, uniform_bind_group) = create_dynamic_uniform_resources(
            device,
            &uniform_bind_group_layout,
            uniform_stride,
            uniform_capacity,
        );

        // 3. Compile bevel_glass.wgsl & build 3D render pipeline
        let shader_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("bevel_glass_shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/bevel_glass.wgsl").into()),
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("glass_scene_pipeline_layout"),
            bind_group_layouts: &[&uniform_bind_group_layout, panel_texture_layout],
            push_constant_ranges: &[],
        });

        let render_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("bevel_glass_pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader_module,
                entry_point: "vs_main",
                buffers: &[Vertex::buffer_layout()],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                strip_index_format: None,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: Some(wgpu::Face::Back),
                unclipped_depth: false,
                polygon_mode: wgpu::PolygonMode::Fill,
                conservative: false,
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: true,
                depth_compare: wgpu::CompareFunction::LessEqual,
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader_module,
                entry_point: "fs_main",
                targets: &[Some(wgpu::ColorTargetState {
                    format: surface_format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview: None,
        });

        // 4. Depth buffer
        let (depth_texture, depth_view) = create_depth_texture(device, width, height);

        // 5. Bottom HUD overlay pipeline (2D backdrop quad + glyphon 0.5 text)
        let hud_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("hud_2d_shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/panel_2d.wgsl").into()),
        });

        let hud_viewport_data: [f32; 4] = [width as f32, height as f32, 0.0, 0.0];
        let hud_viewport_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("hud_viewport_uniform"),
            contents: bytemuck::cast_slice(&hud_viewport_data),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let hud_bg_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("hud_bg_bind_group_layout"),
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

        let hud_bg_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("hud_bg_bind_group"),
            layout: &hud_bg_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: hud_viewport_buffer.as_entire_binding(),
            }],
        });

        let hud_bg_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("hud_bg_pipeline_layout"),
                bind_group_layouts: &[&hud_bg_layout],
                push_constant_ranges: &[],
            });

        let hud_bg_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("hud_bg_pipeline"),
            layout: Some(&hud_bg_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &hud_shader,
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
                module: &hud_shader,
                entry_point: "fs_main",
                targets: &[Some(wgpu::ColorTargetState {
                    format: surface_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview: None,
        });

        let hud_quad_capacity = 512usize;
        let hud_quad_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("hud_quad_vertices"),
            size: (hud_quad_capacity * std::mem::size_of::<QuadVertex>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let hud_font_system = FontSystem::new();
        let hud_swash_cache = SwashCache::new();
        let mut hud_text_atlas = TextAtlas::new(device, queue, surface_format);
        let hud_text_renderer = TextRenderer::new(
            &mut hud_text_atlas,
            device,
            wgpu::MultisampleState::default(),
            None,
        );

        Ok(ScenePass {
            render_pipeline,
            vertex_buffer,
            index_buffer,
            index_count,
            uniform_bind_group_layout,
            uniform_buffer,
            uniform_bind_group,
            uniform_stride,
            uniform_capacity,
            depth_texture,
            depth_view,
            hud_bg_pipeline,
            hud_viewport_buffer,
            hud_bg_bind_group,
            hud_quad_buffer,
            hud_quad_capacity,
            hud_font_system,
            hud_swash_cache,
            hud_text_atlas,
            hud_text_renderer,
            camera_distance: 4.15,
            camera_angle: 0.0,
            viewport_size: (width, height),
        })
    }

    /// Resize depth buffer and HUD viewport uniform to match new window/surface dimensions.
    pub fn resize(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, width: u32, height: u32) {
        let width = width.max(1);
        let height = height.max(1);
        GlassUniforms::verify_alignment();
        if self.viewport_size == (width, height) {
            return;
        }
        self.viewport_size = (width, height);
        let (depth_texture, depth_view) = create_depth_texture(device, width, height);
        self.depth_texture = depth_texture;
        self.depth_view = depth_view;

        let hud_viewport_data: [f32; 4] = [width as f32, height as f32, 0.0, 0.0];
        queue.write_buffer(
            &self.hud_viewport_buffer,
            0,
            bytemuck::cast_slice(&hud_viewport_data),
        );
    }

    /// Build perspective view-projection matrix and camera world position for a given view mode.
    pub fn build_camera_for_mode(&self, view_mode: ViewMode) -> (Mat4, Vec3) {
        let aspect = (self.viewport_size.0 as f32) / (self.viewport_size.1.max(1) as f32);
        let vfov = SCENE_VFOV_DEG.to_radians();

        let (camera_pos, target) = match view_mode {
            ViewMode::Orbit3D => (
                Vec3::new(
                    self.camera_distance * self.camera_angle.sin(),
                    0.22,
                    self.camera_distance * self.camera_angle.cos(),
                ),
                Vec3::new(0.0, -0.05, 0.0),
            ),
            ViewMode::Flip3D => (Vec3::new(0.45, 0.32, 3.85), Vec3::new(-0.35, 0.08, 0.0)),
            ViewMode::Grid => (Vec3::new(0.0, 0.0, 4.10), Vec3::new(0.0, -0.06, 0.0)),
            ViewMode::Focus => (Vec3::new(0.0, 0.0, FOCUS_CAMERA_Z), Vec3::ZERO),
        };

        let view = Mat4::look_at_rh(camera_pos, target, Vec3::Y);
        let proj = Mat4::perspective_rh(vfov, aspect, 0.1, 100.0);
        (proj * view, camera_pos)
    }

    /// Build default Orbit3D camera matrix.
    pub fn build_camera_matrix(&self) -> Mat4 {
        self.build_camera_for_mode(ViewMode::Orbit3D).0
    }

    /// Compute layout rectangles for all 9 localized clickable bottom HUD pill buttons.
    pub fn hud_buttons_for_viewport(
        viewport_w: u32,
        viewport_h: u32,
        lang: Lang,
    ) -> Vec<HudButton> {
        crate::hud::hud_buttons_for_viewport(viewport_w, viewport_h, lang)
    }

    /// Hit-test a screen-space pixel coordinate `(x, y)` against the bottom HUD pill buttons.
    pub fn pick_hud_button_in_viewport(
        viewport_w: u32,
        viewport_h: u32,
        lang: Lang,
        x: f32,
        y: f32,
    ) -> Option<HudAction> {
        crate::hud::pick_hud_button_in_viewport(viewport_w, viewport_h, lang, x, y)
    }

    /// Hit-test a screen-space pixel coordinate `(x, y)` against the bottom HUD pill buttons.
    pub fn pick_hud_button(&self, lang: Lang, x: f32, y: f32) -> Option<HudAction> {
        Self::pick_hud_button_in_viewport(self.viewport_size.0, self.viewport_size.1, lang, x, y)
    }

    /// Compute the centered frosted-glass help modal rectangle `(x, y, w, h)` above the HUD bar.
    pub fn help_modal_rect(viewport_w: u32, viewport_h: u32, lang: Lang) -> (f32, f32, f32, f32) {
        crate::hud::help_modal_rect(viewport_w, viewport_h, lang)
    }

    /// Check whether a screen-space click `(x, y)` lands inside the centered help modal card.
    pub fn is_point_in_help_modal(&self, lang: Lang, x: f32, y: f32) -> bool {
        let (mx, my, mw, mh) =
            Self::help_modal_rect(self.viewport_size.0, self.viewport_size.1, lang);
        x >= mx && x <= mx + mw && y >= my && y <= my + mh
    }

    /// Render the complete Pass 2 frame (all 3D glass panels sorted back-to-front + clickable bottom
    /// HUD pills + optional search bar + optional centered shortcuts help modal + optional settings panel
    /// + optional context menu) into `target_view` and submit to `queue`.
    #[allow(clippy::too_many_arguments)]
    pub fn render_scene(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target_view: &wgpu::TextureView,
        panels: &[PanelDrawItem<'_>],
        theme: &ThemeProfile,
        window_opacity: f32,
        reduced_transparency: bool,
        hud: &HudInfo<'_>,
        time: f32,
        show_help: bool,
        context_menu: Option<&ContextMenuView>,
        search_bar: Option<&SearchBarView<'_>>,
        settings_panel: Option<&SettingsPanelView<'_>>,
    ) -> Result<(), String> {
        // Grow dynamic uniform buffer if workspace has more panels than current capacity
        if panels.len() > self.uniform_capacity {
            let new_cap = panels.len().next_power_of_two();
            let (buf, bg) = create_dynamic_uniform_resources(
                device,
                &self.uniform_bind_group_layout,
                self.uniform_stride,
                new_cap,
            );
            self.uniform_buffer = buf;
            self.uniform_bind_group = bg;
            self.uniform_capacity = new_cap;
        }

        let (vp_matrix, camera_pos) = self.build_camera_for_mode(hud.view_mode);

        // Sort visible panels back-to-front by distance from camera so translucent glass composites cleanly
        let mut draw_order: Vec<usize> = (0..panels.len())
            .filter(|&i| panels[i].transform.opacity > 0.01)
            .collect();
        draw_order.sort_by(|&a, &b| {
            let da = panels[a].transform.position.distance_squared(camera_pos);
            let db = panels[b].transform.position.distance_squared(camera_pos);
            db.total_cmp(&da)
        });

        // Write each visible panel's GlassUniforms into its own dynamic slice BEFORE recording the pass
        let accent_vec = Vec3::from_slice(&hud.accent_rgb);
        for (slot, &panel_idx) in draw_order.iter().enumerate() {
            let item = &panels[panel_idx];
            let model = panel_model_matrix(&item.transform);
            let mvp = vp_matrix * model;
            let uniforms = GlassUniforms::from_theme(
                mvp,
                model,
                camera_pos,
                accent_vec,
                theme,
                hud.glass_density,
                item.transform.opacity,
                window_opacity,
                reduced_transparency,
                item.is_active,
                time,
            );
            let byte_offset = (slot as u64) * self.uniform_stride;
            queue.write_buffer(
                &self.uniform_buffer,
                byte_offset,
                bytemuck::cast_slice(&[uniforms]),
            );
        }

        // Prepare 2D screen-space overlay quads & text (Help modal, Search bar, Settings panel, bottom HUD bar + 9 pills, Context menu)
        let hud_quad_count = crate::hud::prepare_hud_overlay(
            device,
            queue,
            HudOverlayGpu {
                quad_buffer: &mut self.hud_quad_buffer,
                quad_capacity: &mut self.hud_quad_capacity,
                font_system: &mut self.hud_font_system,
                swash_cache: &mut self.hud_swash_cache,
                text_atlas: &mut self.hud_text_atlas,
                text_renderer: &mut self.hud_text_renderer,
            },
            self.viewport_size,
            theme,
            window_opacity,
            reduced_transparency,
            hud,
            show_help,
            context_menu,
            search_bar,
            settings_panel,
        )?;

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("scene_pass2_encoder"),
        });

        // Sub-pass A: 3D beveled glass slabs with depth testing & transparent clear
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("scene_3d_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });

            pass.set_pipeline(&self.render_pipeline);
            pass.set_vertex_buffer(0, self.vertex_buffer.slice(..));
            pass.set_index_buffer(self.index_buffer.slice(..), wgpu::IndexFormat::Uint16);

            for (slot, &panel_idx) in draw_order.iter().enumerate() {
                let dynamic_offset = (slot as u32) * (self.uniform_stride as u32);
                pass.set_bind_group(0, &self.uniform_bind_group, &[dynamic_offset]);
                pass.set_bind_group(1, panels[panel_idx].bind_group, &[]);
                pass.draw_indexed(0..self.index_count, 0, 0..1);
            }
        }

        // Sub-pass B: Bottom HUD overlay (preserves 3D scene via LoadOp::Load)
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("scene_hud_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });

            pass.set_pipeline(&self.hud_bg_pipeline);
            pass.set_bind_group(0, &self.hud_bg_bind_group, &[]);
            pass.set_vertex_buffer(0, self.hud_quad_buffer.slice(..));
            pass.draw(0..hud_quad_count, 0..1);

            self.hud_text_renderer
                .render(&self.hud_text_atlas, &mut pass)
                .map_err(|e| format!("HUD glyphon render error: {:?}", e))?;
        }

        queue.submit(std::iter::once(encoder.finish()));
        self.hud_text_atlas.trim();
        Ok(())
    }

    /// Ray-slab hit-test in 3D space. Returns `Some((panel_index, (u, v)))` for the front-most hit.
    pub fn pick_panel(
        &self,
        x: f32,
        y: f32,
        transforms: &[PanelTransform],
        view_mode: ViewMode,
    ) -> Option<(usize, (f32, f32))> {
        let (vp_matrix, _) = self.build_camera_for_mode(view_mode);
        pick_panel(x, y, transforms, vp_matrix, self.viewport_size)
    }

    /// Ray-slab hit-test returning flattened `(panel_index, u, v)` in `0.0..=1.0`.
    pub fn pick_panel_uv(
        &self,
        x: f32,
        y: f32,
        transforms: &[PanelTransform],
        view_mode: ViewMode,
    ) -> Option<(usize, f32, f32)> {
        let (vp_matrix, _) = self.build_camera_for_mode(view_mode);
        pick_panel_uv(x, y, transforms, vp_matrix, self.viewport_size)
    }
}

fn align_up(value: u64, align: u64) -> u64 {
    value.div_ceil(align) * align
}

fn create_dynamic_uniform_resources(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    stride: u64,
    capacity: usize,
) -> (wgpu::Buffer, wgpu::BindGroup) {
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("glass_dynamic_uniform_buffer"),
        size: stride * (capacity.max(1) as u64),
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("glass_dynamic_uniform_bind_group"),
        layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer: &buffer,
                offset: 0,
                size: NonZeroU64::new(std::mem::size_of::<GlassUniforms>() as u64),
            }),
        }],
    });

    (buffer, bind_group)
}

fn create_depth_texture(
    device: &wgpu::Device,
    width: u32,
    height: u32,
) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("scene_depth_texture"),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Depth32Float,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    (texture, view)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_glass_uniforms_alignment() {
        GlassUniforms::verify_alignment();
        assert_eq!(std::mem::size_of::<GlassUniforms>(), 224);
        assert_eq!(std::mem::size_of::<GlassUniforms>() % 16, 0);
        assert_eq!(std::mem::offset_of!(GlassUniforms, mvp), 0);
        assert_eq!(std::mem::offset_of!(GlassUniforms, model), 64);
        assert_eq!(std::mem::offset_of!(GlassUniforms, camera_pos), 128);
        assert_eq!(std::mem::offset_of!(GlassUniforms, accent_color), 144);
        assert_eq!(std::mem::offset_of!(GlassUniforms, params), 160);
        assert_eq!(std::mem::offset_of!(GlassUniforms, border_color), 176);
        assert_eq!(std::mem::offset_of!(GlassUniforms, glass_fx), 192);
        assert_eq!(std::mem::offset_of!(GlassUniforms, surface_fx), 208);
    }

    #[test]
    fn test_glass_uniforms_from_theme_active_and_inactive() {
        let amber = ThemeProfile::builtin("amber-hud").unwrap();
        let accent = Vec3::from_slice(&rgb_u8_to_f32(amber.ui.glass_accent));
        let active_u = GlassUniforms::from_theme(
            Mat4::IDENTITY,
            Mat4::IDENTITY,
            Vec3::new(0.0, 0.2, 4.15),
            accent,
            &amber,
            amber.glass.glass_density,
            1.0,
            0.88,
            true,
            true,
            1.5,
        );
        let expected_active_border = rgb_u8_to_f32(amber.ui.active_panel_border);
        assert_eq!(
            &active_u.border_color[..3],
            &expected_active_border[..],
            "Active panel should use active_panel_border"
        );
        assert_eq!(
            active_u.glass_fx,
            [
                amber.glass.fresnel_strength,
                amber.glass.glow_intensity,
                amber.glass.reflection_strength,
                amber.glass.border_brightness,
            ]
        );
        assert_eq!(active_u.surface_fx, [0.88, 1.0, 0.0, 0.0]);

        let mut light_theme = ThemeProfile::builtin("high-contrast").unwrap();
        light_theme.mode = ColorSchemeMode::Light;
        let inactive_u = GlassUniforms::from_theme(
            Mat4::IDENTITY,
            Mat4::IDENTITY,
            Vec3::new(0.0, 0.2, 4.15),
            accent,
            &light_theme,
            0.96,
            0.65,
            0.10, // should clamp to 0.35
            false,
            false,
            2.0,
        );
        let expected_inactive_border = rgb_u8_to_f32(light_theme.ui.inactive_panel_border);
        assert_eq!(
            &inactive_u.border_color[..3],
            &expected_inactive_border[..],
            "Inactive panel should use inactive_panel_border"
        );
        assert_eq!(inactive_u.surface_fx, [0.35, 0.0, 1.0, 0.0]);
    }

    #[test]
    fn test_glass_uniforms_creation() {
        let mvp = Mat4::IDENTITY;
        let model = Mat4::IDENTITY;
        let camera_pos = Vec3::new(1.0, 1.0, 1.0);
        let accent_color = Vec3::new(0.3, 0.76, 1.0);

        let uniforms = GlassUniforms::from_matrices(
            mvp,
            model,
            camera_pos,
            accent_color,
            0.78,
            0.9,
            true,
            0.5,
        );

        assert_eq!(uniforms.params[0], 0.78);
        assert_eq!(uniforms.params[1], 0.9);
        assert_eq!(uniforms.params[2], 1.0);
        assert_eq!(uniforms.params[3], 0.5);
    }
}
