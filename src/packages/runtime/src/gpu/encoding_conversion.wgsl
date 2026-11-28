// A value's steps between two encodings of its kind, one function each: what
// `texel_conversion.wgsl`'s `converted` applies to an image's texels by its
// flags, and what `TexelConversion::wgsl_applied_to` calls on a value whose
// conversion is known when its shader is written (a particle's attribute).
// `REFERENCE_WHITE_IN_NITS` and `MAX_UNBOUNDED_STRAIGHT_CHANNEL` are written
// before this file by `encoding_conversion_wgsl`, from the Rust that names
// them.

fn texel_unpremultiplied(texel: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(texel.rgb / max(texel.a, 1e-6), texel.a);
}

// A premultiplied texel in straight alpha whose channels go up to
// `max_channel`, its alpha raised just enough to keep the light beyond it
// (`Unpremultiply`): the same over black, `rgb` = colour * alpha, where
// dividing by its alpha alone would pass `max_channel`, to be clipped.
fn texel_unpremultiplied_raising_alpha(texel: vec4<f32>, max_channel: f32) -> vec4<f32> {
    let brightest = max(texel.r, max(texel.g, texel.b));
    let alpha = min(1.0, max(texel.a, brightest / max_channel));
    // Nothing emitted where nothing covers.
    if (alpha <= 0.0) {
        return vec4<f32>(0.0);
    }
    return vec4<f32>(texel.rgb / alpha, alpha);
}

// A texel in linear premultiplied light over `backdrop`, in linear light.
fn texel_composited(texel: vec4<f32>, backdrop: vec3<f32>) -> vec4<f32> {
    return vec4<f32>(texel.rgb + backdrop * (1.0 - texel.a), texel.a);
}

fn texel_made_opaque(texel: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(texel.rgb, 1.0);
}

fn texel_decoded_from_srgb(texel: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(srgb_to_linear(texel.r), srgb_to_linear(texel.g), srgb_to_linear(texel.b), texel.a);
}

fn texel_direction_unmapped(texel: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(texel.xyz * 2.0 - 1.0, texel.w);
}

fn texel_direction_normalized(texel: vec4<f32>) -> vec4<f32> {
    // A zero vector - a target cleared where nothing was drawn - stays zero.
    return vec4<f32>(texel.xyz / max(length(texel.xyz), 1e-20), texel.w);
}

fn texel_from_nits(texel: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(texel.rgb / REFERENCE_WHITE_IN_NITS, texel.a);
}

fn texel_tonemapped(texel: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(aces_fitted(texel.rgb), texel.a);
}

fn texel_to_nits(texel: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(texel.rgb * REFERENCE_WHITE_IN_NITS, texel.a);
}

fn texel_clamped_into_range(texel: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(clamp(texel.rgb, vec3<f32>(0.0), vec3<f32>(1.0)), texel.a);
}

fn texel_encoded_to_srgb(texel: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(linear_to_srgb(texel.r), linear_to_srgb(texel.g), linear_to_srgb(texel.b), texel.a);
}

fn texel_direction_mapped(texel: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(texel.xyz * 0.5 + 0.5, texel.w);
}

fn texel_premultiplied(texel: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(texel.rgb * texel.a, texel.a);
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

// `ColorSpace::channel_to_linear`'s.
fn srgb_to_linear(channel: f32) -> f32 {
    if (channel <= 0.04045) {
        return channel / 12.92;
    }
    return pow((channel + 0.055) / 1.055, 2.4);
}

// `ColorSpace::channel_from_linear`'s.
fn linear_to_srgb(channel: f32) -> f32 {
    if (channel <= 0.0031308) {
        return channel * 12.92;
    }
    return 1.055 * pow(channel, 1.0 / 2.4) - 0.055;
}
