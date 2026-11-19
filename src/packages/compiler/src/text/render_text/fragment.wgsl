@group(0) @binding(0) var t_atlas: texture_2d<f32>;
@group(0) @binding(1) var s_atlas: sampler;

@fragment
fn main(@location(0) uv: vec2f, @location(1) color: vec4f) -> @location(0) vec4f {
    // The atlas holds a white glyph mask (or a colour glyph), linear and
    // premultiplied, and the vertex its colour, linear with straight alpha: the
    // colour tints and fades the glyph, written premultiplied.
    let glyph = textureSample(t_atlas, s_atlas, uv);
    return vec4f(glyph.rgb * color.rgb * color.a, glyph.a * color.a);
}
