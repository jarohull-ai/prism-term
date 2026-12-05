// Beveled Glass 3D Shader (Pass 2)
// Renders 3D beveled glass slabs with Pass 1 texture sampling, ASTRA sheen,
// Fresnel grazing reflection, dual Blinn-Phong specular glints, theme border tint,
// renderer surface window_opacity, and reduced_transparency accessibility floor.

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
    params: vec4<f32>,       // x = glass_density, y = opacity, z = is_active, w = time
    border_color: vec4<f32>, // xyz = active/inactive panel border RGB, w = 1.0
    glass_fx: vec4<f32>,     // x = fresnel_strength, y = glow_intensity, z = reflection_strength, w = border_brightness
    surface_fx: vec4<f32>,   // x = window_opacity, y = reduced_transparency, z = is_light_mode, w = 0.0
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

    let fresnel_strength = max(uniforms.glass_fx.x, 0.0);
    let glow_intensity = max(uniforms.glass_fx.y, 0.0);
    let reflection_strength = max(uniforms.glass_fx.z, 0.0);
    let border_brightness = max(uniforms.glass_fx.w, 0.0);

    let window_opacity = clamp(uniforms.surface_fx.x, 0.35, 1.0);
    let reduced_transparency = uniforms.surface_fx.y > 0.5;
    let is_light_mode = uniforms.surface_fx.z > 0.5;
    let surface_scale = opacity * window_opacity;

    let N = normalize(input.world_normal);
    let V = normalize(uniforms.camera_pos.xyz - input.world_pos);
    let accent = uniforms.accent_color.rgb;
    let border_rgb = uniforms.border_color.rgb * border_brightness;

    // Region 0: Front terminal face (Pass 1 premultiplied texture + ASTRA sheen + top specular)
    if region < 0.5 {
        let refl_scale = reflection_strength * select(1.0, 0.15, reduced_transparency);

        // Subtle ASTRA vertical glass sheen (#15bce4ed -> transparent from top to mid-panel)
        let sheen_rgb = select(
            vec3<f32>(0.737, 0.894, 0.929),
            vec3<f32>(0.96, 0.98, 1.0),
            is_light_mode,
        );
        let sheen_falloff = smoothstep(0.55, 0.0, input.uv.y);
        let sheen_alpha = 0.082 * sheen_falloff * refl_scale;

        // Crisp 1px top specular edge line
        let top_line = smoothstep(0.004, 0.0, input.uv.y) * select(0.18, 0.42, is_active) * refl_scale;
        let top_spec_rgb = mix(vec3<f32>(0.92, 0.97, 1.0), accent, 0.35) * top_line;

        // Composite sheen & top specular over premultiplied Pass 1 panel texture
        let rgb = panel_color.rgb + sheen_rgb * sheen_alpha + top_spec_rgb;
        let raw_alpha = clamp(
            panel_color.a + sheen_alpha * (1.0 - panel_color.a) + top_line * 0.4,
            0.0,
            1.0,
        );
        let alpha = select(raw_alpha, max(raw_alpha, 0.95), reduced_transparency);

        // Multiply premultiplied RGBA output cleanly by panel 3D opacity * window_opacity
        return vec4<f32>(rgb * surface_scale, alpha * surface_scale);
    }

    // Region 1: 45-degree chamfered glass bevel (Fresnel rim + dual directional Blinn-Phong glints)
    if region < 1.5 {
        let ndotv = max(dot(N, V), 0.0);
        let glare_atten = select(1.0, 0.25, reduced_transparency);
        let fresnel = pow(1.0 - ndotv, 3.0) * fresnel_strength * glare_atten;
        let refl_scale = reflection_strength * glare_atten;

        // Dual directional lights (subtle slow drift keeps glass alive without distracting)
        let drift = sin(time * 0.35) * 0.12;
        let light_dir1 = normalize(vec3<f32>(0.55 + drift, 0.65, 1.0));
        let light_dir2 = normalize(vec3<f32>(-0.60, 0.35 - drift * 0.5, 0.85));

        let H1 = normalize(V + light_dir1);
        let H2 = normalize(V + light_dir2);

        let spec1 = pow(max(dot(N, H1), 0.0), 64.0) * refl_scale;
        let spec2 = pow(max(dot(N, H2), 0.0), 64.0) * refl_scale;

        let active_boost = select(0.65, 1.25, is_active);
        let bevel_substrate = select(
            vec3<f32>(0.06, 0.10, 0.15),
            vec3<f32>(0.78, 0.82, 0.88),
            is_light_mode,
        );
        let border_mix = select(
            select(0.28, 0.58, is_active),
            select(0.55, 0.82, is_active),
            reduced_transparency,
        );
        let base_glass = mix(
            bevel_substrate,
            border_rgb * select(0.50, 0.72, reduced_transparency),
            border_mix,
        );
        let rim_tint = mix(border_rgb, accent, 0.5);
        let rim_glow = mix(vec3<f32>(0.68, 0.86, 0.98), rim_tint, select(0.30, 0.65, is_active))
            * fresnel
            * (0.65 + 0.20 * glow_intensity)
            * active_boost;
        let icy_glint = vec3<f32>(0.95, 0.98, 1.0) * spec1 * 1.15 * active_boost;
        let accent_glint = mix(vec3<f32>(1.0), accent, 0.65) * spec2 * 0.95 * active_boost;

        let edge_rgb = base_glass + rim_glow + icy_glint + accent_glint;
        let raw_edge_alpha = clamp(
            mix(0.32, 0.82, glass_density) * 0.6 + fresnel * 0.48 + (spec1 + spec2) * 0.55,
            0.0,
            0.96,
        );
        let edge_alpha = select(raw_edge_alpha, max(raw_edge_alpha, 0.92), reduced_transparency)
            * surface_scale;

        // Output premultiplied RGBA scaled by window_opacity
        return vec4<f32>(edge_rgb * edge_alpha, edge_alpha);
    }

    // Region 2: Side thickness & back plate (smoked translucent glass with subtle rim glow)
    let ndotv = max(dot(N, V), 0.0);
    let side_fresnel = pow(1.0 - ndotv, 2.5) * fresnel_strength;
    let base_smoked = select(
        vec3<f32>(0.03, 0.05, 0.08),
        vec3<f32>(0.68, 0.73, 0.80),
        is_light_mode,
    );
    let glow_scale = glow_intensity * select(1.0, 0.35, reduced_transparency);
    let rim_color = mix(border_rgb, accent, select(0.25, 0.65, is_active));
    let active_tint = rim_color * select(0.14, 0.42, is_active) * glow_scale;
    let side_rgb = base_smoked + active_tint * (0.45 + side_fresnel * 0.55);
    let raw_side_alpha = clamp(
        mix(0.28, 0.68, glass_density) * select(0.75, 1.0, is_active) + side_fresnel * 0.2 * glow_scale,
        0.0,
        0.92,
    );
    let side_alpha = select(raw_side_alpha, max(raw_side_alpha, 0.92), reduced_transparency)
        * surface_scale;

    return vec4<f32>(side_rgb * side_alpha, side_alpha);
}
