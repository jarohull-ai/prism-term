use crate::scene_pass::{SLAB_DEPTH, SLAB_HEIGHT, SLAB_WIDTH};
use glam::Vec3;

/// Vertical field of view (degrees) shared between Focus layout math and ScenePass camera.
pub const SCENE_VFOV_DEG: f32 = 42.0;
/// Camera Z position in Focus mode (looking straight at origin along -Z).
pub const FOCUS_CAMERA_Z: f32 = 2.0;
/// Vertical pixels reserved at the bottom of the viewport for the 36px HUD bar + 8px margin.
pub const FOCUS_HUD_RESERVED_PX: f32 = 44.0;
/// Fraction of usable viewport width and height filled by the active panel in Focus mode.
pub const FOCUS_FILL_FRACTION: f32 = 0.95;

/// Compute exact `(position, scale)` for the active panel in `ViewMode::Focus` so it fills
/// ~95% of the viewport width and height above the 36px bottom HUD, respecting viewport aspect.
pub fn compute_focus_transform(viewport_w: u32, viewport_h: u32) -> (Vec3, Vec3) {
    let vw = viewport_w.max(1) as f32;
    let vh = viewport_h.max(1) as f32;
    let aspect = vw / vh;

    let vfov = SCENE_VFOV_DEG.to_radians();
    let dist_to_front = FOCUS_CAMERA_Z - SLAB_DEPTH * 0.5;
    let visible_h = 2.0 * dist_to_front * (vfov * 0.5).tan();
    let visible_w = visible_h * aspect;

    let hud_reserved = FOCUS_HUD_RESERVED_PX.min(vh * 0.25);
    let usable_h_frac = (vh - hud_reserved) / vh;

    let sx = (visible_w * FOCUS_FILL_FRACTION) / SLAB_WIDTH;
    let sy = (visible_h * usable_h_frac * FOCUS_FILL_FRACTION) / SLAB_HEIGHT;

    // Shift center upward so the panel is vertically centered in [0, vh - hud_reserved]
    let pos_y = (visible_h * 0.5) * (1.0 - usable_h_frac);

    (Vec3::new(0.0, pos_y, 0.0), Vec3::new(sx, sy, 1.0))
}

/// View mode for the workspace layout
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    /// Orbit3D: panels arranged in a 3D ring, active panel at front
    Orbit3D,
    /// Flip3D: Windows Flip 3D-style diagonal depth stack
    Flip3D,
    /// Grid: clean 2D tiled grid
    Grid,
    /// Focus: active panel zooms to fill ~95% viewport, inactive panels fade out
    Focus,
}

/// Transform applied to a panel in 3D space
#[derive(Debug, Clone, Copy)]
pub struct PanelTransform {
    pub position: Vec3,
    pub rotation_euler: Vec3,
    pub scale: Vec3,
    pub opacity: f32,
    /// True when panel is at front (rotation 0, z_front) for sharp text rendering
    pub is_front_snapped: bool,
}

impl Default for PanelTransform {
    fn default() -> Self {
        PanelTransform {
            position: Vec3::ZERO,
            rotation_euler: Vec3::ZERO,
            scale: Vec3::ONE,
            opacity: 1.0,
            is_front_snapped: false,
        }
    }
}

/// State for RMB drag interactions
#[derive(Debug, Clone)]
pub struct RmbDragState {
    /// Initial mouse position on RMB press
    pub start_pos: (f32, f32),
    /// Previous mouse position for incremental drag delta
    pub prev_pos: (f32, f32),
    /// Current mouse position
    pub current_pos: (f32, f32),
    /// Whether this is a true drag (>=6px movement) vs a click
    pub is_dragging: bool,
    /// Mouse tracking active in terminal (unless modifier_override)
    pub mouse_tracking_active: bool,
    /// Override mouse tracking if Alt/Super pressed
    pub modifier_override: bool,
    /// True if pressed on chrome or outside front panel
    pub on_chrome: bool,
}

impl RmbDragState {
    fn new(start_pos: (f32, f32)) -> Self {
        RmbDragState {
            start_pos,
            prev_pos: start_pos,
            current_pos: start_pos,
            is_dragging: false,
            mouse_tracking_active: false,
            modifier_override: false,
            on_chrome: false,
        }
    }

