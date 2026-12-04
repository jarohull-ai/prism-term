// Beveled Glass 3D Shader (Pass 2)
// Renders 3D beveled glass slabs with Pass 1 texture sampling, ASTRA sheen,
// Fresnel grazing reflection, and dual Blinn-Phong specular glints.

struct VertexInput {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) region: f32,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) region: f32,
};

struct GlassUniforms {
    mvp: mat4x4<f32>,
    model: mat4x4<f32>,
    camera_pos: vec4<f32>,
    accent_color: vec4<f32>,
    params: vec4<f32>, // x = glass_density, y = opacity, z = is_active, w = time
};

@group(0) @binding(0)
var<uniform> uniforms: GlassUniforms;

@group(1) @binding(0)
var panel_tex: texture_2d<f32>;

@group(1) @binding(1)
var panel_sampler: sampler;

@vertex
fn vs_main(input: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    let world_pos4 = uniforms.model * vec4<f32>(input.pos, 1.0);
    out.clip_position = uniforms.mvp * vec4<f32>(input.pos, 1.0);
    out.world_pos = world_pos4.xyz;

    let normal_mat = mat3x3<f32>(
        uniforms.model[0].xyz,
        uniforms.model[1].xyz,
        uniforms.model[2].xyz,
    );
    out.world_normal = normalize(normal_mat * input.normal);
    out.uv = input.uv;
    out.region = input.region;
    return out;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    // Sample panel texture in uniform control flow (WGSL requirement)
    let panel_color = textureSample(panel_tex, panel_sampler, input.uv);

    let region = input.region;
    let glass_density = uniforms.params.x;
    let opacity = uniforms.params.y;
    let is_active = uniforms.params.z > 0.5;
    let time = uniforms.params.w;

    let N = normalize(input.world_normal);
    let V = normalize(uniforms.camera_pos.xyz - input.world_pos);
    let accent = uniforms.accent_color.rgb;

    // Region 0: Front terminal face (Pass 1 premultiplied texture + ASTRA sheen + top specular)
    if region < 0.5 {
        // Subtle ASTRA vertical glass sheen (#15bce4ed -> transparent from top to mid-panel)
        let sheen_rgb = vec3<f32>(0.737, 0.894, 0.929);
        let sheen_falloff = smoothstep(0.55, 0.0, input.uv.y);
        let sheen_alpha = 0.082 * sheen_falloff;

        // Crisp 1px top specular edge line
        let top_line = smoothstep(0.004, 0.0, input.uv.y) * select(0.18, 0.42, is_active);
        let top_spec_rgb = mix(vec3<f32>(0.92, 0.97, 1.0), accent, 0.35) * top_line;

        // Composite sheen & top specular over premultiplied Pass 1 panel texture
        let rgb = panel_color.rgb + sheen_rgb * sheen_alpha + top_spec_rgb;
        let alpha = clamp(panel_color.a + sheen_alpha * (1.0 - panel_color.a) + top_line * 0.4, 0.0, 1.0);

        // Scale premultiplied output by panel 3D opacity
        return vec4<f32>(rgb * opacity, alpha * opacity);
    }

    // Region 1: 45-degree chamfered glass bevel (Fresnel rim + dual directional Blinn-Phong glints)
    if region < 1.5 {
        let ndotv = max(dot(N, V), 0.0);
        let fresnel = pow(1.0 - ndotv, 3.0);

        // Dual directional lights (subtle slow drift keeps glass alive without distracting)
        let drift = sin(time * 0.35) * 0.12;
        let light_dir1 = normalize(vec3<f32>(0.55 + drift, 0.65, 1.0));
        let light_dir2 = normalize(vec3<f32>(-0.60, 0.35 - drift * 0.5, 0.85));

        let H1 = normalize(V + light_dir1);
        let H2 = normalize(V + light_dir2);

        let spec1 = pow(max(dot(N, H1), 0.0), 64.0);
        let spec2 = pow(max(dot(N, H2), 0.0), 64.0);

        let active_boost = select(0.65, 1.25, is_active);
        let base_glass = mix(vec3<f32>(0.06, 0.10, 0.15), accent * 0.42, select(0.22, 0.55, is_active));
        let rim_glow = mix(vec3<f32>(0.68, 0.86, 0.98), accent, select(0.30, 0.65, is_active)) * fresnel * 0.85 * active_boost;
        let icy_glint = vec3<f32>(0.95, 0.98, 1.0) * spec1 * 1.15 * active_boost;
        let accent_glint = mix(vec3<f32>(1.0), accent, 0.65) * spec2 * 0.95 * active_boost;

        let edge_rgb = base_glass + rim_glow + icy_glint + accent_glint;
        let edge_alpha = clamp(
            mix(0.32, 0.82, glass_density) * 0.6 + fresnel * 0.48 + (spec1 + spec2) * 0.55,
            0.0,
            0.96,
        ) * opacity;

        // Output premultiplied RGBA
        return vec4<f32>(edge_rgb * edge_alpha, edge_alpha);
    }

    // Region 2: Side thickness & back plate (smoked translucent glass tinted with accent when active)
    let ndotv = max(dot(N, V), 0.0);
    let side_fresnel = pow(1.0 - ndotv, 2.5);
    let base_smoked = vec3<f32>(0.03, 0.05, 0.08);
    let active_tint = accent * select(0.10, 0.42, is_active);
    let side_rgb = base_smoked + active_tint * (0.45 + side_fresnel * 0.55);
    let side_alpha = clamp(
        mix(0.28, 0.68, glass_density) * select(0.75, 1.0, is_active) + side_fresnel * 0.2,
        0.0,
        0.92,
    ) * opacity;

    return vec4<f32>(side_rgb * side_alpha, side_alpha);
}
