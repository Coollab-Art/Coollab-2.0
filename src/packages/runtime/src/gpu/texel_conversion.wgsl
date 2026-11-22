// `TexelSteps`' flags, applied in the order `converted` lists them: their
// constants (`UNPREMULTIPLY`, ...) are written before this file by
// `texel_conversion_wgsl`, from the Rust that sets them, as are
// `TexelReading`'s (`READ_GREY`, ...), `REFERENCE_WHITE_IN_NITS` and
// `MAX_UNBOUNDED_STRAIGHT_CHANNEL`.
// `TexelConversion::flags` puts the steps done to each texel in the low
// sixteen bits, those done after filtering in the next sixteen. Only the
// value filtered is read (`apply_reading`).

// `TexelConversion::params`: the backdrop a colour is composited over, in
// linear light, and what a filtered texel is read with.
struct TexelParams {
    backdrop: vec4<f32>,
    // `READ_KIND_AFFINE`'s scale and offset.
    kind: vec4<f32>,
    // `FIT_CLAMP`'s bounds, `FIT_WRAP`'s start and period, or `FIT_AFFINE`'s
    // scale and offset.
    fit: vec4<f32>,
    reading: u32,
}

// What a conversion with nothing to composite and nothing to read uses: a
// mip level's.
const NO_TEXEL_PARAMS: TexelParams = TexelParams(vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0), 0u);

fn per_texel(texel: vec4<f32>, conversion: u32, params: TexelParams) -> vec4<f32> {
    return converted(texel, conversion & 65535u, params, false);
}

fn after_filtering(texel: vec4<f32>, conversion: u32, params: TexelParams) -> vec4<f32> {
    return converted(texel, conversion >> 16u, params, true);
}

fn converted(texel_in: vec4<f32>, steps: u32, params: TexelParams, is_after_filtering: bool) -> vec4<f32> {
    var texel = texel_in;
    if ((steps & UNPREMULTIPLY) != 0u) {
        texel = vec4<f32>(texel.rgb / max(texel.a, 1e-6), texel.a);
    }
    if ((steps & UNPREMULTIPLY_RAISING_ALPHA_INTO_RANGE) != 0u) {
        texel = unpremultiplied_raising_alpha(texel, 1.0);
    }
    if ((steps & UNPREMULTIPLY_RAISING_ALPHA_NEAR_ZERO) != 0u) {
        texel = unpremultiplied_raising_alpha(texel, MAX_UNBOUNDED_STRAIGHT_CHANNEL);
    }
    if ((steps & COMPOSITE) != 0u) {
        texel = vec4<f32>(texel.rgb + params.backdrop.rgb * (1.0 - texel.a), texel.a);
    }
    if ((steps & MAKE_OPAQUE) != 0u) {
        texel = vec4<f32>(texel.rgb, 1.0);
    }
    if ((steps & DECODE_SRGB) != 0u) {
        texel = vec4<f32>(srgb_to_linear(texel.r), srgb_to_linear(texel.g), srgb_to_linear(texel.b), texel.a);
    }
    if ((steps & UNMAP_DIRECTION) != 0u) {
        texel = vec4<f32>(texel.xyz * 2.0 - 1.0, texel.w);
    }
    if ((steps & NORMALIZE) != 0u) {
        // A zero vector - a target cleared where nothing was drawn - stays zero.
        texel = vec4<f32>(texel.xyz / max(length(texel.xyz), 1e-20), texel.w);
    }
    if ((steps & FROM_NITS) != 0u) {
        texel = vec4<f32>(texel.rgb / REFERENCE_WHITE_IN_NITS, texel.a);
    }
    if ((steps & TONEMAP) != 0u) {
        texel = vec4<f32>(aces_fitted(texel.rgb), texel.a);
    }
    if (is_after_filtering) {
        texel = vec4<f32>(apply_reading(texel.rgb, params), texel.a);
    }
    if ((steps & TO_NITS) != 0u) {
        texel = vec4<f32>(texel.rgb * REFERENCE_WHITE_IN_NITS, texel.a);
    }
    if ((steps & CLAMP_INTO_RANGE) != 0u) {
        texel = vec4<f32>(clamp(texel.rgb, vec3<f32>(0.0), vec3<f32>(1.0)), texel.a);
    }
    if ((steps & ENCODE_SRGB) != 0u) {
        texel = vec4<f32>(linear_to_srgb(texel.r), linear_to_srgb(texel.g), linear_to_srgb(texel.b), texel.a);
    }
    if ((steps & MAP_DIRECTION) != 0u) {
        texel = vec4<f32>(texel.xyz * 0.5 + 0.5, texel.w);
    }
    if ((steps & PREMULTIPLY) != 0u) {
        texel = vec4<f32>(texel.rgb * texel.a, texel.a);
    }
    return texel;
}

