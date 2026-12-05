//! Pass 1 Panel Cache, Geometry, Dirty Tracking, and Quad Builders
//! Pure data types, layout helpers, and offscreen texture cache for `PanelRenderer`.

use crate::pty::TerminalSnapshot;
use crate::selection::{CellMetrics, TextSelection};
use crate::theme::{ColorSchemeMode, ThemeProfile};
use bytemuck::{Pod, Zeroable};
use glyphon::{Attrs, Buffer as GlyphonBuffer, Family, FontSystem, Metrics, Shaping, Wrap};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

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

/// Clamp line-height multiplier to supported range `[1.0, 2.2]`, falling back to `1.33` for non-finite values.
pub(crate) fn clamp_line_height_factor(line_height_factor: f32) -> f32 {
    if line_height_factor.is_finite() {
        line_height_factor.clamp(1.0, 2.2)
    } else {
        1.33
    }
}

/// Resolve optional user font family string into a `glyphon::Family`.
pub(crate) fn resolve_font_family(font_family: Option<&str>) -> Family<'_> {
    match font_family.map(str::trim).filter(|s| !s.is_empty()) {
        Some(name) => Family::Name(name),
        None => Family::Monospace,
    }
}

/// Compact resolved style for Pass 1 panel rendering & cache dirty-checking.
#[derive(Clone, Debug, PartialEq)]
pub struct PanelThemeStyle {
    pub mode: ColorSchemeMode,
    pub foreground: (u8, u8, u8),
    pub background: (u8, u8, u8),
    pub cursor: (u8, u8, u8),
    pub selection: (u8, u8, u8),
    pub link: (u8, u8, u8),
    pub active_tab: (u8, u8, u8),
    pub active_panel_border: (u8, u8, u8),
    pub inactive_panel_border: (u8, u8, u8),
    pub glass_accent: (u8, u8, u8),
    pub glass_density: f32,
    pub window_opacity: f32,
    pub reduced_transparency: bool,
    pub font_family: Option<String>,
    pub line_height_factor: f32,
}

impl PanelThemeStyle {
    /// Build a `PanelThemeStyle` from a `ThemeProfile` and runtime font/opacity overrides.
    pub fn from_theme(
        theme: &ThemeProfile,
        glass_density: f32,
        font_family: Option<&str>,
        line_height_factor: f32,
        window_opacity: f32,
        reduced_transparency: bool,
    ) -> Self {
        let clamped_density = if glass_density.is_finite() {
            glass_density.clamp(0.45, 0.98)
        } else {
            theme.glass.glass_density.clamp(0.45, 0.98)
        };
        let clamped_opacity = if window_opacity.is_finite() {
            window_opacity.clamp(0.35, 1.0)
        } else {
            theme.glass.window_opacity.clamp(0.35, 1.0)
        };
        let clean_family = font_family
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);

        Self {
            mode: theme.mode,
            foreground: theme.ui.foreground,
            background: theme.ui.background,
            cursor: theme.ui.cursor,
            selection: theme.ui.selection,
            link: theme.ui.link,
            active_tab: theme.ui.active_tab,
            active_panel_border: theme.ui.active_panel_border,
            inactive_panel_border: theme.ui.inactive_panel_border,
            glass_accent: theme.ui.glass_accent,
            glass_density: clamped_density,
            window_opacity: clamped_opacity,
            reduced_transparency,
            font_family: clean_family,
            line_height_factor: clamp_line_height_factor(line_height_factor),
        }
    }

    /// Effective Pass 1 panel alpha combining `glass_density`, `reduced_transparency`, and `window_opacity`.
    pub fn effective_alpha(&self) -> f32 {
        let base_alpha = if self.reduced_transparency {
            self.glass_density.max(0.95)
        } else {
            self.glass_density
        };
        (base_alpha * self.window_opacity).clamp(0.20, 1.0)
    }

    /// Hash all theme UI colors, font family, line height, opacity, and transparency flags.
    pub fn compute_hash(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        match self.mode {
            ColorSchemeMode::Dark => 0u8.hash(&mut hasher),
            ColorSchemeMode::Light => 1u8.hash(&mut hasher),
        }
        self.foreground.hash(&mut hasher);
        self.background.hash(&mut hasher);
        self.cursor.hash(&mut hasher);
        self.selection.hash(&mut hasher);
        self.link.hash(&mut hasher);
        self.active_tab.hash(&mut hasher);
        self.active_panel_border.hash(&mut hasher);
        self.inactive_panel_border.hash(&mut hasher);
        self.glass_accent.hash(&mut hasher);
        ((self.glass_density * 100.0).round() as u32).hash(&mut hasher);
        self.window_opacity.to_bits().hash(&mut hasher);
        self.reduced_transparency.hash(&mut hasher);
        self.font_family.hash(&mut hasher);
        self.line_height_factor.to_bits().hash(&mut hasher);
        hasher.finish()
    }
}

