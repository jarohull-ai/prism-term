//! 3D Ray-Slab Picking, Tab Bar Hit-Testing & Screen Projection
//!
//! Pure math helpers for transforming panel slabs, ray-casting screen coordinates
//! onto 3D beveled glass panels, hit-testing panel tab bars, and projecting 3D points.

use crate::layout::PanelTransform;
use crate::panel_pass::{
    tab_bar_rects_for_width, PANEL_TEX_HEIGHT, PANEL_TEX_WIDTH, TAB_BAR_HEIGHT,
};
use crate::scene_pass::{SLAB_DEPTH, SLAB_HEIGHT, SLAB_WIDTH};
use glam::{EulerRot, Mat4, Quat, Vec3, Vec4};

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

/// Project a 3D world point to 2D screen pixel coordinates.
pub fn project_point(point_3d: Vec3, vp_matrix: Mat4, viewport: (u32, u32)) -> (f32, f32) {
    let clip_space = vp_matrix * point_3d.extend(1.0);
    let w = clip_space.w;
    let ndc = clip_space.truncate() / w;
    let screen_x = (ndc.x + 1.0) * viewport.0 as f32 / 2.0;
    let screen_y = (1.0 - ndc.y) * viewport.1 as f32 / 2.0;
    (screen_x, screen_y)
}

#[cfg(test)]
mod tests {
    use super::*;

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
