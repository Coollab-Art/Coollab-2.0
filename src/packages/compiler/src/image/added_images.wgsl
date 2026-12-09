@group(0) @binding(0) var a: texture_2d<f32>;
@group(0) @binding(1) var b: texture_2d<f32>;

@fragment
fn main(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let texel = vec2<i32>(position.xy);
    let b_texel = min(texel, vec2<i32>(textureDimensions(b)) - 1);
    let a_color = textureLoad(a, texel, 0);
    let b_color = textureLoad(b, b_texel, 0);
    return vec4f(a_color.rgb + b_color.rgb, a_color.a + b_color.a * (1.0 - a_color.a));
}