/// Compute default `CellMetrics` from `font_size` and `line_height_factor` using shared panel geometry.
pub fn default_cell_metrics_with_line_height(
    font_size: f32,
    line_height_factor: f32,
) -> CellMetrics {
    let fs = font_size.clamp(8.0, 48.0);
    let factor = clamp_line_height_factor(line_height_factor);
    CellMetrics {
        cell_width: (fs * 0.60).max(4.0),
        line_height: (fs * factor).round().max(fs).max(8.0),
        pad_x: TERM_PAD_X,
        pad_y: TERM_PAD_Y - TAB_BAR_HEIGHT,
        tab_bar_h: TAB_BAR_HEIGHT,
    }
}

/// Compute default `CellMetrics` from `font_size` using the shared panel padding & tab bar geometry.
pub fn default_cell_metrics(font_size: f32) -> CellMetrics {
    default_cell_metrics_with_line_height(font_size, 1.33)
}

/// Compute terminal grid `(cols, rows)` fitting inside a Pass 1 texture of `(tex_w, tex_h)`
/// at the given `font_size` and `line_height_factor`.
/// Always clamped to at least `20×6`.
pub fn compute_terminal_grid_with_line_height(
    tex_w: u32,
    tex_h: u32,
    font_size: f32,
    line_height_factor: f32,
) -> (u16, u16) {
    let metrics = default_cell_metrics_with_line_height(font_size, line_height_factor);
    let (cols, rows) = metrics.grid_size(tex_w, tex_h);
    (cols.clamp(20, 500), rows.clamp(6, 200))
}

/// Compute terminal grid `(cols, rows)` fitting inside a Pass 1 texture of `(tex_w, tex_h)`
/// at the given `font_size` using shared `CellMetrics`.
/// Always clamped to at least `20×6`.
pub fn compute_terminal_grid(tex_w: u32, tex_h: u32, font_size: f32) -> (u16, u16) {
    compute_terminal_grid_with_line_height(tex_w, tex_h, font_size, 1.33)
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
    pub last_style_hash: u64,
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
            last_style_hash: 0,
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
        style_hash: u64,
        is_active: bool,
        tab_header_hash: u64,
        overlay_hash: u64,
    ) -> bool {
        if !self.has_rendered {
            return true;
        }
        let font_bits = (font_size * 10.0).round() as u32;

        gen != self.last_generation
            || display_offset != self.last_display_offset
            || (tex_w, tex_h) != self.last_tex_size
            || font_bits != self.last_font_size_tenths
            || style_hash != self.last_style_hash
            || is_active != self.last_active
            || tab_header_hash != self.last_tab_header_hash
            || overlay_hash != self.last_overlay_hash
    }

    /// Check if panel needs Pass 1 re-rendering.
    #[allow(clippy::too_many_arguments)]
    pub fn is_dirty(
        &self,
        snapshot: &TerminalSnapshot,
        header: &PanelHeaderInfo<'_>,
        overlay: &PanelOverlay<'_>,
        style: &PanelThemeStyle,
        font_size: f32,
        is_active: bool,
    ) -> bool {
        if !self.has_rendered {
            return true;
        }
        let header_hash = Self::compute_header_hash(snapshot, header);
        let tab_header_hash = header.compute_hash();
        let overlay_hash = overlay.compute_hash();
        let style_hash = style.compute_hash();
        let font_bits = (font_size * 10.0).round() as u32;

        snapshot.generation != self.last_generation
            || snapshot.display_offset != self.last_display_offset
            || self.size() != self.last_tex_size
            || header_hash != self.last_header_hash
            || tab_header_hash != self.last_tab_header_hash
            || overlay_hash != self.last_overlay_hash
            || style_hash != self.last_style_hash
            || font_bits != self.last_font_size_tenths
            || is_active != self.last_active
    }

    /// Mark cache clean after a successful Pass 1 render.
    pub fn mark_clean(
        &mut self,
        snapshot: &TerminalSnapshot,
        header: &PanelHeaderInfo<'_>,
        overlay: &PanelOverlay<'_>,
        style: &PanelThemeStyle,
        font_size: f32,
        is_active: bool,
    ) {
        self.last_generation = snapshot.generation;
        self.last_display_offset = snapshot.display_offset;
        self.last_tex_size = self.size();
        self.last_header_hash = Self::compute_header_hash(snapshot, header);
        self.last_tab_header_hash = header.compute_hash();
        self.last_overlay_hash = overlay.compute_hash();
        self.last_style_hash = style.compute_hash();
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

/// Precomputed header geometry shared between Pass 1 quad generation and glyphon text layout.
pub(crate) struct PanelHeaderLayout<'a> {
    pub label_text: &'a str,
    pub effective_branch: Option<&'a str>,
    pub label_x: f32,
    pub label_w: f32,
    pub branch_x: f32,
    pub tab_rects: Vec<(f32, f32, f32, f32)>,
}

