// A passthrough: `HirTextMesher` already produced clip-space positions, with each
// glyph's transform baked in. The attribute names here are what the composite
// resolves its vertex buffer against, and their declared types are what the
// buffer layout is reflected from - so this file is the single statement of the
// geometry's memory layout.
struct VertexOutput {
    @builtin(position) clip_position: vec4f,
    @location(0) uv: vec2f,
    @location(1) color: vec4f,
};

@vertex
fn main(
    @location(0) position: vec2f,
    @location(1) uv: vec2f,
    @location(2) color: vec4f,
) -> VertexOutput {
    var out: VertexOutput;
    out.clip_position = vec4f(position, 0.0, 1.0);
    out.uv = uv;
    // Linear with straight alpha, as `HirRenderText` declares it and the
    // mesher writes it.
    out.color = color;
    return out;
}
