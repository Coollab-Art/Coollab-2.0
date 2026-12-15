struct Params {
    brightness: f32,
};
@group(0) @binding(0) var<uniform> params: Params;

@fragment
fn main(@builtin(position) position: vec4f, @location(0) uv: vec2<f32>) -> @location(0) vec4f {
    return vec4f(vec3f(params.brightness), 1.0);
}
