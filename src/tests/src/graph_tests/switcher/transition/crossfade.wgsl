@group(0) @binding(0) var t_start: texture_2d<f32>;
@group(0) @binding(1) var t_end: texture_2d<f32>;
@group(0) @binding(2) var s_scene: sampler;

struct Params {
    progress: f32,
};
@group(0) @binding(3) var<uniform> params: Params;

@fragment
fn main(@builtin(position) position: vec4f, @location(0) uv: vec2<f32>) -> @location(0) vec4f {
    let start = textureSample(t_start, s_scene, uv);
    let end = textureSample(t_end, s_scene, uv);
    return mix(start, end, params.progress);
}
