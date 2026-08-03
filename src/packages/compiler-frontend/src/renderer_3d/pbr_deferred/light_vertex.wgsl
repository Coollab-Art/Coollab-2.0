@vertex
fn main(@builtin(vertex_index) in_vertex_index: u32) -> @builtin(position) vec4<f32> {
    // Fullscreen triangle
    let corner = vec2<f32>(
        f32((in_vertex_index << 1u) & 2u),
        f32(in_vertex_index & 2u),
    );
    return vec4<f32>(corner * 2.0 - 1.0, 0.0, 1.0);
}
