struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) tangent: vec3<f32>,
    @location(4) bitangent: vec3<f32>,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) tangent: vec3<f32>,
    @location(3) bitangent: vec3<f32>,
};

@vertex
fn main(model: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    // Simple hardcoded perspective/view logic (same as blinn_phong test)
    let scaled = model.position * 0.5;
    // wgpu clips z outside [0, 1], so shift the model into that range.
    // Z must be inverted because +Z (closest to camera) maps to 0.0 (near) and -Z (furthest) maps to 1.0 (far)
    out.clip_position = vec4<f32>(scaled.xy, 0.5 - scaled.z, 1.0);
    out.normal = model.normal;
    out.uv = model.uv;
    out.tangent = model.tangent;
    out.bitangent = model.bitangent;
    return out;
}
