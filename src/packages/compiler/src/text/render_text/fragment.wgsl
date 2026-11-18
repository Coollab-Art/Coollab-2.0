@group(0) @binding(0) var t_atlas: texture_2d<f32>;
@group(0) @binding(1) var s_atlas: sampler;

@fragment
fn main(@location(0) uv: vec2f, @location(1) color: vec4f) -> @location(0) vec4f {
    // The atlas holds a white glyph mask (or a colour glyph), sRGB and
    // premultiplied, and the vertex its colour, sRGB with straight alpha: the
    // colour tints and fades the glyph, in linear light, written premultiplied.
    let glyph = textureSample(t_atlas, s_atlas, uv);
    let glyph_straight_rgb = glyph.rgb / max(glyph.a, 1e-6);
    let linear = srgb_to_linear(glyph_straight_rgb) * srgb_to_linear(color.rgb);
    let alpha = glyph.a * color.a;
    return vec4f(linear * alpha, alpha);
}

fn srgb_to_linear(c: vec3f) -> vec3f {
    return select(pow((c + 0.055) / 1.055, vec3f(2.4)), c / 12.92, c <= vec3f(0.04045));
}
