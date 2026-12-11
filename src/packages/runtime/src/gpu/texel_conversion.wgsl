// `TexelSteps`' flags, applied by `converted` in their order, each by its
// function of `encoding_conversion.wgsl`: `converted` and the flags'
// constants (`UNPREMULTIPLY`, ...) are written before this file by
// `texel_conversion_wgsl`, from the Rust that sets them
// (`TexelStep::IN_ORDER`), as is `encoding_conversion.wgsl` itself.
// `TexelConversion::flags` gives the steps done to each texel, then those
// done after filtering, each word passed to its function below.

// `TexelConversion::params`: the backdrop a colour is composited over, in
// linear light.
struct TexelParams {
    backdrop: vec4<f32>,
}

// What a conversion with nothing to composite uses: a mip level's.
const NO_TEXEL_PARAMS: TexelParams = TexelParams(vec4<f32>(0.0));

fn per_texel(texel: vec4<f32>, steps: u32, params: TexelParams) -> vec4<f32> {
    return converted(texel, steps, params);
}

fn after_filtering(texel: vec4<f32>, steps: u32, params: TexelParams) -> vec4<f32> {
    return converted(texel, steps, params);
}
