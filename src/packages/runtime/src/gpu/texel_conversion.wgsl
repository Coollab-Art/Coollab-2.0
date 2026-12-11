// What `converted` - applying the steps its `steps` flags set, in their order - takes beside a
// texel. `converted`, the flags' constants (`UNPREMULTIPLY`, ...) and `encoding_conversion.wgsl`
// are written before this file by `texel_conversion_wgsl`, from the Rust that sets them
// (`TexelStep::IN_ORDER`). `TexelConversion::flags` gives the steps done to each texel, then those
// done after filtering, each word passed to its call of `converted`.

// `TexelConversion::params`: the backdrop a colour is composited over, in
// linear light.
struct TexelParams {
    backdrop: vec4<f32>,
}

// What a conversion with nothing to composite uses: a mip level's.
const NO_TEXEL_PARAMS: TexelParams = TexelParams(vec4<f32>(0.0));
