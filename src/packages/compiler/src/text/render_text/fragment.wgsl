@group(0) @binding(0) var t_atlas: texture_2d<f32>;
@group(0) @binding(1) var s_atlas: sampler;

@fragment
fn main(@location(0) uv: vec2f, @location(1) color: vec4f) -> @location(0) vec4f {
    // The atlas holds a white glyph mask in straight alpha, so the vertex color
    // both tints and fades the glyph.
    return textureSample(t_atlas, s_atlas, uv) * color;
}