    /// Check if movement threshold exceeded (6px) and return incremental delta
    fn update_position(&mut self, new_pos: (f32, f32)) -> (f32, f32) {
        let delta = (new_pos.0 - self.prev_pos.0, new_pos.1 - self.prev_pos.1);
        self.prev_pos = self.current_pos;
        self.current_pos = new_pos;
        let dx = (new_pos.0 - self.start_pos.0).abs();
        let dy = (new_pos.1 - self.start_pos.1).abs();
        if dx >= 6.0 || dy >= 6.0 {
            self.is_dragging = true;
        }
        delta
    }

    /// Check if this should handle the interaction (not intercepted by terminal mouse tracking)
    pub fn should_handle_interaction(&self) -> bool {
        !self.mouse_tracking_active || self.modifier_override || self.on_chrome
    }
}

/// Smooth animation with exponential damping
#[derive(Clone)]
pub struct AnimationState {
    pub current: Vec3,
    pub target: Vec3,
    pub velocity: Vec3,
    pub is_animating: bool,
}

impl AnimationState {
    fn new(start: Vec3) -> Self {
        AnimationState {
            current: start,
            target: start,
            velocity: Vec3::ZERO,
            is_animating: false,
        }
    }

    /// Step animation toward target using critically damped exponential convergence.
    /// Returns true if still animating.
    fn step(&mut self, dt: f32, damping: f32) -> bool {
        const MIN_DELTA: f32 = 0.001;

        let error = self.target - self.current;
        if error.length() < MIN_DELTA && self.velocity.length() < MIN_DELTA {
            self.current = self.target;
            self.velocity = Vec3::ZERO;
            self.is_animating = false;
            return false;
        }

        let alpha = 1.0 - (-damping * dt).exp();
        self.velocity = self.velocity * (1.0 - alpha) + error * (alpha * damping);
        self.current += self.velocity * dt;

        self.is_animating = true;
        true
    }
}

/// Layout engine: computes and animates panel transforms
pub struct LayoutEngine {
    pub view_mode: ViewMode,
    pub last_3d_mode: ViewMode,
    pub transforms: Vec<PanelTransform>,
    pub orbit_offset_rad: f32,
    pub rmb_drag_state: Option<RmbDragState>,
    pub animation_states: Vec<AnimationState>,
    pub viewport_size: (u32, u32),
    target_rotations: Vec<Vec3>,
    target_scales: Vec<Vec3>,
    target_opacities: Vec<f32>,
    active_panel: usize,
    animating: bool,
    reduced_motion: bool,
}

impl LayoutEngine {
    pub fn new(panel_count: usize, view_mode: ViewMode) -> Self {
        let transforms = vec![PanelTransform::default(); panel_count];
        let animation_states = transforms
            .iter()
            .map(|t| AnimationState::new(t.position))
            .collect();

        LayoutEngine {
            view_mode,
            last_3d_mode: view_mode,
            transforms,
            orbit_offset_rad: 0.0,
            rmb_drag_state: None,
            animation_states,
            viewport_size: (1440, 860),
            target_rotations: vec![Vec3::ZERO; panel_count],
            target_scales: vec![Vec3::ONE; panel_count],
            target_opacities: vec![1.0; panel_count],
            active_panel: 0,
            animating: false,
            reduced_motion: false,
        }
    }

    /// Enable or disable reduced motion (snaps transforms immediately without animation frames).
    pub fn set_reduced_motion(&mut self, enabled: bool) {
        self.reduced_motion = enabled;
    }

    /// Returns whether reduced motion is enabled.
    pub fn reduced_motion(&self) -> bool {
        self.reduced_motion
    }

    /// Update viewport dimensions (used for Focus mode aspect-accurate full-viewport fill).
    pub fn set_viewport_size(&mut self, width: u32, height: u32) {
        let clamped = (width.max(1), height.max(1));
        if self.viewport_size != clamped {
            self.viewport_size = clamped;
            if self.view_mode == ViewMode::Focus && !self.transforms.is_empty() {
                let count = self.transforms.len();
                let active = self.active_panel.min(count - 1);
                self.update_targets(count, active);
            }
        }
    }

