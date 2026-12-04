//! Pass 2: 3D Scene Rendering with Transparent Wayland Surface & Bottom HUD
//! Renders 3D beveled glass slabs back-to-front with dynamic uniform offsets,
//! Depth32Float depth buffering, Pass 1 texture sampling, and glyphon 0.5 bottom HUD.

use crate::i18n::{self, Lang, TextKey};
use crate::layout::{PanelTransform, ViewMode, FOCUS_CAMERA_Z, SCENE_VFOV_DEG};
use crate::mesh::{build_beveled_slab, Vertex};
use crate::panel_pass::{
    push_quad, tab_bar_rects_for_width, QuadVertex, PANEL_TEX_HEIGHT, PANEL_TEX_WIDTH,
    TAB_BAR_HEIGHT,
};
use bytemuck::{Pod, Zeroable};
use glam::{EulerRot, Mat4, Quat, Vec3, Vec4};
use glyphon::{
    Attrs, Buffer as GlyphonBuffer, Color as GlyphonColor, Family, FontSystem, Metrics, Resolution,
    Shaping, SwashCache, TextArea, TextAtlas, TextBounds, TextRenderer, Wrap,
};
use std::num::NonZeroU64;
use wgpu::util::DeviceExt;

pub const SLAB_WIDTH: f32 = 1.6;
pub const SLAB_HEIGHT: f32 = 1.0;
pub const SLAB_DEPTH: f32 = 0.07;
pub const SLAB_BEVEL: f32 = 0.035;

pub const HUD_BAR_HEIGHT: f32 = 36.0;
pub const HUD_BOTTOM_MARGIN: f32 = 8.0;
pub const HUD_SIDE_MARGIN: f32 = 12.0;
pub const HUD_TOUCH_HIT_HEIGHT: f32 = 44.0;
pub const CONTEXT_MENU_ROW_HEIGHT: f32 = 30.0;
pub const CONTEXT_MENU_PAD_Y: f32 = 8.0;
pub const SEARCH_BAR_HEIGHT: f32 = 34.0;

/// Uniform buffer for beveled glass shader (16-byte aligned, 176 bytes).
#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub struct GlassUniforms {
    pub mvp: [f32; 16],
    pub model: [f32; 16],
    pub camera_pos: [f32; 4],
    pub accent_color: [f32; 4],
    pub params: [f32; 4], // x=glass_density, y=opacity, z=is_active, w=time
}

impl GlassUniforms {
    /// Create uniforms from glam matrices.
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
        }
    }
}

/// Build the 3D model matrix for a panel transform.
pub fn panel_model_matrix(transform: &PanelTransform) -> Mat4 {
    let rotation = Quat::from_euler(
        EulerRot::YXZ,
        transform.rotation_euler.y,
        transform.rotation_euler.x,
        transform.rotation_euler.z,
    );
    Mat4::from_scale_rotation_translation(transform.scale, rotation, transform.position)
}

/// Draw item describing one panel in Pass 2.
pub struct PanelDrawItem<'a> {
    pub transform: PanelTransform,
    pub bind_group: &'a wgpu::BindGroup,
    pub is_active: bool,
}

/// Clickable action triggered by a bottom HUD glass pill button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HudAction {
    Orbit,
    Flip,
    Grid,
    Focus,
    NewPanel,
    NewTab,
    CycleLanguage,
    ToggleHelp,
}

/// Screen-space geometry and label for one clickable HUD pill button.
#[derive(Debug, Clone, PartialEq)]
pub struct HudButton {
    pub action: HudAction,
    pub label: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Bottom HUD bar information rendered over the 3D scene.
pub struct HudInfo<'a> {
    pub view_mode: ViewMode,
    pub active_path: &'a str,
    pub git_branch: Option<&'a str>,
    pub glass_density: f32,
    pub font_size: f32,
    pub accent_rgb: [f32; 3],
    pub toast: Option<&'a str>,
    pub lang: Lang,
}

/// Action triggered by an item in the frosted glass RMB context menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextMenuAction {
    Copy,
    Paste,
    Search,
    NewTab,
    NewPanel,
    ToggleFocus,
    CloseTab,
}

/// View state for the frosted glass context menu overlay.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContextMenuView {
    pub x: f32,
    pub y: f32,
    pub hovered_idx: Option<usize>,
}

/// View state for the frosted glass scrollback search bar rendered above the bottom HUD.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchBarView<'a> {
    pub query: &'a str,
    pub match_count: usize,
    pub active_match: usize,
}

const CONTEXT_MENU_ITEMS: [(ContextMenuAction, TextKey); 7] = [
    (ContextMenuAction::Copy, TextKey::MenuCopy),
    (ContextMenuAction::Paste, TextKey::MenuPaste),
    (ContextMenuAction::Search, TextKey::MenuSearch),
    (ContextMenuAction::NewTab, TextKey::MenuNewTab),
    (ContextMenuAction::NewPanel, TextKey::MenuNewPanel),
    (ContextMenuAction::ToggleFocus, TextKey::MenuToggleFocus),
    (ContextMenuAction::CloseTab, TextKey::MenuCloseTab),
];

/// Compute the clamped screen-space rectangle `(x, y, w, h)` for the glass context menu.
pub fn context_menu_rect(
    anchor_x: f32,
    anchor_y: f32,
    viewport_w: u32,
    viewport_h: u32,
    lang: Lang,
) -> (f32, f32, f32, f32) {
    let vw = viewport_w.max(1) as f32;
    let vh = viewport_h.max(1) as f32;
    let max_chars = CONTEXT_MENU_ITEMS
        .iter()
        .map(|(_, key)| i18n::tr(lang, *key).chars().count())
        .max()
        .unwrap_or(14);
    let w = ((max_chars as f32) * 8.0 + 36.0)
        .clamp(184.0, 320.0)
        .min((vw - 16.0).max(120.0));
    let h = (CONTEXT_MENU_ITEMS.len() as f32) * CONTEXT_MENU_ROW_HEIGHT + 2.0 * CONTEXT_MENU_PAD_Y;
    let max_x = (vw - w - 8.0).max(8.0);
    let max_y = (vh - HUD_BAR_HEIGHT - HUD_BOTTOM_MARGIN - h - 6.0).max(8.0);
    let x = anchor_x.clamp(8.0, max_x);
    let y = anchor_y.clamp(8.0, max_y);
    (x, y, w, h)
}

