use bytemuck::{Pod, Zeroable};

/// GPU-compatible vertex format for the beveled glass slab
#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub struct Vertex {
    /// 3D position
    pub pos: [f32; 3],
    /// Surface normal for lighting
    pub normal: [f32; 3],
    /// UV texture coordinates (v=0 at top, v=1 at bottom)
    pub uv: [f32; 2],
    /// Region identifier: 0=front face, 1=45° bevel edges, 2=side thickness & back
    pub region: f32,
}

impl Vertex {
    /// Vertex buffer layout matching `bevel_glass.wgsl` (`@location(0..3)`)
    pub const fn buffer_layout() -> wgpu::VertexBufferLayout<'static> {
        const ATTRIBS: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![
            0 => Float32x3,
            1 => Float32x3,
            2 => Float32x2,
            3 => Float32,
        ];
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Vertex>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &ATTRIBS,
        }
    }
}

/// Build a watertight procedural beveled glass slab mesh with 45° chamfered front perimeter.
///
/// # Arguments
/// * `width` - outer slab width (X axis)
/// * `height` - outer slab height (Y axis)
/// * `depth` - outer slab thickness (Z axis)
/// * `bevel` - 45° chamfer width around front face
///
/// # Returns
/// `(vertices, indices)` where indices are `u16` CCW outward-facing triangles.
pub fn build_beveled_slab(
    width: f32,
    height: f32,
    depth: f32,
    bevel: f32,
) -> (Vec<Vertex>, Vec<u16>) {
    let mut vertices = Vec::with_capacity(48);
    let mut indices = Vec::with_capacity(72);

    let hw = width * 0.5;
    let hh = height * 0.5;
    let hd = depth * 0.5;
    let b = bevel.min(hw * 0.4).min(hh * 0.4).min(depth * 0.9);

    let ihw = hw - b;
    let ihh = hh - b;
    let z_front = hd;
    let z_rim = hd - b;
    let z_back = -hd;

    let mut add_quad = |p0: [f32; 3],
                        p1: [f32; 3],
                        p2: [f32; 3],
                        p3: [f32; 3],
                        normal: [f32; 3],
                        uvs: [[f32; 2]; 4],
                        region: f32| {
        let base = vertices.len() as u16;
        vertices.push(Vertex {
            pos: p0,
            normal,
            uv: uvs[0],
            region,
        });
        vertices.push(Vertex {
            pos: p1,
            normal,
            uv: uvs[1],
            region,
        });
        vertices.push(Vertex {
            pos: p2,
            normal,
            uv: uvs[2],
            region,
        });
        vertices.push(Vertex {
            pos: p3,
            normal,
            uv: uvs[3],
            region,
        });
        // CCW quad split into two triangles: (0, 1, 2) and (0, 2, 3)
        indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    };

    // === REGION 0: FRONT DISPLAY FACE (Z = +hd, normal = +Z) ===
    // UV (0,0) = top-left, (1,1) = bottom-right for direct sampling of Pass 1 texture
    add_quad(
        [-ihw, -ihh, z_front], // bottom-left
        [ihw, -ihh, z_front],  // bottom-right
        [ihw, ihh, z_front],   // top-right
        [-ihw, ihh, z_front],  // top-left
        [0.0, 0.0, 1.0],
        [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
        0.0,
    );

    // === REGION 1: FOUR 45° CHAMFERED FRONT BEVEL STRIPS ===
    let inv_sqrt2 = std::f32::consts::FRAC_1_SQRT_2;

    // Top bevel: inner top edge -> outer top rim (normal = (0, +0.707, +0.707))
    add_quad(
        [-ihw, ihh, z_front],
        [ihw, ihh, z_front],
        [hw, hh, z_rim],
        [-hw, hh, z_rim],
        [0.0, inv_sqrt2, inv_sqrt2],
        [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        1.0,
    );

    // Bottom bevel: outer bottom rim -> inner bottom edge (normal = (0, -0.707, +0.707))
    add_quad(
        [-hw, -hh, z_rim],
        [hw, -hh, z_rim],
        [ihw, -ihh, z_front],
        [-ihw, -ihh, z_front],
        [0.0, -inv_sqrt2, inv_sqrt2],
        [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
        1.0,
    );

    // Left bevel: outer left rim -> inner left edge (normal = (-0.707, 0, +0.707))
    add_quad(
        [-hw, -hh, z_rim],
        [-ihw, -ihh, z_front],
        [-ihw, ihh, z_front],
        [-hw, hh, z_rim],
        [-inv_sqrt2, 0.0, inv_sqrt2],
        [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
        1.0,
    );

    // Right bevel: inner right edge -> outer right rim (normal = (+0.707, 0, +0.707))
    add_quad(
        [ihw, -ihh, z_front],
        [hw, -hh, z_rim],
        [hw, hh, z_rim],
        [ihw, ihh, z_front],
        [inv_sqrt2, 0.0, inv_sqrt2],
        [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
        1.0,
    );

    // === REGION 2: SIDE THICKNESS WALLS (Z = z_rim .. z_back) ===
    // Top wall (normal = +Y)
    add_quad(
        [-hw, hh, z_rim],
        [hw, hh, z_rim],
        [hw, hh, z_back],
        [-hw, hh, z_back],
        [0.0, 1.0, 0.0],
        [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        2.0,
    );

    // Bottom wall (normal = -Y)
    add_quad(
        [-hw, -hh, z_back],
        [hw, -hh, z_back],
        [hw, -hh, z_rim],
        [-hw, -hh, z_rim],
        [0.0, -1.0, 0.0],
        [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        2.0,
    );

    // Left wall (normal = -X)
    add_quad(
        [-hw, -hh, z_back],
        [-hw, -hh, z_rim],
        [-hw, hh, z_rim],
        [-hw, hh, z_back],
        [-1.0, 0.0, 0.0],
        [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
        2.0,
    );

    // Right wall (normal = +X)
    add_quad(
        [hw, -hh, z_rim],
        [hw, -hh, z_back],
        [hw, hh, z_back],
        [hw, hh, z_rim],
        [1.0, 0.0, 0.0],
        [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
        2.0,
    );

    // === REGION 2: BACK FACE (Z = z_back, normal = -Z) ===
    add_quad(
        [hw, -hh, z_back],
        [-hw, -hh, z_back],
        [-hw, hh, z_back],
        [hw, hh, z_back],
        [0.0, 0.0, -1.0],
        [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
        2.0,
    );

    (vertices, indices)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_build_beveled_slab() {
        let (vertices, indices) = build_beveled_slab(2.0, 1.5, 0.1, 0.05);

        assert!(!vertices.is_empty());
        assert_eq!(indices.len() % 3, 0);
        assert!(!indices.is_empty());

        let max_idx = vertices.len() as u16;
        for &idx in &indices {
            assert!(idx < max_idx);
        }
    }

    #[test]
    fn test_vertex_regions() {
        let (vertices, _) = build_beveled_slab(2.0, 1.5, 0.1, 0.05);

        let has_front = vertices.iter().any(|v| (v.region - 0.0).abs() < 0.01);
        let has_bevel = vertices.iter().any(|v| (v.region - 1.0).abs() < 0.01);
        let has_back = vertices.iter().any(|v| (v.region - 2.0).abs() < 0.01);

        assert!(has_front, "Should have front face vertices");
        assert!(has_bevel, "Should have bevel vertices");
        assert!(has_back, "Should have back/side vertices");
    }

    #[test]
    fn test_vertex_normals() {
        let (vertices, _) = build_beveled_slab(2.0, 1.5, 0.1, 0.05);

        for vertex in &vertices {
            let norm_len =
                (vertex.normal[0].powi(2) + vertex.normal[1].powi(2) + vertex.normal[2].powi(2))
                    .sqrt();
            assert!(
                (norm_len - 1.0).abs() < 0.01,
                "Normal should be unit length: {}",
                norm_len
            );
        }
    }

    #[test]
    fn test_vertex_format() {
        let (vertices, _) = build_beveled_slab(1.0, 1.0, 0.1, 0.05);

        for vertex in &vertices {
            assert!(vertex.uv[0] >= -0.1 && vertex.uv[0] <= 1.1);
            assert!(vertex.uv[1] >= -0.1 && vertex.uv[1] <= 1.1);
        }
        assert_eq!(std::mem::size_of::<Vertex>(), 36);
    }

    #[test]
    fn test_no_degenerate_triangles() {
        let (_vertices, indices) = build_beveled_slab(2.0, 1.5, 0.1, 0.05);

        for triangle in indices.chunks(3) {
            assert_eq!(triangle.len(), 3);
            assert!(
                triangle[0] != triangle[1]
                    && triangle[1] != triangle[2]
                    && triangle[0] != triangle[2]
            );
        }
    }

    #[test]
    fn test_mesh_symmetry() {
        let (vertices, _) = build_beveled_slab(4.0, 2.0, 0.2, 0.1);

        for v in &vertices {
            let mirror = [-v.pos[0], v.pos[1], v.pos[2]];
            assert!(
                vertices.iter().any(|ov| {
                    (ov.pos[0] - mirror[0]).abs() < 0.01
                        && (ov.pos[1] - mirror[1]).abs() < 0.01
                        && (ov.pos[2] - mirror[2]).abs() < 0.01
                }),
                "Every vertex should have an X-mirror counterpart"
            );
        }
    }
}
