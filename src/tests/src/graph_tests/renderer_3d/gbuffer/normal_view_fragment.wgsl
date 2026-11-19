// The normal target seen as a colour: each direction mapped into [0, 1], and
// transparent where no surface was drawn, which the albedo's alpha says.
@group(0) @binding(0) var t_albedo: texture_2d<f32>;
@group(0) @binding(1) var t_normal: texture_2d<f32>;

@fragment
fn main(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let texel = vec2<i32>(position.xy);
    if (textureLoad(t_albedo, texel, 0).a == 0.0) {
        return vec4f(0.0);
    }
    return vec4f(textureLoad(t_normal, texel, 0).xyz * 0.5 + 0.5, 1.0);
}