    /// Set target transforms for the given view mode
    pub fn update_targets(&mut self, panel_count: usize, active_panel: usize) {
        self.active_panel = active_panel;
        self.transforms
            .resize(panel_count, PanelTransform::default());
        self.animation_states
            .resize(panel_count, AnimationState::new(Vec3::ZERO));
        self.target_rotations.resize(panel_count, Vec3::ZERO);
        self.target_scales.resize(panel_count, Vec3::ONE);
        self.target_opacities.resize(panel_count, 1.0);

        let (positions, rotations, scales, opacities) = match self.view_mode {
            ViewMode::Orbit3D => self.compute_orbit3d_targets(panel_count, active_panel),
            ViewMode::Flip3D => self.compute_flip3d_targets(panel_count, active_panel),
            ViewMode::Grid => self.compute_grid_targets(panel_count, active_panel),
            ViewMode::Focus => self.compute_focus_targets(panel_count, active_panel),
        };

        for i in 0..panel_count {
            self.animation_states[i].target = positions[i];
            self.animation_states[i].is_animating = true;
            self.target_rotations[i] = rotations[i];
            self.target_scales[i] = scales[i];
            self.target_opacities[i] = opacities[i];
        }
        self.animating = true;
    }

    /// Compute Orbit3D targets: active at front (0, 0, +2.0), others distributed cleanly on a 3D ring
    fn compute_orbit3d_targets(
        &self,
        count: usize,
        active: usize,
    ) -> (Vec<Vec3>, Vec<Vec3>, Vec<Vec3>, Vec<f32>) {
        let mut positions = Vec::with_capacity(count);
        let mut rotations = Vec::with_capacity(count);
        let mut scales = Vec::with_capacity(count);
        let mut opacities = Vec::with_capacity(count);

        if count == 0 {
            return (positions, rotations, scales, opacities);
        }

        let ring_radius = 2.05_f32;

        for i in 0..count {
            let rel = (i as isize - active as isize).rem_euclid(count as isize) as f32;
            let angle = rel * std::f32::consts::TAU / count as f32 + self.orbit_offset_rad;

            let x = ring_radius * angle.sin();
            let z = ring_radius * angle.cos();
            // Active panel sits cleanly at (0, 0, +ring_radius) when orbit_offset_rad == 0
            positions.push(Vec3::new(x, 0.0, z));

            let front_factor = (angle.cos() + 1.0) * 0.5; // 1.0 at front, 0.0 at back
            let rot_y = if i == active && self.orbit_offset_rad.abs() < 0.001 {
                0.0
            } else {
                (-angle.sin() * 0.42).clamp(-0.52, 0.52)
            };
            rotations.push(Vec3::new(0.0, rot_y, 0.0));

            let s = 0.78 + 0.22 * front_factor;
            scales.push(Vec3::splat(s));

            let op = 0.58 + 0.42 * front_factor;
            opacities.push(op);
        }

        (positions, rotations, scales, opacities)
    }

    /// Compute Flip3D targets: Windows Flip 3D diagonal depth stack
    fn compute_flip3d_targets(
        &self,
        count: usize,
        active: usize,
    ) -> (Vec<Vec3>, Vec<Vec3>, Vec<Vec3>, Vec<f32>) {
        let mut positions = Vec::with_capacity(count);
        let mut rotations = Vec::with_capacity(count);
        let mut scales = Vec::with_capacity(count);
        let mut opacities = Vec::with_capacity(count);

        if count == 0 {
            return (positions, rotations, scales, opacities);
        }

        for i in 0..count {
            let rel = (i as isize - active as isize).rem_euclid(count as isize) as f32;
            let x = -rel * 0.85;
            let y = rel * 0.16;
            let z = 1.6 - rel * 0.85;
            positions.push(Vec3::new(x, y, z));

            let rot_y = if i == active { 0.0 } else { 0.34 };
            rotations.push(Vec3::new(0.0, rot_y, 0.0));

            let s = (1.0 - rel * 0.07).max(0.65);
            scales.push(Vec3::splat(s));

            let op = (1.0 - rel * 0.16).max(0.45);
            opacities.push(op);
        }

        (positions, rotations, scales, opacities)
    }

