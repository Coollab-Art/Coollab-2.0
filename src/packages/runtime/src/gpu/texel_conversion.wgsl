// `TexelSteps`' flags, applied by `converted` in their order, each by its
// function of `encoding_conversion.wgsl`: `converted` and the flags'
// constants (`UNPREMULTIPLY`, ...) are written before this file by
// `texel_conversion_wgsl`, from the Rust that sets them
// (`TexelStep::IN_ORDER`), as are `TexelValueConversion`'s (`VALUE_TYPE_GREY`,
// ...), and `encoding_conversion.wgsl` itself.
// `TexelConversion::flags` puts the steps done to each texel in the low
// sixteen bits, those done after filtering in the next sixteen. Only the
// value filtered goes through the value conversion (`apply_value_conversion`).

// `TexelConversion::params`: the backdrop a colour is composited over, in
// linear light, and what a filtered texel's value is converted with.
struct TexelParams {
    backdrop: vec4<f32>,
    // `VALUE_TYPE_AFFINE`'s scale and offset.
    value_type_step: vec4<f32>,
    // `DOMAIN_FIT_CLAMP`'s bounds, `DOMAIN_FIT_WRAP`'s start and period, or
    // `DOMAIN_FIT_AFFINE`'s scale and offset.
    domain_fit: vec4<f32>,
    value_conversion_flags: u32,
}

// What a conversion with nothing to composite and no value to convert uses:
// a mip level's.
const NO_TEXEL_PARAMS: TexelParams = TexelParams(vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0), 0u);

fn per_texel(texel: vec4<f32>, conversion: u32, params: TexelParams) -> vec4<f32> {
    return converted(texel, conversion & 65535u, params, false);
}

fn after_filtering(texel: vec4<f32>, conversion: u32, params: TexelParams) -> vec4<f32> {
    return converted(texel, conversion >> 16u, params, true);
}

// `TexelValueConversion`'s steps, in linear straight light: a ValueType step,
// then a domain fit, each channel by the function of `value_conversion.wgsl` a
// ValueFunction's conversion calls. A number is the red channel, written to all
// three.
fn apply_value_conversion(rgb_in: vec3<f32>, params: TexelParams) -> vec3<f32> {
    var rgb = rgb_in;
    let steps = params.value_conversion_flags;
    if ((steps & VALUE_TYPE_GREY) != 0u) {
        rgb = vec3<f32>(rgb.r);
    }
    if ((steps & VALUE_TYPE_LUMINANCE) != 0u) {
        rgb = vec3<f32>(luminance(rgb));
    }
    if ((steps & VALUE_TYPE_AVERAGE) != 0u) {
        rgb = vec3<f32>(average_of(rgb));
    }
    if ((steps & VALUE_TYPE_AFFINE) != 0u) {
        let scale = params.value_type_step.x;
        let offset = params.value_type_step.y;
        rgb = vec3<f32>(
            affine_mapped(rgb.r, scale, offset),
            affine_mapped(rgb.g, scale, offset),
            affine_mapped(rgb.b, scale, offset),
        );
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
    if ((steps & DOMAIN_FIT_CLAMP) != 0u) {
        rgb = clamp(rgb, vec3<f32>(params.domain_fit.x), vec3<f32>(params.domain_fit.y));
    }
    if ((steps & DOMAIN_FIT_WRAP) != 0u) {
        let start = params.domain_fit.x;
        let period = params.domain_fit.y;
        rgb = vec3<f32>(
            wrapped_into(rgb.r, start, period),
            wrapped_into(rgb.g, start, period),
            wrapped_into(rgb.b, start, period),
        );
    }
    if ((steps & DOMAIN_FIT_AFFINE) != 0u) {
        let scale = params.domain_fit.x;
        let offset = params.domain_fit.y;
        rgb = vec3<f32>(
            affine_mapped(rgb.r, scale, offset),
            affine_mapped(rgb.g, scale, offset),
            affine_mapped(rgb.b, scale, offset),
        );
    }
    return rgb;
}

