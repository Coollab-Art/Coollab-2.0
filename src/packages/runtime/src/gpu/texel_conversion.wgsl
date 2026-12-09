// `TexelSteps`' flags, applied by `converted` in their order, each by its
// function of `encoding_conversion.wgsl`: `converted` and the flags'
// constants (`UNPREMULTIPLY`, ...) are written before this file by
// `texel_conversion_wgsl`, from the Rust that sets them
// (`TexelStep::IN_ORDER`), as are `TexelValueConversion`'s (`VALUE_TYPE_GREY`,
// ...), and `encoding_conversion.wgsl` itself.
// `TexelConversion::flags` gives the steps done to each texel, then those
// done after filtering, each word passed to its function below. Only the
// value filtered goes through the value conversion (`apply_value_conversion`).

// `TexelConversion::params`: the backdrop a colour is composited over, in
// linear light, and what a filtered texel's value is converted with.
struct TexelParams {
    backdrop: vec4<f32>,
    // `VALUE_TYPE_AFFINE`'s scale and offset.
    value_type_step: vec4<f32>,
    // `FIT_CLAMP`'s bounds, `FIT_WRAP`'s start and period, or
    // `FIT_AFFINE`'s scale and offset.
    fit: vec4<f32>,
    value_conversion_flags: u32,
}

// What a conversion with nothing to composite and no value to convert uses:
// a mip level's.
const NO_TEXEL_PARAMS: TexelParams = TexelParams(vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0), 0u);

fn per_texel(texel: vec4<f32>, steps: u32, params: TexelParams) -> vec4<f32> {
    return converted(texel, steps, params, false);
}

fn after_filtering(texel: vec4<f32>, steps: u32, params: TexelParams) -> vec4<f32> {
    return converted(texel, steps, params, true);
}

// `TexelValueConversion`'s steps, in linear straight light: a ValueType step,
// then a fit, each channel by the function of `value_conversion.wgsl` a
// ValueFunction's conversion calls. A number is the red channel, written to all
// three.
fn apply_value_conversion(rgb_in: vec3<f32>, params: TexelParams) -> vec3<f32> {
    var rgb = rgb_in;
    let steps = params.value_conversion_flags;
    if ((steps & VALUE_TYPE_GREY) != 0u) {
        rgb = texel_from_oklab(vec4<f32>(rgb.r, 0.0, 0.0, 1.0)).rgb;
    }
    if ((steps & VALUE_TYPE_LIGHTNESS) != 0u) {
        rgb = vec3<f32>(texel_to_oklab(vec4<f32>(rgb, 1.0)).x);
    }
    if ((steps & VALUE_TYPE_AVERAGE) != 0u) {
        rgb = vec3<f32>(average_of(rgb));
    }
    if ((steps & VALUE_TYPE_AFFINE) != 0u) {
        rgb = affine_mapped_rgb(rgb, params.value_type_step.x, params.value_type_step.y);
    }
    if ((steps & VALUE_TYPE_ROUND) != 0u) {
        rgb = round(rgb);
    }
    if ((steps & VALUE_TYPE_FLOOR) != 0u) {
        rgb = floor(rgb);
    }
    if ((steps & VALUE_TYPE_CEIL) != 0u) {
        rgb = ceil(rgb);
    }
    if ((steps & FIT_CLAMP) != 0u) {
        rgb = clamp(rgb, vec3<f32>(params.fit.x), vec3<f32>(params.fit.y));
    }
    if ((steps & FIT_WRAP) != 0u) {
        rgb = wrapped_rgb_into(rgb, params.fit.x, params.fit.y);
    }
    if ((steps & FIT_AFFINE) != 0u) {
        rgb = affine_mapped_rgb(rgb, params.fit.x, params.fit.y);
    }
    return rgb;
}