    /// Compute Grid targets: centered 2D tiled layout
    fn compute_grid_targets(
        &self,
        count: usize,
        active: usize,
    ) -> (Vec<Vec3>, Vec<Vec3>, Vec<Vec3>, Vec<f32>) {
        let mut positions = Vec::with_capacity(count);
        let mut rotations = Vec::with_capacity(count);
        let mut scales = Vec::with_capacity(count);
        let mut opacities = Vec::with_capacity(count);

        if count == 0 {
            return (positions, rotations, scales, opacities);
        }

        let cols = ((count as f32).sqrt().ceil() as usize).max(1);
        let rows = count.div_ceil(cols).max(1);
        let tile_scale = if count <= 1 {
            1.0
        } else if count <= 4 {
            0.82
        } else {
            0.62
        };
        let col_width = 1.75 * tile_scale;
        let row_height = 1.15 * tile_scale;

        for i in 0..count {
            let row = i / cols;
            let col = i % cols;
            let x = (col as f32 - (cols as f32 - 1.0) * 0.5) * col_width;
            let y = ((rows as f32 - 1.0) * 0.5 - row as f32) * row_height;
            positions.push(Vec3::new(x, y, 0.0));
            rotations.push(Vec3::ZERO);
            scales.push(Vec3::splat(tile_scale));
            opacities.push(if i == active { 1.0 } else { 0.88 });
        }

        (positions, rotations, scales, opacities)
    }

    /// Compute Focus targets: active panel zooms to fill ~95% viewport, inactive panels fade out
    fn compute_focus_targets(
        &self,
        count: usize,
        active: usize,
    ) -> (Vec<Vec3>, Vec<Vec3>, Vec<Vec3>, Vec<f32>) {
        let mut positions = Vec::with_capacity(count);
        let mut rotations = Vec::with_capacity(count);
        let mut scales = Vec::with_capacity(count);
        let mut opacities = Vec::with_capacity(count);

        if count == 0 {
            return (positions, rotations, scales, opacities);
        }

        let (focus_pos, focus_scale) =
            compute_focus_transform(self.viewport_size.0, self.viewport_size.1);

        for i in 0..count {
            if i == active {
                positions.push(focus_pos);
                rotations.push(Vec3::ZERO);
                scales.push(focus_scale);
                opacities.push(1.0);
            } else {
                positions.push(Vec3::new(0.0, 0.0, -10.0));
                rotations.push(Vec3::ZERO);
                scales.push(Vec3::splat(0.5));
                opacities.push(0.0);
            }
        }

        (positions, rotations, scales, opacities)
    }

    /// Step animation frame-rate-independently. Returns true if still animating.
    pub fn step(&mut self, dt: f32) -> bool {
        if self.reduced_motion {
            for (i, anim) in self.animation_states.iter_mut().enumerate() {
                anim.current = anim.target;
                anim.velocity = Vec3::ZERO;
                anim.is_animating = false;
                if i < self.transforms.len() {
                    self.transforms[i].position = anim.target;
                    if let Some(&target_rot) = self.target_rotations.get(i) {
                        self.transforms[i].rotation_euler = target_rot;
                    }
                    if let Some(&target_scale) = self.target_scales.get(i) {
                        self.transforms[i].scale = target_scale;
                    }
                    if let Some(&target_op) = self.target_opacities.get(i) {
                        self.transforms[i].opacity = target_op;
                    }
                }
            }
            self.animating = false;
            return false;
        }

        const DAMPING: f32 = 8.5;
        let dt = dt.clamp(0.0001, 0.1);
        let blend = 1.0 - (-DAMPING * dt).exp();

        self.animating = false;
        for anim in &mut self.animation_states {
            if anim.step(dt, DAMPING) {
                self.animating = true;
            }
        }

        for (i, anim) in self.animation_states.iter().enumerate() {
            if i < self.transforms.len() {
                self.transforms[i].position = anim.current;

                if let Some(&target_rot) = self.target_rotations.get(i) {
                    let cur = self.transforms[i].rotation_euler;
                    if (target_rot - cur).length() > 0.001 {
                        self.transforms[i].rotation_euler = cur.lerp(target_rot, blend);
                        self.animating = true;
                    } else {
                        self.transforms[i].rotation_euler = target_rot;
                    }
                }

                if let Some(&target_scale) = self.target_scales.get(i) {
                    let cur = self.transforms[i].scale;
                    if (target_scale - cur).length() > 0.001 {
                        self.transforms[i].scale = cur.lerp(target_scale, blend);
                        self.animating = true;
                    } else {
                        self.transforms[i].scale = target_scale;
                    }
                }

                if let Some(&target_op) = self.target_opacities.get(i) {
                    let cur = self.transforms[i].opacity;
                    if (target_op - cur).abs() > 0.001 {
                        self.transforms[i].opacity = cur + (target_op - cur) * blend;
                        self.animating = true;
                    } else {
                        self.transforms[i].opacity = target_op;
                    }
                }
            }
        }

        self.animating
    }

