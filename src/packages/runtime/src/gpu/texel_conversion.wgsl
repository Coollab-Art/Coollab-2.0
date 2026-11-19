// `TexelSteps`' flags, applied in the order `converted` lists them. `TexelConversion::flags` puts
// the steps done to each texel in the low sixteen bits, those done after
// filtering in the next sixteen.
const UNPREMULTIPLY: u32 = 1u;
const DECODE_SRGB: u32 = 2u;
const UNMAP_DIRECTION: u32 = 4u;
const NORMALIZE: u32 = 8u;
const ENCODE_SRGB: u32 = 16u;
const MAP_DIRECTION: u32 = 32u;
const PREMULTIPLY: u32 = 64u;
const MAKE_OPAQUE: u32 = 128u;
const COMPOSITE_OVER_BLACK: u32 = 256u;

fn per_texel(texel: vec4<f32>, conversion: u32) -> vec4<f32> {
    return converted(texel, conversion & 65535u);
}

fn after_filtering(texel: vec4<f32>, conversion: u32) -> vec4<f32> {
    return converted(texel, conversion >> 16u);
}

fn converted(texel_in: vec4<f32>, steps: u32) -> vec4<f32> {
    var texel = texel_in;
    if ((steps & UNPREMULTIPLY) != 0u) {
        texel = vec4<f32>(texel.rgb / max(texel.a, 1e-6), texel.a);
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
    if ((steps & ENCODE_SRGB) != 0u) {
        texel = vec4<f32>(linear_to_srgb(texel.r), linear_to_srgb(texel.g), linear_to_srgb(texel.b), texel.a);
    }
    if ((steps & MAP_DIRECTION) != 0u) {
        texel = vec4<f32>(texel.xyz * 0.5 + 0.5, texel.w);
    }
    if ((steps & PREMULTIPLY) != 0u) {
        texel = vec4<f32>(texel.rgb * texel.a, texel.a);
    }
    if ((steps & COMPOSITE_OVER_BLACK) != 0u) {
        texel = vec4<f32>(texel.rgb * texel.a, 1.0);
    }
    return texel;
}

fn srgb_to_linear(c: f32) -> f32 {
    if (c <= 0.04045) {
        return c / 12.92;
    }
    return pow((c + 0.055) / 1.055, 2.4);
}

fn linear_to_srgb(c: f32) -> f32 {
    if (c <= 0.0031308) {
        return c * 12.92;
    }
    return 1.055 * pow(c, 1.0 / 2.4) - 0.055;
}