// A premultiplied texel in straight alpha whose channels go up to
// `max_channel`, its alpha raised just enough to keep the light beyond it
// (`Unpremultiply`): the same over black, `rgb` = colour * alpha, where
// dividing by its alpha alone would pass `max_channel`, to be clipped.
fn unpremultiplied_raising_alpha(texel: vec4<f32>, max_channel: f32) -> vec4<f32> {
    let brightest = max(texel.r, max(texel.g, texel.b));
    let alpha = min(1.0, max(texel.a, brightest / max_channel));
    // Nothing emitted where nothing covers.
    if (alpha <= 0.0) {
        return vec4<f32>(0.0);
    }
    return vec4<f32>(texel.rgb / alpha, alpha);
}

// `TexelReading`'s steps, in linear straight light: a kind conversion, then a
// domain fit. A number is the red channel, written to all three.
fn apply_reading(rgb_in: vec3<f32>, params: TexelParams) -> vec3<f32> {
    var rgb = rgb_in;
    let steps = params.reading;
    if ((steps & READ_GREY) != 0u) {
        rgb = vec3<f32>(rgb.r);
    }
    if ((steps & READ_LUMINANCE) != 0u) {
        rgb = vec3<f32>(luminance(rgb));
    }
    if ((steps & READ_AVERAGE) != 0u) {
        rgb = vec3<f32>((rgb.r + rgb.g + rgb.b) / 3.0);
    }
    if ((steps & READ_KIND_AFFINE) != 0u) {
        rgb = rgb * params.kind.x + params.kind.y;
    }
    if ((steps & READ_ROUND) != 0u) {
        rgb = round(rgb);
    }
    if ((steps & READ_FLOOR) != 0u) {
        rgb = floor(rgb);
    }
    if ((steps & READ_CEIL) != 0u) {
        rgb = ceil(rgb);
    }
    if ((steps & FIT_CLAMP) != 0u) {
        rgb = clamp(rgb, vec3<f32>(params.fit.x), vec3<f32>(params.fit.y));
    }
    if ((steps & FIT_WRAP) != 0u) {
        let start = params.fit.x;
        let period = params.fit.y;
        rgb = start + (rgb - start) - period * floor((rgb - start) / period);
    }
    if ((steps & FIT_AFFINE) != 0u) {
        rgb = rgb * params.fit.x + params.fit.y;
    }
    return rgb;
}

// ACES fitted (Stephen Hill's fit of the RRT and ODT), linear light to linear
// light in [0, 1]: the same as `aces_fitted` in `op_convert.rs`.
fn aces_fitted(color: vec3<f32>) -> vec3<f32> {
    // Rows, as the Rust writes them: `transpose` makes them columns.
    let input = transpose(mat3x3<f32>(
        vec3<f32>(0.59719, 0.35458, 0.04823),
        vec3<f32>(0.07600, 0.90834, 0.01566),
        vec3<f32>(0.02840, 0.13383, 0.83777),
    ));
    let output = transpose(mat3x3<f32>(
        vec3<f32>(1.60475, -0.53108, -0.07367),
        vec3<f32>(-0.10208, 1.10813, -0.00605),
        vec3<f32>(-0.00327, -0.07276, 1.07602),
    ));
    let v = input * color;
    let a = v * (v + 0.0245786) - 0.000090537;
    let b = v * (0.983729 * v + 0.432951) + 0.238081;
    return clamp(output * (a / b), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn srgb_to_linear(channel: f32) -> f32 {
    if (channel <= 0.04045) {
        return channel / 12.92;
    }
    return pow((channel + 0.055) / 1.055, 2.4);
}

fn linear_to_srgb(channel: f32) -> f32 {
    if (channel <= 0.0031308) {
        return channel * 12.92;
    }
    return 1.055 * pow(channel, 1.0 / 2.4) - 0.055;
}