    /// Start RMB drag interaction with default mouse-tracking state
    pub fn on_rmb_press(&mut self, pos: (f32, f32)) {
        self.rmb_drag_state = Some(RmbDragState::new(pos));
    }

    /// Start RMB drag interaction respecting terminal mouse tracking and modifier overrides
    pub fn on_rmb_press_with_state(
        &mut self,
        pos: (f32, f32),
        mouse_tracking_active: bool,
        modifier_override: bool,
        on_chrome: bool,
    ) {
        let mut drag = RmbDragState::new(pos);
        drag.mouse_tracking_active = mouse_tracking_active;
        drag.modifier_override = modifier_override;
        drag.on_chrome = on_chrome;
        self.rmb_drag_state = Some(drag);
    }

    /// Handle RMB drag movement
    pub fn on_rmb_drag(&mut self, pos: (f32, f32), panel_count: usize, active_panel: usize) {
        let mut should_update = false;
        if let Some(ref mut drag) = self.rmb_drag_state {
            let (dx, _dy) = drag.update_position(pos);

            if drag.is_dragging
                && drag.should_handle_interaction()
                && self.view_mode == ViewMode::Orbit3D
            {
                self.orbit_offset_rad += dx * 0.007;
                should_update = true;
            }
        }
        if should_update {
            self.update_targets(panel_count, active_panel);
        }
    }

    /// End RMB drag, snap to nearest panel
    pub fn on_rmb_release(&mut self, panel_count: usize, active_panel: usize) -> Option<usize> {
        let result = if let Some(drag) = self.rmb_drag_state.take() {
            if drag.is_dragging
                && drag.should_handle_interaction()
                && self.view_mode == ViewMode::Orbit3D
                && panel_count > 0
            {
                self.snap_to_nearest_panel_from_active(panel_count, active_panel)
            } else {
                None
            }
        } else {
            None
        };

        self.orbit_offset_rad = 0.0;
        let next_active = result.unwrap_or(active_panel);
        self.update_targets(panel_count, next_active);
        result
    }

    /// Find nearest panel to front (+Z) given current orbit_offset_rad relative to active panel
    fn snap_to_nearest_panel_from_active(&self, count: usize, active: usize) -> Option<usize> {
        if count == 0 {
            return None;
        }
        let mut best_idx = active;
        let mut best_cos = f32::NEG_INFINITY;

        for i in 0..count {
            let rel = (i as isize - active as isize).rem_euclid(count as isize) as f32;
            let angle = rel * std::f32::consts::TAU / count as f32 + self.orbit_offset_rad;
            let frontness = angle.cos();
            if frontness > best_cos {
                best_cos = frontness;
                best_idx = i;
            }
        }

        Some(best_idx)
    }

    /// Find nearest panel to current orbit offset (relative to panel 0)
    #[allow(dead_code)]
    fn snap_to_nearest_panel(&self, count: usize) -> Option<usize> {
        self.snap_to_nearest_panel_from_active(count, 0)
    }

    /// Check if currently animating
    pub fn is_animating(&self) -> bool {
        self.animating
    }

    /// Check if actively dragging with RMB past threshold
    pub fn is_rmb_dragging(&self) -> bool {
        self.rmb_drag_state
            .as_ref()
            .is_some_and(|d| d.is_dragging && d.should_handle_interaction())
    }