impl<'a> PanelHeaderLayout<'a> {
    pub fn compute(
        header: &'a PanelHeaderInfo<'a>,
        snapshot: &'a TerminalSnapshot,
        tex_w: u32,
    ) -> Self {
        let label_text = if header.display_label.is_empty() {
            "terminal"
        } else {
            header.display_label
        };
        let effective_branch = header.git_branch.or(snapshot.git_branch.as_deref());
        let label_x = 14.0;
        let label_w = (label_text.chars().count().min(20) as f32) * 8.6 + 14.0;
        let branch_x = label_x + label_w + 6.0;
        let tab_rects =
            tab_bar_rects_for_width(label_text, effective_branch, header.tab_titles.len(), tex_w);

        Self {
            label_text,
            effective_branch,
            label_x,
            label_w,
            branch_x,
            tab_rects,
        }
    }
}

/// Build all Pass 1 2D quads (tab bar, badges, ANSI backgrounds, overlays, cursor, scrollbar).
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_panel_quads(
    snapshot: &TerminalSnapshot,
    header: &PanelHeaderInfo<'_>,
    overlay: &PanelOverlay<'_>,
    layout: &PanelHeaderLayout<'_>,
    metrics: &CellMetrics,
    tex_size: (u32, u32),
    style: &PanelThemeStyle,
    is_active: bool,
) -> Vec<QuadVertex> {
    let w = tex_size.0 as f32;
    let h = tex_size.1 as f32;
    let cell_width = metrics.cell_width;
    let line_height = metrics.line_height;
    let origin_x = metrics.pad_x;
    let origin_y = metrics.tab_bar_h + metrics.pad_y;

    let a = style.effective_alpha();
    let bg_lin = rgb_u8_to_linear(style.background);
    let accent = rgb_u8_to_linear(style.glass_accent);
    let active_tab_lin = rgb_u8_to_linear(style.active_tab);
    let cursor_lin = rgb_u8_to_linear(style.cursor);
    let selection_lin = rgb_u8_to_linear(style.selection);
    let link_lin = rgb_u8_to_linear(style.link);
    let is_light = style.mode == ColorSchemeMode::Light;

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

    // Recessed top tab bar (y = 2..42) adapted to Dark/Light theme mode
    let tab_bar_bg = if is_light {
        [
            (bg_lin[0] * 0.88).clamp(0.0, 1.0),
            (bg_lin[1] * 0.88).clamp(0.0, 1.0),
            (bg_lin[2] * 0.88).clamp(0.0, 1.0),
            (a * 0.96).min(0.98),
        ]
    } else {
        [
            (bg_lin[0] * 0.65).clamp(0.0, 1.0),
            (bg_lin[1] * 0.65).clamp(0.0, 1.0),
            (bg_lin[2] * 0.65).clamp(0.0, 1.0),
            (a * 0.95).min(0.98),
        ]
    };
    push_quad(&mut quads, 0.0, 2.0, w, metrics.tab_bar_h - 2.0, tab_bar_bg);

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
    if let Some(branch) = layout.effective_branch {
        let branch_w = (branch.chars().count().min(18) as f32) * 7.8 + 18.0;
        let badge_color = if is_light {
            [accent[0], accent[1], accent[2], 0.18]
        } else {
            [accent[0] * 0.32, accent[1] * 0.32, accent[2] * 0.32, 0.55]
        };
        push_quad(
            &mut quads,
            layout.branch_x,
            10.0,
            branch_w,
            22.0,
            badge_color,
        );
    }

    // Glowing accent dot on inactive panel header when unread activity is present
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
    for (idx, &(tx, ty, tw, th)) in layout.tab_rects.iter().enumerate() {
        let is_tab_active = idx == header.active_tab;
        if is_tab_active {
            let active_pill_color = if is_light {
                [
                    active_tab_lin[0],
                    active_tab_lin[1],
                    active_tab_lin[2],
                    0.24,
                ]
            } else {
                [
                    active_tab_lin[0] * 0.35,
                    active_tab_lin[1] * 0.35,
                    active_tab_lin[2] * 0.35,
                    0.65,
                ]
            };
            push_quad(&mut quads, tx, ty, tw, th, active_pill_color);
            // Crisp 2px highlight under active tab pill
            push_quad(
                &mut quads,
                tx,
                ty + th - 2.0,
                tw,
                2.0,
                [
                    active_tab_lin[0],
                    active_tab_lin[1],
                    active_tab_lin[2],
                    if is_active { 0.95 } else { 0.5 },
                ],
            );
        } else {
            let inactive_pill_color = if is_light {
                [
                    (bg_lin[0] * 0.78).clamp(0.0, 1.0),
                    (bg_lin[1] * 0.78).clamp(0.0, 1.0),
                    (bg_lin[2] * 0.78).clamp(0.0, 1.0),
                    0.55,
                ]
            } else {
                [
                    (bg_lin[0] * 1.4 + 0.03).clamp(0.0, 1.0),
                    (bg_lin[1] * 1.4 + 0.04).clamp(0.0, 1.0),
                    (bg_lin[2] * 1.4 + 0.06).clamp(0.0, 1.0),
                    0.45,
                ]
            };
            push_quad(&mut quads, tx, ty, tw, th, inactive_pill_color);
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

    // Selection highlight quads (translucent theme selection fill)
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
                            [selection_lin[0], selection_lin[1], selection_lin[2], 0.52],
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

    // 2px themed link underline under hovered URL (when Ctrl is held)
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
                    [link_lin[0], link_lin[1], link_lin[2], 0.96],
                );
            }
        }
    }

    // Block cursor at snapshot.cursor using theme.ui.cursor
    if snapshot.cursor_visible {
        let (cur_col, cur_row) = snapshot.cursor;
        if (cur_row as usize) < max_rows {
            let cx = origin_x + (cur_col as f32) * cell_width;
            let cy = origin_y + (cur_row as f32) * line_height;
            if cx + cell_width <= w - 4.0 {
                let cur_color = if is_active {
                    [cursor_lin[0], cursor_lin[1], cursor_lin[2], 0.85]
                } else {
                    [
                        cursor_lin[0] * 0.6,
                        cursor_lin[1] * 0.6,
                        cursor_lin[2] * 0.6,
                        0.35,
                    ]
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
        let track_color = if is_light {
            [0.15, 0.18, 0.22, 0.22]
        } else {
            [0.10, 0.16, 0.24, 0.32]
        };
        push_quad(&mut quads, track_x, track_y, track_w, track_h, track_color);

        let visible_rows = max_rows.max(1) as f32;
        let total_rows = snapshot.history_size as f32 + visible_rows;
        let thumb_h = (track_h * (visible_rows / total_rows)).clamp(24.0, track_h);
        let scroll_frac =
            (snapshot.display_offset as f32 / snapshot.history_size.max(1) as f32).clamp(0.0, 1.0);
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

    quads
}

/// Measure average horizontal advance of a monospace glyph at `font_size` and optional `font_family`.
pub(crate) fn measure_monospace_advance(
    font_system: &mut FontSystem,
    font_size: f32,
    font_family: Option<&str>,
    line_height_factor: f32,
) -> f32 {
    let factor = clamp_line_height_factor(line_height_factor);
    let line_height_px = (font_size * factor).round().max(font_size);
    let family = resolve_font_family(font_family);
    let mut buf = GlyphonBuffer::new(font_system, Metrics::new(font_size, line_height_px));
    buf.set_wrap(font_system, Wrap::None);
    buf.set_size(font_system, 1000.0, (line_height_px * 2.0).max(40.0));
    buf.set_text(
        font_system,
        "MMMMMMMMMM",
        Attrs::new().family(family),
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

/// Convert sRGB `(u8, u8, u8)` to linear `[f32; 3]` for `Rgba8UnormSrgb` render targets.
pub(crate) fn rgb_u8_to_linear(rgb: (u8, u8, u8)) -> [f32; 3] {
    [
        srgb_u8_to_linear(rgb.0),
        srgb_u8_to_linear(rgb.1),
        srgb_u8_to_linear(rgb.2),
    ]
}

/// Approximate sRGB 0..255 channel to linear 0.0..1.0 for wgpu sRGB render targets.
pub(crate) fn srgb_u8_to_linear(v: u8) -> f32 {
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

    #[test]
    fn test_line_height_changes_grid_rows() {
        let (cols_tight, rows_tight) = compute_terminal_grid_with_line_height(1024, 640, 15.0, 1.0);
        let (cols_default, rows_default) =
            compute_terminal_grid_with_line_height(1024, 640, 15.0, 1.33);
        let (cols_loose, rows_loose) = compute_terminal_grid_with_line_height(1024, 640, 15.0, 2.0);

        assert_eq!(cols_tight, cols_default);
        assert_eq!(cols_default, cols_loose);
        assert!(rows_tight > rows_default);
        assert!(rows_default > rows_loose);
        assert_eq!(
            compute_terminal_grid(1024, 640, 15.0),
            (cols_default, rows_default)
        );
    }

    #[test]
    fn test_cache_dirty_on_theme_font_and_opacity_change() {
        let base_theme = ThemeProfile::builtin("omarchy-ice").unwrap();
        let amber_theme = ThemeProfile::builtin("amber-hud").unwrap();

        let style_base = PanelThemeStyle::from_theme(&base_theme, 0.78, None, 1.33, 0.95, false);
        let style_amber = PanelThemeStyle::from_theme(&amber_theme, 0.78, None, 1.33, 0.95, false);
        let style_font = PanelThemeStyle::from_theme(
            &base_theme,
            0.78,
            Some("JetBrainsMono Nerd Font"),
            1.33,
            0.95,
            false,
        );
        let style_lh = PanelThemeStyle::from_theme(&base_theme, 0.78, None, 1.60, 0.95, false);
        let style_opacity = PanelThemeStyle::from_theme(&base_theme, 0.78, None, 1.33, 0.72, false);
        let style_rt = PanelThemeStyle::from_theme(&base_theme, 0.78, None, 1.33, 0.95, true);

        let base_hash = style_base.compute_hash();
        assert_ne!(base_hash, style_amber.compute_hash());
        assert_ne!(base_hash, style_font.compute_hash());
        assert_ne!(base_hash, style_lh.compute_hash());
        assert_ne!(base_hash, style_opacity.compute_hash());
        assert_ne!(base_hash, style_rt.compute_hash());

        // Reduced transparency boosts alpha floor to 0.95 before window_opacity multiplier
        assert!((style_rt.effective_alpha() - 0.95 * 0.95).abs() < 1e-4);
    }
}