/// Hit-test a screen-space coordinate `(x, y)` against the context menu rows, returning row index.
pub fn pick_context_menu_index(
    menu: &ContextMenuView,
    viewport_w: u32,
    viewport_h: u32,
    lang: Lang,
    x: f32,
    y: f32,
) -> Option<usize> {
    let (mx, my, mw, mh) = context_menu_rect(menu.x, menu.y, viewport_w, viewport_h, lang);
    if x < mx || x > mx + mw || y < my || y > my + mh {
        return None;
    }
    let rel_y = y - (my + CONTEXT_MENU_PAD_Y);
    if rel_y < 0.0 {
        return None;
    }
    let idx = (rel_y / CONTEXT_MENU_ROW_HEIGHT).floor() as usize;
    if idx < CONTEXT_MENU_ITEMS.len() {
        Some(idx)
    } else {
        None
    }
}

/// Hit-test a screen-space coordinate `(x, y)` against the glass context menu items.
pub fn pick_context_menu_item(
    menu: &ContextMenuView,
    viewport_w: u32,
    viewport_h: u32,
    lang: Lang,
    x: f32,
    y: f32,
) -> Option<ContextMenuAction> {
    pick_context_menu_index(menu, viewport_w, viewport_h, lang, x, y)
        .map(|idx| CONTEXT_MENU_ITEMS[idx].0)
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

    /// Compute layout rectangles for all 8 localized clickable bottom HUD pill buttons.
    /// Pill widths are computed dynamically from character count so EN/PL/DE/ES/FR labels never clip or overlap.
    pub fn hud_buttons_for_viewport(
        viewport_w: u32,
        viewport_h: u32,
        lang: Lang,
    ) -> Vec<HudButton> {
        let vw_f = viewport_w.max(1) as f32;
        let vh_f = viewport_h.max(1) as f32;
        let hud_y = (vh_f - HUD_BAR_HEIGHT - HUD_BOTTOM_MARGIN).max(0.0);
        let hud_w = (vw_f - 2.0 * HUD_SIDE_MARGIN).max(120.0);

        let specs: [(HudAction, String); 8] = [
            (
                HudAction::Orbit,
                format!("F1 {}", i18n::tr(lang, TextKey::HudOrbit)),
            ),
            (
                HudAction::Flip,
                format!("F2 {}", i18n::tr(lang, TextKey::HudFlip)),
            ),
            (
                HudAction::Grid,
                format!("F3 {}", i18n::tr(lang, TextKey::HudGrid)),
            ),
            (
                HudAction::Focus,
                format!("F4 {}", i18n::tr(lang, TextKey::HudFocus)),
            ),
            (
                HudAction::NewPanel,
                format!("+ {}", i18n::tr(lang, TextKey::HudNewPanel)),
            ),
            (
                HudAction::NewTab,
                format!("+ {}", i18n::tr(lang, TextKey::HudNewTab)),
            ),
            (HudAction::CycleLanguage, format!("[{}]", lang.badge())),
            (
                HudAction::ToggleHelp,
                format!("? {}", i18n::tr(lang, TextKey::HudHelp)),
            ),
        ];

        let base_widths: Vec<f32> = specs
            .iter()
            .map(|(_, label)| ((label.chars().count() as f32) * 7.6 + 20.0).max(46.0))
            .collect();

        let gap = 6.0_f32;
        let group_gap = 6.0_f32;
        let pad_x = 8.0_f32;
        let total_gaps = gap * (specs.len() as f32 - 1.0) + 2.0 * group_gap;
        let base_total_w: f32 = base_widths.iter().sum();
        let avail_for_pills = (hud_w - 2.0 * pad_x - total_gaps).max(160.0);
        let scale = (avail_for_pills / base_total_w).min(1.0);

        let pill_h = 24.0_f32;
        let pill_y = hud_y + (HUD_BAR_HEIGHT - pill_h) * 0.5;
        let mut x = HUD_SIDE_MARGIN + pad_x;
        let mut buttons = Vec::with_capacity(specs.len());

        for (idx, ((action, label), base_w)) in specs.into_iter().zip(base_widths).enumerate() {
            if idx == 4 || idx == 6 {
                x += group_gap;
            }
            let w = (base_w * scale).max(18.0);
            buttons.push(HudButton {
                action,
                label,
                x,
                y: pill_y,
                w,
                h: pill_h,
            });
            x += w + gap;
        }
        buttons
    }

    /// Hit-test a screen-space pixel coordinate `(x, y)` against the bottom HUD pill buttons.
    /// Uses a touch-friendly vertical hit zone (`>= 44.0px` from bottom viewport edge).
    pub fn pick_hud_button_in_viewport(
        viewport_w: u32,
        viewport_h: u32,
        lang: Lang,
        x: f32,
        y: f32,
    ) -> Option<HudAction> {
        let vh_f = viewport_h.max(1) as f32;
        let touch_hit_top = (vh_f - HUD_TOUCH_HIT_HEIGHT).max(0.0);
        if y < touch_hit_top || y > vh_f {
            return None;
        }
        for btn in Self::hud_buttons_for_viewport(viewport_w, viewport_h, lang) {
            if x >= btn.x && x <= btn.x + btn.w {
                return Some(btn.action);
            }
        }
        None
    }

    /// Hit-test a screen-space pixel coordinate `(x, y)` against the bottom HUD pill buttons.
    pub fn pick_hud_button(&self, lang: Lang, x: f32, y: f32) -> Option<HudAction> {
        Self::pick_hud_button_in_viewport(self.viewport_size.0, self.viewport_size.1, lang, x, y)
    }

    /// Compute the centered frosted-glass help modal rectangle `(x, y, w, h)` above the HUD bar,
    /// sized dynamically from `i18n::help_rows(lang)` so German/Polish/French/Spanish rows never clip.
    pub fn help_modal_rect(viewport_w: u32, viewport_h: u32, lang: Lang) -> (f32, f32, f32, f32) {
        let vw = viewport_w.max(1) as f32;
        let vh = viewport_h.max(1) as f32;
        let usable_h = (vh - HUD_BAR_HEIGHT - HUD_BOTTOM_MARGIN).max(160.0);

        let rows = i18n::help_rows(lang);
        let max_key_chars = rows
            .iter()
            .map(|(k, _)| k.chars().count())
            .max()
            .unwrap_or(18);
        let max_desc_chars = rows
            .iter()
            .map(|(_, d)| d.chars().count())
            .max()
            .unwrap_or(32);
        let key_col_chars = max_key_chars + 3;
        let total_chars = key_col_chars + max_desc_chars;
        let desired_w = ((total_chars as f32) * 7.8 + 56.0).clamp(660.0, 920.0);

        let row_h = 21.0_f32;
        let desired_h = (64.0 + (rows.len() as f32) * row_h + 14.0).clamp(380.0, 620.0);

        let w = desired_w.min((vw - 32.0).max(240.0));
        let h = desired_h.min((usable_h - 20.0).max(200.0));
        let x = ((vw - w) * 0.5).max(8.0);
        let y = ((usable_h - h) * 0.5).max(10.0);
        (x, y, w, h)
    }

    /// Check whether a screen-space click `(x, y)` lands inside the centered help modal card.
    pub fn is_point_in_help_modal(&self, lang: Lang, x: f32, y: f32) -> bool {
        let (mx, my, mw, mh) =
            Self::help_modal_rect(self.viewport_size.0, self.viewport_size.1, lang);
        x >= mx && x <= mx + mw && y >= my && y <= my + mh
    }

    /// Render the complete Pass 2 frame (all 3D glass panels sorted back-to-front + clickable bottom
    /// HUD pills + optional search bar + optional centered shortcuts help modal + optional context menu)
    /// into `target_view` and submit to `queue`.
    #[allow(clippy::too_many_arguments)]
    pub fn render_scene(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target_view: &wgpu::TextureView,
        panels: &[PanelDrawItem<'_>],
        hud: &HudInfo<'_>,
        time: f32,
        show_help: bool,
        context_menu: Option<&ContextMenuView>,
        search_bar: Option<&SearchBarView<'_>>,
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
            let uniforms = GlassUniforms::from_matrices(
                mvp,
                model,
                camera_pos,
                accent_vec,
                hud.glass_density,
                item.transform.opacity,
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

        // Prepare 2D screen-space overlay quads (Help modal, Search bar, bottom HUD bar + 8 pills, Context menu)
        let (vw, vh) = self.viewport_size;
        let vw_f = vw as f32;
        let vh_f = vh as f32;
        let hud_y = (vh_f - HUD_BAR_HEIGHT - HUD_BOTTOM_MARGIN).max(0.0);
        let hud_w = (vw_f - 2.0 * HUD_SIDE_MARGIN).max(120.0);
        let accent = hud.accent_rgb;
        let lang = hud.lang;

        let mut hud_quads: Vec<QuadVertex> = Vec::with_capacity(320);

        // Optional centered frosted dark-glass Shortcuts Help Modal
        let help_rows = i18n::help_rows(lang);
        let help_row_h = 21.0_f32;
        let modal_rect = if show_help {
            let (mx, my, mw, mh) = Self::help_modal_rect(vw, vh, lang);

            // Dimmed dark backdrop over the 3D scene above the bottom HUD bar
            push_quad(
                &mut hud_quads,
                0.0,
                0.0,
                vw_f,
                hud_y,
                [0.006, 0.012, 0.022, 0.62],
            );

            // Frosted dark-glass modal card body
            push_quad(&mut hud_quads, mx, my, mw, mh, [0.016, 0.028, 0.048, 0.94]);

            // Crisp 2px top Omarchy accent bar
            push_quad(
                &mut hud_quads,
                mx,
                my,
                mw,
                2.0,
                [accent[0], accent[1], accent[2], 0.98],
            );

            // Subtle 1px left, right, bottom glass border
            let border_col = [
                (accent[0] * 0.55 + 0.25).min(1.0),
                (accent[1] * 0.55 + 0.25).min(1.0),
                (accent[2] * 0.55 + 0.25).min(1.0),
                0.34,
            ];
            push_quad(&mut hud_quads, mx, my + 2.0, 1.0, mh - 2.0, border_col);
            push_quad(
                &mut hud_quads,
                mx + mw - 1.0,
                my + 2.0,
                1.0,
                mh - 2.0,
                border_col,
            );
            push_quad(&mut hud_quads, mx, my + mh - 1.0, mw, 1.0, border_col);

            // Header separator line
            push_quad(
                &mut hud_quads,
                mx + 16.0,
                my + 46.0,
                (mw - 32.0).max(20.0),
                1.0,
                [accent[0], accent[1], accent[2], 0.35],
            );

            // Subtle alternating row stripes for scannable localized shortcut table
            for row_idx in (0..help_rows.len()).step_by(2) {
                let ry = my + 56.0 + (row_idx as f32) * help_row_h;
                if ry + help_row_h - 2.0 < my + mh - 8.0 {
                    push_quad(
                        &mut hud_quads,
                        mx + 14.0,
                        ry,
                        (mw - 28.0).max(20.0),
                        help_row_h - 1.0,
                        [0.04, 0.07, 0.11, 0.34],
                    );
                }
            }

            Some((mx, my, mw, mh))
        } else {
            None
        };

        // Optional Glass Search Bar right above bottom HUD
        let search_rect = search_bar.map(|_| {
            let sx = HUD_SIDE_MARGIN;
            let sy = (hud_y - SEARCH_BAR_HEIGHT - 6.0).max(8.0);
            let sw = hud_w;
            let sh = SEARCH_BAR_HEIGHT;

            push_quad(&mut hud_quads, sx, sy, sw, sh, [0.015, 0.026, 0.046, 0.92]);
            push_quad(
                &mut hud_quads,
                sx,
                sy,
                sw,
                2.0,
                [accent[0], accent[1], accent[2], 0.95],
            );
            let border_col = [
                accent[0] * 0.6 + 0.2,
                accent[1] * 0.6 + 0.2,
                accent[2] * 0.6 + 0.2,
                0.35,
            ];
            push_quad(&mut hud_quads, sx, sy + 2.0, 1.0, sh - 2.0, border_col);
            push_quad(
                &mut hud_quads,
                sx + sw - 1.0,
                sy + 2.0,
                1.0,
                sh - 2.0,
                border_col,
            );
            push_quad(&mut hud_quads, sx, sy + sh - 1.0, sw, 1.0, border_col);
            (sx, sy, sw, sh)
        });

        // Subtle translucent bottom HUD bar background (36px tall)
        push_quad(
            &mut hud_quads,
            HUD_SIDE_MARGIN,
            hud_y,
            hud_w,
            HUD_BAR_HEIGHT,
            [0.015, 0.025, 0.042, 0.80],
        );
        // Crisp 1.5px top accent hairline on HUD bar
        push_quad(
            &mut hud_quads,
            HUD_SIDE_MARGIN,
            hud_y,
            hud_w,
            1.5,
            [accent[0], accent[1], accent[2], 0.65],
        );

        // 8 localized clickable glass pill buttons
        let hud_buttons = Self::hud_buttons_for_viewport(vw, vh, lang);
        for btn in &hud_buttons {
            let is_pill_active = match btn.action {
                HudAction::Orbit => hud.view_mode == ViewMode::Orbit3D,
                HudAction::Flip => hud.view_mode == ViewMode::Flip3D,
                HudAction::Grid => hud.view_mode == ViewMode::Grid,
                HudAction::Focus => hud.view_mode == ViewMode::Focus,
                HudAction::ToggleHelp => show_help,
                HudAction::NewPanel | HudAction::NewTab | HudAction::CycleLanguage => false,
            };

            if is_pill_active {
                // Live Omarchy accent glass fill + bright 2px top border
                push_quad(
                    &mut hud_quads,
                    btn.x,
                    btn.y,
                    btn.w,
                    btn.h,
                    [accent[0] * 0.36, accent[1] * 0.36, accent[2] * 0.36, 0.78],
                );
                push_quad(
                    &mut hud_quads,
                    btn.x,
                    btn.y,
                    btn.w,
                    2.0,
                    [accent[0], accent[1], accent[2], 0.98],
                );
                push_quad(
                    &mut hud_quads,
                    btn.x,
                    btn.y + btn.h - 1.0,
                    btn.w,
                    1.0,
                    [accent[0] * 0.7, accent[1] * 0.7, accent[2] * 0.7, 0.45],
                );
            } else {
                // Translucent smoked glass pill + subtle top specular edge
                push_quad(
                    &mut hud_quads,
                    btn.x,
                    btn.y,
                    btn.w,
                    btn.h,
                    [0.06, 0.09, 0.14, 0.58],
                );
                push_quad(
                    &mut hud_quads,
                    btn.x,
                    btn.y,
                    btn.w,
                    1.0,
                    [0.65, 0.80, 0.92, 0.22],
                );
            }
        }

        // Right-side compact status / temporary 2-second toast area
        let pills_right_x = hud_buttons
            .last()
            .map(|b| b.x + b.w)
            .unwrap_or(HUD_SIDE_MARGIN + 8.0);
        let status_left = pills_right_x + 14.0;
        let status_right = HUD_SIDE_MARGIN + hud_w - 16.0;
        let status_avail_w = (status_right - status_left).max(0.0);

        if let Some(toast_msg) = hud.toast {
            if status_avail_w > 60.0 {
                let toast_w = ((toast_msg.chars().count() as f32) * 7.8 + 22.0)
                    .min(status_avail_w)
                    .max(60.0);
                let toast_x = status_right - toast_w;
                let toast_y = hud_y + 6.0;
                push_quad(
                    &mut hud_quads,
                    toast_x,
                    toast_y,
                    toast_w,
                    24.0,
                    [accent[0] * 0.34, accent[1] * 0.34, accent[2] * 0.34, 0.76],
                );
                push_quad(
                    &mut hud_quads,
                    toast_x,
                    toast_y,
                    toast_w,
                    1.5,
                    [accent[0], accent[1], accent[2], 0.95],
                );
            }
        }

        // Optional Frosted Glass Context Menu (rendered on top of everything)
        let menu_rect = context_menu.map(|menu| {
            let (cx, cy, cw, ch) = context_menu_rect(menu.x, menu.y, vw, vh, lang);
            // Dark frosted glass card
            push_quad(&mut hud_quads, cx, cy, cw, ch, [0.014, 0.025, 0.044, 0.95]);
            // Crisp 2px accent top bar
            push_quad(
                &mut hud_quads,
                cx,
                cy,
                cw,
                2.0,
                [accent[0], accent[1], accent[2], 0.98],
            );
            // 1px glass border
            let border_col = [
                (accent[0] * 0.55 + 0.25).min(1.0),
                (accent[1] * 0.55 + 0.25).min(1.0),
                (accent[2] * 0.55 + 0.25).min(1.0),
                0.38,
            ];
            push_quad(&mut hud_quads, cx, cy + 2.0, 1.0, ch - 2.0, border_col);
            push_quad(
                &mut hud_quads,
                cx + cw - 1.0,
                cy + 2.0,
                1.0,
                ch - 2.0,
                border_col,
            );
            push_quad(&mut hud_quads, cx, cy + ch - 1.0, cw, 1.0, border_col);

            // Hovered row highlight
            if let Some(h_idx) = menu.hovered_idx {
                if h_idx < CONTEXT_MENU_ITEMS.len() {
                    let ry = cy + CONTEXT_MENU_PAD_Y + (h_idx as f32) * CONTEXT_MENU_ROW_HEIGHT;
                    push_quad(
                        &mut hud_quads,
                        cx + 4.0,
                        ry + 1.0,
                        (cw - 8.0).max(20.0),
                        CONTEXT_MENU_ROW_HEIGHT - 2.0,
                        [accent[0] * 0.36, accent[1] * 0.36, accent[2] * 0.36, 0.76],
                    );
                }
            }

            // Subtle section dividers (after Search and before CloseTab)
            for sep_idx in [3usize, 6usize] {
                let sy = cy + CONTEXT_MENU_PAD_Y + (sep_idx as f32) * CONTEXT_MENU_ROW_HEIGHT;
                push_quad(
                    &mut hud_quads,
                    cx + 10.0,
                    sy,
                    (cw - 20.0).max(16.0),
                    1.0,
                    [accent[0], accent[1], accent[2], 0.24],
                );
            }

            (cx, cy, cw, ch, menu.hovered_idx)
        });

        // Grow HUD quad buffer if needed and upload
        if hud_quads.len() > self.hud_quad_capacity {
            let new_cap = hud_quads.len().next_power_of_two();
            self.hud_quad_buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("hud_quad_vertices"),
                size: (new_cap * std::mem::size_of::<QuadVertex>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.hud_quad_capacity = new_cap;
        }
        if !hud_quads.is_empty() {
            queue.write_buffer(&self.hud_quad_buffer, 0, bytemuck::cast_slice(&hud_quads));
        }

        // Prepare glyphon 0.5 text buffers for all pills, status/toast, search bar, help modal, and context menu
        let accent_glyphon = GlyphonColor::rgb(
            (accent[0].clamp(0.0, 1.0) * 255.0) as u8,
            (accent[1].clamp(0.0, 1.0) * 255.0) as u8,
            (accent[2].clamp(0.0, 1.0) * 255.0) as u8,
        );

        let mut pill_buffers: Vec<(GlyphonBuffer, HudButton)> =
            Vec::with_capacity(hud_buttons.len());
        for btn in &hud_buttons {
            let is_pill_active = match btn.action {
                HudAction::Orbit => hud.view_mode == ViewMode::Orbit3D,
                HudAction::Flip => hud.view_mode == ViewMode::Flip3D,
                HudAction::Grid => hud.view_mode == ViewMode::Grid,
                HudAction::Focus => hud.view_mode == ViewMode::Focus,
                HudAction::ToggleHelp => show_help,
                HudAction::NewPanel | HudAction::NewTab | HudAction::CycleLanguage => false,
            };
            let mut buf = GlyphonBuffer::new(&mut self.hud_font_system, Metrics::new(12.0, 16.0));
            buf.set_wrap(&mut self.hud_font_system, Wrap::None);
            buf.set_size(&mut self.hud_font_system, (btn.w - 6.0).max(16.0), 18.0);
            buf.set_text(
                &mut self.hud_font_system,
                &btn.label,
                Attrs::new()
                    .family(Family::Monospace)
                    .color(if is_pill_active {
                        GlyphonColor::rgb(248, 252, 255)
                    } else {
                        GlyphonColor::rgb(196, 214, 230)
                    }),
                Shaping::Advanced,
            );
            buf.shape_until_scroll(&mut self.hud_font_system);
            pill_buffers.push((buf, btn.clone()));
        }

        let status_buf_and_x = if status_avail_w > 60.0 {
            let (status_text, status_color, text_x) = if let Some(toast_msg) = hud.toast {
                let toast_w = ((toast_msg.chars().count() as f32) * 7.8 + 22.0)
                    .min(status_avail_w)
                    .max(60.0);
                let toast_x = status_right - toast_w + 10.0;
                (
                    toast_msg.to_string(),
                    GlyphonColor::rgb(245, 252, 255),
                    toast_x,
                )
            } else {
                let compact_dir = compact_path_label(hud.active_path);
                let branch_part = hud
                    .git_branch
                    .map(|b| format!(" · {}", b))
                    .unwrap_or_default();
                let glass_pct = (hud.glass_density * 100.0).round() as u32;
                let font_str = if (hud.font_size - hud.font_size.round()).abs() < 0.05 {
                    format!("{:.0}px", hud.font_size)
                } else {
                    format!("{:.1}px", hud.font_size)
                };
                let text = format!(
                    "{}{} · {}% · {}",
                    compact_dir, branch_part, glass_pct, font_str
                );
                let est_w = (text.chars().count() as f32) * 7.4;
                let aligned_x = (status_right - est_w).max(status_left);
                (text, GlyphonColor::rgb(198, 218, 235), aligned_x)
            };

            let mut sbuf = GlyphonBuffer::new(&mut self.hud_font_system, Metrics::new(12.5, 17.0));
            sbuf.set_wrap(&mut self.hud_font_system, Wrap::None);
            sbuf.set_size(&mut self.hud_font_system, status_avail_w, 20.0);
            sbuf.set_text(
                &mut self.hud_font_system,
                &status_text,
                Attrs::new().family(Family::Monospace).color(status_color),
                Shaping::Advanced,
            );
            sbuf.shape_until_scroll(&mut self.hud_font_system);
            Some((sbuf, text_x))
        } else {
            None
        };

        // Optional localized Help modal text buffers
        let help_buffers = modal_rect.map(|(mx, my, mw, mh)| {
            let mut title_buf =
                GlyphonBuffer::new(&mut self.hud_font_system, Metrics::new(15.5, 22.0));
            title_buf.set_wrap(&mut self.hud_font_system, Wrap::None);
            title_buf.set_size(&mut self.hud_font_system, (mw - 36.0).max(80.0), 26.0);
            title_buf.set_text(
                &mut self.hud_font_system,
                i18n::tr(lang, TextKey::HelpTitle),
                Attrs::new()
                    .family(Family::Monospace)
                    .color(GlyphonColor::rgb(240, 249, 255)),
                Shaping::Advanced,
            );
            title_buf.shape_until_scroll(&mut self.hud_font_system);

            let mut hint_buf =
                GlyphonBuffer::new(&mut self.hud_font_system, Metrics::new(11.5, 16.0));
            hint_buf.set_wrap(&mut self.hud_font_system, Wrap::None);
            hint_buf.set_size(&mut self.hud_font_system, (mw - 36.0).max(80.0), 20.0);
            hint_buf.set_text(
                &mut self.hud_font_system,
                i18n::tr(lang, TextKey::HelpCloseHint),
                Attrs::new()
                    .family(Family::Monospace)
                    .color(GlyphonColor::rgb(152, 182, 204)),
                Shaping::Advanced,
            );
            hint_buf.shape_until_scroll(&mut self.hud_font_system);

            let max_key_chars = help_rows
                .iter()
                .map(|(k, _)| k.chars().count())
                .max()
                .unwrap_or(18);
            let key_col_chars = max_key_chars + 3;

            let mut rich_spans: Vec<(String, GlyphonColor)> =
                Vec::with_capacity(help_rows.len() * 3);
            for (idx, &(keys, desc)) in help_rows.iter().enumerate() {
                if idx > 0 {
                    rich_spans.push(("\n".to_string(), GlyphonColor::rgb(220, 236, 248)));
                }
                let pad_len = key_col_chars.saturating_sub(keys.chars().count());
                let padded_key = format!("{}{}", keys, " ".repeat(pad_len));
                rich_spans.push((padded_key, accent_glyphon));
                rich_spans.push((desc.to_string(), GlyphonColor::rgb(225, 238, 250)));
            }

            let mut body_buf =
                GlyphonBuffer::new(&mut self.hud_font_system, Metrics::new(12.5, help_row_h));
            body_buf.set_wrap(&mut self.hud_font_system, Wrap::None);
            body_buf.set_size(
                &mut self.hud_font_system,
                (mw - 36.0).max(80.0),
                (mh - 64.0).max(60.0),
            );
            let rich_iter = rich_spans.iter().map(|(text, color)| {
                (
                    text.as_str(),
                    Attrs::new().family(Family::Monospace).color(*color),
                )
            });
            body_buf.set_rich_text(&mut self.hud_font_system, rich_iter, Shaping::Advanced);
            body_buf.shape_until_scroll(&mut self.hud_font_system);

            (title_buf, hint_buf, body_buf, (mx, my, mw, mh))
        });

        // Optional Glass Search Bar text buffers
        let search_buffers = search_bar
            .zip(search_rect)
            .map(|(search, (sx, sy, sw, sh))| {
                let prompt = i18n::tr(lang, TextKey::SearchPrompt);
                let count_text = if search.query.is_empty() {
                    String::new()
                } else if search.match_count == 0 {
                    format!("  [{}]", i18n::tr(lang, TextKey::SearchNoMatches))
                } else {
                    format!("  [{}/{}]", search.active_match + 1, search.match_count)
                };
                let left_str = format!("{}{}|{}", prompt, search.query, count_text);

                let mut left_buf =
                    GlyphonBuffer::new(&mut self.hud_font_system, Metrics::new(13.0, 18.0));
                left_buf.set_wrap(&mut self.hud_font_system, Wrap::None);
                left_buf.set_size(&mut self.hud_font_system, (sw - 24.0).max(80.0), 22.0);
                left_buf.set_text(
                    &mut self.hud_font_system,
                    &left_str,
                    Attrs::new()
                        .family(Family::Monospace)
                        .color(GlyphonColor::rgb(240, 249, 255)),
                    Shaping::Advanced,
                );
                left_buf.shape_until_scroll(&mut self.hud_font_system);

                let hints = i18n::tr(lang, TextKey::SearchHints);
                let hints_w = (hints.chars().count() as f32) * 7.2;
                let left_w = (left_str.chars().count() as f32) * 7.8;
                let hints_buf = if sw - left_w - 48.0 > hints_w.min(180.0) {
                    let mut hbuf =
                        GlyphonBuffer::new(&mut self.hud_font_system, Metrics::new(11.5, 16.0));
                    hbuf.set_wrap(&mut self.hud_font_system, Wrap::None);
                    hbuf.set_size(
                        &mut self.hud_font_system,
                        (sw - left_w - 36.0).max(60.0),
                        20.0,
                    );
                    hbuf.set_text(
                        &mut self.hud_font_system,
                        hints,
                        Attrs::new()
                            .family(Family::Monospace)
                            .color(GlyphonColor::rgb(156, 184, 206)),
                        Shaping::Advanced,
                    );
                    hbuf.shape_until_scroll(&mut self.hud_font_system);
                    let hx = (sx + sw - hints_w - 14.0).max(sx + left_w + 24.0);
                    Some((hbuf, hx))
                } else {
                    None
                };

                (left_buf, hints_buf, (sx, sy, sw, sh))
            });

        // Optional Glass Context Menu item text buffers
        let menu_buffers = menu_rect.map(|(cx, cy, cw, ch, hovered_idx)| {
            let mut item_bufs: Vec<(GlyphonBuffer, usize)> =
                Vec::with_capacity(CONTEXT_MENU_ITEMS.len());
            for (idx, &(_, key)) in CONTEXT_MENU_ITEMS.iter().enumerate() {
                let is_hovered = hovered_idx == Some(idx);
                let mut buf =
                    GlyphonBuffer::new(&mut self.hud_font_system, Metrics::new(13.0, 18.0));
                buf.set_wrap(&mut self.hud_font_system, Wrap::None);
                buf.set_size(&mut self.hud_font_system, (cw - 24.0).max(60.0), 22.0);
                buf.set_text(
                    &mut self.hud_font_system,
                    i18n::tr(lang, key),
                    Attrs::new().family(Family::Monospace).color(if is_hovered {
                        GlyphonColor::rgb(250, 253, 255)
                    } else {
                        GlyphonColor::rgb(212, 228, 242)
                    }),
                    Shaping::Advanced,
                );
                buf.shape_until_scroll(&mut self.hud_font_system);
                item_bufs.push((buf, idx));
            }
            (item_bufs, (cx, cy, cw, ch))
        });

        // Assemble TextAreas
        let mut text_areas: Vec<TextArea<'_>> = Vec::with_capacity(pill_buffers.len() + 16);
        for (buf, btn) in &pill_buffers {
            let approx_text_w = (btn.label.chars().count() as f32) * 7.2;
            let text_left = btn.x + ((btn.w - approx_text_w) * 0.5).max(5.0);
            text_areas.push(TextArea {
                buffer: buf,
                left: text_left,
                top: btn.y + 4.0,
                scale: 1.0,
                bounds: TextBounds {
                    left: btn.x as i32,
                    top: btn.y as i32,
                    right: (btn.x + btn.w - 2.0) as i32,
                    bottom: (btn.y + btn.h) as i32,
                },
                default_color: GlyphonColor::rgb(222, 238, 250),
            });
        }

        if let Some((ref sbuf, text_x)) = status_buf_and_x {
            text_areas.push(TextArea {
                buffer: sbuf,
                left: text_x,
                top: hud_y + 9.0,
                scale: 1.0,
                bounds: TextBounds {
                    left: status_left as i32,
                    top: hud_y as i32,
                    right: status_right as i32,
                    bottom: (hud_y + HUD_BAR_HEIGHT) as i32,
                },
                default_color: GlyphonColor::rgb(198, 218, 235),
            });
        }

        if let Some((ref left_buf, ref hints_buf, (sx, sy, sw, sh))) = search_buffers {
            text_areas.push(TextArea {
                buffer: left_buf,
                left: sx + 14.0,
                top: sy + 8.0,
                scale: 1.0,
                bounds: TextBounds {
                    left: (sx + 8.0) as i32,
                    top: sy as i32,
                    right: (sx + sw - 8.0) as i32,
                    bottom: (sy + sh) as i32,
                },
                default_color: GlyphonColor::rgb(240, 249, 255),
            });
            if let Some((ref hbuf, hx)) = hints_buf {
                text_areas.push(TextArea {
                    buffer: hbuf,
                    left: *hx,
                    top: sy + 9.0,
                    scale: 1.0,
                    bounds: TextBounds {
                        left: *hx as i32,
                        top: sy as i32,
                        right: (sx + sw - 10.0) as i32,
                        bottom: (sy + sh) as i32,
                    },
                    default_color: GlyphonColor::rgb(156, 184, 206),
                });
            }
        }

        if let Some((ref title_buf, ref hint_buf, ref body_buf, (mx, my, mw, mh))) = help_buffers {
            text_areas.push(TextArea {
                buffer: title_buf,
                left: mx + 20.0,
                top: my + 10.0,
                scale: 1.0,
                bounds: TextBounds {
                    left: (mx + 12.0) as i32,
                    top: my as i32,
                    right: (mx + mw - 12.0) as i32,
                    bottom: (my + 44.0) as i32,
                },
                default_color: GlyphonColor::rgb(240, 249, 255),
            });
            text_areas.push(TextArea {
                buffer: hint_buf,
                left: mx + 20.0,
                top: my + 29.0,
                scale: 1.0,
                bounds: TextBounds {
                    left: (mx + 12.0) as i32,
                    top: (my + 26.0) as i32,
                    right: (mx + mw - 12.0) as i32,
                    bottom: (my + 48.0) as i32,
                },
                default_color: GlyphonColor::rgb(152, 182, 204),
            });
            text_areas.push(TextArea {
                buffer: body_buf,
                left: mx + 20.0,
                top: my + 56.0,
                scale: 1.0,
                bounds: TextBounds {
                    left: (mx + 14.0) as i32,
                    top: (my + 50.0) as i32,
                    right: (mx + mw - 14.0) as i32,
                    bottom: (my + mh - 10.0) as i32,
                },
                default_color: GlyphonColor::rgb(225, 238, 250),
            });
        }

        if let Some((ref item_bufs, (cx, cy, cw, ch))) = menu_buffers {
            for (buf, idx) in item_bufs {
                let ry = cy + CONTEXT_MENU_PAD_Y + (*idx as f32) * CONTEXT_MENU_ROW_HEIGHT;
                text_areas.push(TextArea {
                    buffer: buf,
                    left: cx + 14.0,
                    top: ry + 6.0,
                    scale: 1.0,
                    bounds: TextBounds {
                        left: (cx + 6.0) as i32,
                        top: (cy + 2.0) as i32,
                        right: (cx + cw - 6.0) as i32,
                        bottom: (cy + ch - 2.0) as i32,
                    },
                    default_color: GlyphonColor::rgb(212, 228, 242),
                });
            }
        }

        self.hud_text_renderer
            .prepare(
                device,
                queue,
                &mut self.hud_font_system,
                &mut self.hud_text_atlas,
                Resolution {
                    width: vw,
                    height: vh,
                },
                text_areas,
                &mut self.hud_swash_cache,
            )
            .map_err(|e| format!("HUD glyphon prepare error: {:?}", e))?;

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
            pass.draw(0..hud_quads.len() as u32, 0..1);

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

/// Exact 3D ray-plane screen-space hit-testing returning `(panel_index, u, v)` where `u, v in 0.0..=1.0`.
pub fn pick_panel_uv(
    x: f32,
    y: f32,
    transforms: &[PanelTransform],
    view_proj: Mat4,
    viewport: (u32, u32),
) -> Option<(usize, f32, f32)> {
    pick_panel(x, y, transforms, view_proj, viewport).map(|(idx, (u, v))| (idx, u, v))
}

/// Exact 3D ray-plane screen-space hit-testing for beveled glass panels.
/// Returns `Some((panel_index, (u, v)))` where `u, v in [0, 1]` (v=0 at top edge).
pub fn pick_panel(
    x: f32,
    y: f32,
    transforms: &[PanelTransform],
    view_proj: Mat4,
    viewport: (u32, u32),
) -> Option<(usize, (f32, f32))> {
    if viewport.0 == 0 || viewport.1 == 0 || transforms.is_empty() {
        return None;
    }

    let ndc_x = (x / viewport.0 as f32) * 2.0 - 1.0;
    let ndc_y = 1.0 - (y / viewport.1 as f32) * 2.0;

    let inv_vp = view_proj.inverse();
    let near_h = inv_vp * Vec4::new(ndc_x, ndc_y, 0.0, 1.0);
    let far_h = inv_vp * Vec4::new(ndc_x, ndc_y, 1.0, 1.0);
    if near_h.w.abs() < 1e-6 || far_h.w.abs() < 1e-6 {
        return None;
    }
    let ray_origin = near_h.truncate() / near_h.w;
    let ray_end = far_h.truncate() / far_h.w;
    let ray_dir = (ray_end - ray_origin).normalize_or_zero();
    if ray_dir.length_squared() < 1e-6 {
        return None;
    }

    let hw = SLAB_WIDTH * 0.5;
    let hh = SLAB_HEIGHT * 0.5;
    let hd = SLAB_DEPTH * 0.5;

    let mut best_hit: Option<(usize, f32, (f32, f32))> = None;

    for (idx, transform) in transforms.iter().enumerate() {
        if transform.opacity <= 0.01 {
            continue;
        }
        let inv_model = panel_model_matrix(transform).inverse();
        let local_origin = inv_model.transform_point3(ray_origin);
        let local_dir = inv_model.transform_vector3(ray_dir);
        if local_dir.z.abs() < 1e-6 {
            continue;
        }
        let t = (hd - local_origin.z) / local_dir.z;
        if t <= 0.0 {
            continue;
        }
        let hit = local_origin + local_dir * t;
        if hit.x.abs() <= hw && hit.y.abs() <= hh {
            let u = ((hit.x + hw) / SLAB_WIDTH).clamp(0.0, 1.0);
            let v = ((hh - hit.y) / SLAB_HEIGHT).clamp(0.0, 1.0);
            if best_hit.is_none_or(|(_, best_t, _)| t < best_t) {
                best_hit = Some((idx, t, (u, v)));
            }
        }
    }

    best_hit.map(|(idx, _, uv)| (idx, uv))
}

/// Hit-test a panel-space UV `(u, v)` against a panel's top tab bar pills for explicit texture dims.
pub fn pick_tab_index_for_size(
    uv: (f32, f32),
    display_label: &str,
    git_branch: Option<&str>,
    tab_count: usize,
    tex_w: u32,
    tex_h: u32,
) -> Option<usize> {
    let px = uv.0 * (tex_w.max(1) as f32);
    let py = uv.1 * (tex_h.max(1) as f32);
    if py > TAB_BAR_HEIGHT {
        return None;
    }

    let rects = tab_bar_rects_for_width(display_label, git_branch, tab_count, tex_w);
    for (idx, &(rx, ry, rw, rh)) in rects.iter().enumerate() {
        if px >= rx && px <= rx + rw && py >= ry && py <= ry + rh {
            return Some(idx);
        }
    }
    None
}

/// Hit-test a panel-space UV `(u, v)` against the panel's top tab bar pills (default 1024×640).
pub fn pick_tab_index(
    uv: (f32, f32),
    display_label: &str,
    git_branch: Option<&str>,
    tab_count: usize,
) -> Option<usize> {
    pick_tab_index_for_size(
        uv,
        display_label,
        git_branch,
        tab_count,
        PANEL_TEX_WIDTH,
        PANEL_TEX_HEIGHT,
    )
}

/// Compact a filesystem path for the bottom-right HUD status readout.
fn compact_path_label(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return "/".to_string();
    }
    let parts: Vec<&str> = trimmed.split('/').filter(|s| !s.is_empty()).collect();
    if parts.len() <= 2 {
        return path.to_string();
    }
    format!("…/{}/{}", parts[parts.len() - 2], parts[parts.len() - 1])
}

/// Project a 3D world point to 2D screen pixel coordinates.
pub fn project_point(point_3d: Vec3, vp_matrix: Mat4, viewport: (u32, u32)) -> (f32, f32) {
    let clip_space = vp_matrix * point_3d.extend(1.0);
    let w = clip_space.w;
    let ndc = clip_space.truncate() / w;
    let screen_x = (ndc.x + 1.0) * viewport.0 as f32 / 2.0;
    let screen_y = (1.0 - ndc.y) * viewport.1 as f32 / 2.0;
    (screen_x, screen_y)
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
        assert_eq!(std::mem::size_of::<GlassUniforms>(), 176);
        assert_eq!(std::mem::size_of::<GlassUniforms>() % 16, 0);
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

    #[test]
    fn test_project_point_identity() {
        let vp = Mat4::IDENTITY;
        let point = Vec3::ZERO;
        let (x, y) = project_point(point, vp, (1440, 860));

        assert!((x - 720.0).abs() < 10.0);
        assert!((y - 430.0).abs() < 10.0);
    }

    #[test]
    fn test_pick_panel_front_center() {
        let transforms = vec![
            PanelTransform {
                position: Vec3::new(0.0, 0.0, 2.0),
                ..Default::default()
            },
            PanelTransform {
                position: Vec3::new(-1.8, 0.0, -1.0),
                ..Default::default()
            },
        ];
        let view = Mat4::look_at_rh(Vec3::new(0.0, 0.0, 4.15), Vec3::ZERO, Vec3::Y);
        let proj = Mat4::perspective_rh(42.0_f32.to_radians(), 1440.0 / 860.0, 0.1, 100.0);
        let hit = pick_panel(720.0, 430.0, &transforms, proj * view, (1440, 860));
        assert!(hit.is_some());
        let (idx, (u, v)) = hit.unwrap();
        assert_eq!(idx, 0);
        assert!((u - 0.5).abs() < 0.05);
        assert!((v - 0.5).abs() < 0.05);
    }

    #[test]
    fn test_pick_tab_index() {
        let rects = tab_bar_rects_for_width("prism-term", Some("main"), 2, PANEL_TEX_WIDTH);
        assert_eq!(rects.len(), 2);
        let (rx, ry, rw, rh) = rects[1];
        let u = (rx + rw * 0.5) / PANEL_TEX_WIDTH as f32;
        let v = (ry + rh * 0.5) / PANEL_TEX_HEIGHT as f32;
        assert_eq!(
            pick_tab_index((u, v), "prism-term", Some("main"), 2),
            Some(1)
        );
        assert_eq!(
            pick_tab_index((0.5, 0.5), "prism-term", Some("main"), 2),
            None
        );
    }

    #[test]
    fn test_hud_buttons_for_viewport_and_pick_all_langs() {
        let (vw, vh) = (1916, 1020);
        let expected_actions = [
            HudAction::Orbit,
            HudAction::Flip,
            HudAction::Grid,
            HudAction::Focus,
            HudAction::NewPanel,
            HudAction::NewTab,
            HudAction::CycleLanguage,
            HudAction::ToggleHelp,
        ];

        for lang in [Lang::En, Lang::Pl, Lang::De, Lang::Es, Lang::Fr] {
            let buttons = ScenePass::hud_buttons_for_viewport(vw, vh, lang);
            assert_eq!(buttons.len(), 8);

            for (btn, &expected) in buttons.iter().zip(expected_actions.iter()) {
                assert_eq!(btn.action, expected);
                assert!(btn.w > 20.0 && btn.h > 10.0);
                assert!(btn.x >= 0.0 && btn.x + btn.w <= vw as f32);
                assert!(btn.y >= 0.0 && btn.y + btn.h <= vh as f32);

                let cx = btn.x + btn.w * 0.5;
                let cy = btn.y + btn.h * 0.5;
                assert_eq!(
                    ScenePass::pick_hud_button_in_viewport(vw, vh, lang, cx, cy),
                    Some(expected),
                    "Center of pill {:?} in {:?} should hit",
                    expected,
                    lang
                );

                // Touch hit zone (>= 44px from bottom edge) must also register hits
                let touch_y = vh as f32 - 42.0;
                assert_eq!(
                    ScenePass::pick_hud_button_in_viewport(vw, vh, lang, cx, touch_y),
                    Some(expected),
                    "Touch zone for pill {:?} in {:?} should hit",
                    expected,
                    lang
                );
            }

            // Verify non-overlapping horizontal layout
            for pair in buttons.windows(2) {
                assert!(
                    pair[0].x + pair[0].w < pair[1].x,
                    "HUD pills in {:?} must not overlap: {:?} vs {:?}",
                    lang,
                    pair[0],
                    pair[1]
                );
            }

            // Verify misses above bar, in gap between pills, and far right of pills
            assert_eq!(
                ScenePass::pick_hud_button_in_viewport(vw, vh, lang, 100.0, 200.0),
                None
            );
            let gap_x = (buttons[0].x + buttons[0].w + buttons[1].x) * 0.5;
            let gap_y = buttons[0].y + buttons[0].h * 0.5;
            assert_eq!(
                ScenePass::pick_hud_button_in_viewport(vw, vh, lang, gap_x, gap_y),
                None
            );
            let far_right_x = buttons.last().unwrap().x + buttons.last().unwrap().w + 50.0;
            assert_eq!(
                ScenePass::pick_hud_button_in_viewport(vw, vh, lang, far_right_x, gap_y),
                None
            );
        }
    }

    #[test]
    fn test_help_modal_rect_centered_above_hud() {
        for lang in [Lang::En, Lang::Pl, Lang::De, Lang::Es, Lang::Fr] {
            let (mx, my, mw, mh) = ScenePass::help_modal_rect(1916, 1020, lang);
            assert!(
                (660.0..=920.0).contains(&mw),
                "Help modal width for {:?} out of 660..=920: {}",
                lang,
                mw
            );
            assert!(mh >= 380.0);
            assert!((mx + mw * 0.5 - 1916.0 * 0.5).abs() < 1.0);
            assert!(my + mh < 1020.0 - HUD_BAR_HEIGHT - HUD_BOTTOM_MARGIN);
        }
    }

    #[test]
    fn test_context_menu_rect_and_pick() {
        let menu = ContextMenuView {
            x: 1850.0,
            y: 980.0,
            hovered_idx: None,
        };
        let (mx, my, mw, mh) = context_menu_rect(menu.x, menu.y, 1916, 1020, Lang::De);
        assert!(mx + mw <= 1916.0);
        assert!(my + mh <= 1020.0 - HUD_BAR_HEIGHT - HUD_BOTTOM_MARGIN);

        let first_item = pick_context_menu_item(
            &menu,
            1916,
            1020,
            Lang::De,
            mx + 20.0,
            my + CONTEXT_MENU_PAD_Y + 10.0,
        );
        assert_eq!(first_item, Some(ContextMenuAction::Copy));

        let last_item = pick_context_menu_item(
            &menu,
            1916,
            1020,
            Lang::De,
            mx + 20.0,
            my + CONTEXT_MENU_PAD_Y + 6.0 * CONTEXT_MENU_ROW_HEIGHT + 10.0,
        );
        assert_eq!(last_item, Some(ContextMenuAction::CloseTab));

        assert_eq!(
            pick_context_menu_item(&menu, 1916, 1020, Lang::De, 10.0, 10.0),
            None
        );
    }

    #[test]
    fn test_pick_panel_uv_center() {
        let transforms = vec![PanelTransform {
            position: Vec3::new(0.0, 0.0, 2.0),
            ..Default::default()
        }];
        let view = Mat4::look_at_rh(Vec3::new(0.0, 0.0, 4.15), Vec3::ZERO, Vec3::Y);
        let proj = Mat4::perspective_rh(42.0_f32.to_radians(), 1440.0 / 860.0, 0.1, 100.0);
        let hit = pick_panel_uv(720.0, 430.0, &transforms, proj * view, (1440, 860));
        assert!(hit.is_some());
        let (idx, u, v) = hit.unwrap();
        assert_eq!(idx, 0);
        assert!((0.0..=1.0).contains(&u) && (u - 0.5).abs() < 0.05);
        assert!((0.0..=1.0).contains(&v) && (v - 0.5).abs() < 0.05);
    }
}
