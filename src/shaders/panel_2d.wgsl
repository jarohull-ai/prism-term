// Panel 2D Colored Quad Shader (Pass 1 Offscreen & Pass 2 HUD backdrop)
// Converts pixel coordinates into NDC and blends straight RGBA quads cleanly over premultiplied targets.

struct VertexInput {
    @location(0) position: vec2<f32>,
    @location(1) color: vec4<f32>,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) color: vec4<f32>,
};

struct ViewportUniform {
    size: vec4<f32>, // x = width, y = height, z = 0, w = 0
};

@group(0) @binding(0)
var<uniform> viewport: ViewportUniform;

@vertex
fn vs_main(input: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    let ndc_x = (input.position.x / viewport.size.x) * 2.0 - 1.0;
    let ndc_y = 1.0 - (input.position.y / viewport.size.y) * 2.0;
    out.clip_position = vec4<f32>(ndc_x, ndc_y, 0.0, 1.0);
    out.color = input.color;
    return out;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    return input.color;
}
