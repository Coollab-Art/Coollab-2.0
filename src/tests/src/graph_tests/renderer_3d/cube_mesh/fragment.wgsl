struct VertexOutput {
    @builtin(position) clip_position: vec4f,
    @location(0) normal: vec3f,
};

@fragment
fn main(in: VertexOutput) -> @location(0) vec4f {
    // Flat diffuse shading: each face gets its own brightness, so the picture
    // shows that the per-vertex normals arrived alongside the positions.
    let object_color = vec3f(1.0, 1.0, 0.0);
    let light_dir = normalize(vec3f(0.4, 1.0, -0.6));
    let diff = max(dot(normalize(in.normal), light_dir), 0.0);
    return vec4f(object_color * (0.2 + 0.8 * diff), 1.0);
}
