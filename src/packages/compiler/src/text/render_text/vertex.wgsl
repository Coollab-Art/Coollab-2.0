// A passthrough: `DtnTextMesher` already produced clip-space positions, with each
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
    // Decoded here, once per vertex: the fragment works in linear light.
    // TODO(Color) a vertex attribute declares no encoding the compiler could
    // convert the mesher's sRGB colour from (a vertex buffer is bare floats),
    // and a colour value has no conversion of its space either: once one of
    // them has, the compiler converts it and this decode goes.
    // Clamped into [0, 1], which the image it is drawn into declares it holds:
    // a text colour typed past 1 is clipped.
    // TODO(Color) keep it, in an image declared overshooting, without warning
    // every 8-bit reader of a text in range.
    out.color = vec4f(srgb_to_linear(clamp(color.rgb, vec3f(0.0), vec3f(1.0))), color.a);
    return out;
}

fn srgb_to_linear(c: vec3f) -> vec3f {
    return select(pow((c + 0.055) / 1.055, vec3f(2.4)), c / 12.92, c <= vec3f(0.04045));
}
