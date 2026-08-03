struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) normal: vec3<f32>,
};

@fragment
fn main(in: VertexOutput) -> @location(0) vec4<f32> {
    let n = normalize(in.normal);
    let light_dir = normalize(vec3<f32>(1.0, 1.0, 1.0));
    let diff = max(dot(n, light_dir), 0.0);
    let color = vec3<f32>(0.0, 1.0, 1.0);
    let ambient = 0.2;
    return vec4<f32>(color * (diff + ambient), 1.0);
}
