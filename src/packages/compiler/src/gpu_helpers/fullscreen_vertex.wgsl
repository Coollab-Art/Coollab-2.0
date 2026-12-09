// `uv_from_clip` is one of the frame's functions (`FRAME_WGSL`), which `hir_fullscreen_pass.rs` prepends.
struct VertexOutput {
    @builtin(position) clip_position: vec4f,
    @location(0) uv: vec2f,
};

@vertex
fn main(@builtin(vertex_index) in_vertex_index: u32) -> VertexOutput {
    var out: VertexOutput;
    let x = f32(1 - i32(in_vertex_index)) * 4.0;
    let y = f32(i32(in_vertex_index & 1u) * 2 - 1) * 4.0;
    out.clip_position = vec4f(x, y, 0.0, 1.0);
    out.uv = uv_from_clip(vec2f(x, y));
    return out;
}