    /// Set front panel to snap to 0 rotation for sharp rendering when not dragging
    pub fn apply_front_snap(&mut self, active_panel: usize) {
        let dragging = self.is_rmb_dragging();
        for (i, transform) in self.transforms.iter_mut().enumerate() {
            let should_snap = i == active_panel && !dragging;
            transform.is_front_snapped = should_snap || self.view_mode == ViewMode::Focus;
            if transform.is_front_snapped {
                transform.rotation_euler = Vec3::ZERO;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_layout_engine_new() {
        let engine = LayoutEngine::new(3, ViewMode::Orbit3D);
        assert_eq!(engine.transforms.len(), 3);
        assert_eq!(engine.view_mode, ViewMode::Orbit3D);
    }

    #[test]
    fn test_orbit3d_active_at_front() {
        let mut engine = LayoutEngine::new(3, ViewMode::Orbit3D);
        engine.update_targets(3, 0);

        let pos = engine.animation_states[0].target;
        assert!(pos.z > 1.0);
        assert!(pos.x.abs() < 0.1);

        // Other two panels should symmetrically flank left and right behind the front panel
        let p1 = engine.animation_states[1].target;
        let p2 = engine.animation_states[2].target;
        assert!(p1.z < pos.z && p2.z < pos.z);
        assert!((p1.x + p2.x).abs() < 0.01);
        assert!(p1.x.abs() > 1.0);
    }

    #[test]
    fn test_flip3d_positions() {
        let mut engine = LayoutEngine::new(3, ViewMode::Flip3D);
        engine.update_targets(3, 1);

        let pos = engine.animation_states[1].target;
        assert!(pos.x.abs() < 0.1);
    }

    #[test]
    fn test_grid_layout() {
        let mut engine = LayoutEngine::new(4, ViewMode::Grid);
        engine.update_targets(4, 0);

        let positions: Vec<_> = engine.animation_states.iter().map(|a| a.target).collect();

        for pos in &positions {
            assert_eq!(pos.z, 0.0);
        }
    }

    #[test]
    fn test_animation_step() {
        let mut engine = LayoutEngine::new(1, ViewMode::Grid);
        engine.update_targets(1, 0);

        for _ in 0..200 {
            engine.step(0.016);
            if !engine.is_animating() {
                break;
            }
        }

        let final_pos = engine.transforms[0].position;
        let target_pos = engine.animation_states[0].target;

        assert!((final_pos - target_pos).length() < 0.05);
    }

    #[test]
    fn test_rmb_drag_threshold() {
        let mut drag = RmbDragState::new((100.0, 100.0));

        drag.update_position((102.0, 102.0));
        assert!(!drag.is_dragging);

        drag.update_position((106.0, 106.0));
        assert!(drag.is_dragging);
    }

    #[test]
    fn test_front_snap() {
        let mut engine = LayoutEngine::new(3, ViewMode::Orbit3D);
        engine.apply_front_snap(1);

        assert!(!engine.transforms[0].is_front_snapped);
        assert!(engine.transforms[1].is_front_snapped);
        assert!(!engine.transforms[2].is_front_snapped);

        assert_eq!(engine.transforms[1].rotation_euler, Vec3::ZERO);
        assert_eq!(engine.transforms[1].opacity, 1.0);
    }

    #[test]
    fn test_snap_to_nearest_panel() {
        let engine = LayoutEngine::new(4, ViewMode::Orbit3D);

        let nearest = engine.snap_to_nearest_panel(4);
        assert_eq!(nearest, Some(0));
    }

    #[test]
    fn test_focus_mode_active_panel() {
        use crate::scene_pass::{panel_model_matrix, project_point};
        use glam::Mat4;

        let vw = 1916u32;
        let vh = 1020u32;
        let mut engine = LayoutEngine::new(3, ViewMode::Focus);
        engine.set_viewport_size(vw, vh);
        engine.update_targets(3, 1);

        let active_pos = engine.animation_states[1].target;
        let active_scale = engine.target_scales[1];
        assert!(
            active_pos.y > 0.0,
            "Focus panel should shift upward above bottom HUD"
        );
        assert!(
            active_scale.x > 1.2 && active_scale.y > 1.0,
            "Focus panel should scale up to fill 1916x1020 viewport, got {:?}",
            active_scale
        );
        assert_eq!(engine.target_opacities[1], 1.0);

        // Verify projected front corners fill ~94-96% of viewport width & usable height above HUD
        let transform = PanelTransform {
            position: active_pos,
            rotation_euler: Vec3::ZERO,
            scale: active_scale,
            opacity: 1.0,
            is_front_snapped: true,
        };
        let model = panel_model_matrix(&transform);
        let view = Mat4::look_at_rh(Vec3::new(0.0, 0.0, FOCUS_CAMERA_Z), Vec3::ZERO, Vec3::Y);
        let proj = Mat4::perspective_rh(
            SCENE_VFOV_DEG.to_radians(),
            vw as f32 / vh as f32,
            0.1,
            100.0,
        );
        let vp = proj * view;

        let hw = SLAB_WIDTH * 0.5;
        let hh = SLAB_HEIGHT * 0.5;
        let hd = SLAB_DEPTH * 0.5;
        let tl = project_point(model.transform_point3(Vec3::new(-hw, hh, hd)), vp, (vw, vh));
        let br = project_point(model.transform_point3(Vec3::new(hw, -hh, hd)), vp, (vw, vh));

        let screen_w = br.0 - tl.0;
        let screen_h = br.1 - tl.1;
        let width_fill = screen_w / vw as f32;
        let usable_h = vh as f32 - FOCUS_HUD_RESERVED_PX;
        let height_fill = screen_h / usable_h;

        assert!(
            (0.94..=0.96).contains(&width_fill),
            "Expected width fill 0.94..=0.96, got {:.4}",
            width_fill
        );
        assert!(
            (0.94..=0.96).contains(&height_fill),
            "Expected height fill above HUD 0.94..=0.96, got {:.4}",
            height_fill
        );
        assert!(
            br.1 < usable_h,
            "Focus panel bottom ({:.1}) must remain above bottom HUD ({:.1})",
            br.1,
            usable_h
        );
    }

    #[test]
    fn test_focus_mode_aspect_adapts_to_viewport() {
        let (_, wide_scale) = compute_focus_transform(2560, 1080);
        let (_, square_scale) = compute_focus_transform(800, 800);
        assert!(
            wide_scale.x / wide_scale.y > square_scale.x / square_scale.y,
            "Focus scale aspect must adapt to viewport aspect ratio"
        );
    }

    #[test]
    fn test_focus_mode_inactive_panels() {
        let mut engine = LayoutEngine::new(3, ViewMode::Focus);
        engine.update_targets(3, 1);

        for i in [0, 2] {
            let pos = engine.animation_states[i].target;
            assert!(pos.z < -5.0);
            assert_eq!(engine.target_opacities[i], 0.0);
        }
    }

    #[test]
    fn test_focus_mode_toggle() {
        let mut engine = LayoutEngine::new(2, ViewMode::Orbit3D);
        let initial_mode = engine.view_mode;

        engine.last_3d_mode = initial_mode;
        engine.view_mode = ViewMode::Focus;
        engine.update_targets(2, 0);

        engine.view_mode = engine.last_3d_mode;
        engine.last_3d_mode = ViewMode::Focus;
        engine.update_targets(2, 0);

        assert_eq!(engine.view_mode, ViewMode::Orbit3D);
    }

    #[test]
    fn test_reduced_motion_snaps_immediately() {
        let mut engine = LayoutEngine::new(3, ViewMode::Orbit3D);
        assert!(!engine.reduced_motion());
        engine.set_reduced_motion(true);
        assert!(engine.reduced_motion());

        engine.update_targets(3, 1);
        let still_animating = engine.step(0.016);
        assert!(!still_animating, "reduced_motion step must return false");
        assert!(
            !engine.is_animating(),
            "reduced_motion must clear animating flag"
        );

        for i in 0..3 {
            assert!(
                (engine.transforms[i].position - engine.animation_states[i].target).length() < 1e-6
            );
            assert!(
                (engine.transforms[i].rotation_euler - engine.target_rotations[i]).length() < 1e-6
            );
            assert!((engine.transforms[i].scale - engine.target_scales[i]).length() < 1e-6);
            assert!((engine.transforms[i].opacity - engine.target_opacities[i]).abs() < 1e-6);
        }
    }
}
