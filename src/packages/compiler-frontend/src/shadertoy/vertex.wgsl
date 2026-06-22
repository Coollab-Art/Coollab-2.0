struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
};

@vertex
fn main(@builtin(vertex_index) in_vertex_index: u32) -> VertexOutput {
    var out: VertexOutput;
    const vertices = array<vec2f, 3>(vec2f(-1, -1), vec2f(3, -1), vec2f(-1, 3));
    out.clip_position = vec4<f32>(vertices[in_vertex_index], 0.0, 1.0);
    return out;
}