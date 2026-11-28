// `TexelSteps`' flags, applied in the order `converted` lists them
// (`TexelStep::IN_ORDER`), each by its function of `encoding_conversion.wgsl`:
// their constants (`UNPREMULTIPLY`, ...) are written before this file by
// `texel_conversion_wgsl`, from the Rust that sets them, as are
// `TexelReading`'s (`READ_GREY`, ...), and `encoding_conversion.wgsl` itself.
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
        texel = texel_unpremultiplied(texel);
    }
    if ((steps & UNPREMULTIPLY_RAISING_ALPHA_INTO_RANGE) != 0u) {
        texel = texel_unpremultiplied_raising_alpha(texel, 1.0);
    }
    if ((steps & UNPREMULTIPLY_RAISING_ALPHA_NEAR_ZERO) != 0u) {
        texel = texel_unpremultiplied_raising_alpha(texel, MAX_UNBOUNDED_STRAIGHT_CHANNEL);
    }
    if ((steps & COMPOSITE) != 0u) {
        texel = texel_composited(texel, params.backdrop.rgb);
    }
    if ((steps & MAKE_OPAQUE) != 0u) {
        texel = texel_made_opaque(texel);
    }
    if ((steps & DECODE_SRGB) != 0u) {
        texel = texel_decoded_from_srgb(texel);
    }
    if ((steps & UNMAP_DIRECTION) != 0u) {
        texel = texel_direction_unmapped(texel);
    }
    if ((steps & NORMALIZE) != 0u) {
        texel = texel_direction_normalized(texel);
    }
    if ((steps & FROM_NITS) != 0u) {
        texel = texel_from_nits(texel);
    }
    if ((steps & TONEMAP) != 0u) {
        texel = texel_tonemapped(texel);
    }
    if (is_after_filtering) {
        texel = vec4<f32>(apply_reading(texel.rgb, params), texel.a);
    }
    if ((steps & TO_NITS) != 0u) {
        texel = texel_to_nits(texel);
    }
    if ((steps & CLAMP_INTO_RANGE) != 0u) {
        texel = texel_clamped_into_range(texel);
    }
    if ((steps & ENCODE_SRGB) != 0u) {
        texel = texel_encoded_to_srgb(texel);
    }
    if ((steps & MAP_DIRECTION) != 0u) {
        texel = texel_direction_mapped(texel);
    }
    if ((steps & PREMULTIPLY) != 0u) {
        texel = texel_premultiplied(texel);
    }
    return texel;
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

