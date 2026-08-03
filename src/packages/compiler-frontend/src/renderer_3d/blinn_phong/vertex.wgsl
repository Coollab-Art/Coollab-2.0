struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) normal: vec3<f32>,
};

@vertex
fn main(model: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    let scaled = model.position * 0.5;
    out.clip_position = vec4<f32>(scaled.xy, scaled.z + 0.5, 1.0);
    out.normal = model.normal;
    return out;
}
