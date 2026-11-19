// `ColorSteps`' flags, applied in this order. `ColorConversion::flags` puts
// the steps done to each texel in the low four bits, those done after
// filtering in the next four.
const UNPREMULTIPLY: u32 = 1u;
const DECODE_SRGB: u32 = 2u;
const ENCODE_SRGB: u32 = 4u;
const PREMULTIPLY: u32 = 8u;

fn per_texel(color: vec4<f32>, conversion: u32) -> vec4<f32> {
    return converted(color, conversion & 15u);
}

fn after_filtering(color: vec4<f32>, conversion: u32) -> vec4<f32> {
    return converted(color, (conversion >> 4u) & 15u);
}

fn converted(color_in: vec4<f32>, steps: u32) -> vec4<f32> {
    var color = color_in;
    if ((steps & UNPREMULTIPLY) != 0u) {
        color = vec4<f32>(color.rgb / max(color.a, 1e-6), color.a);
    }
    if ((steps & DECODE_SRGB) != 0u) {
        color = vec4<f32>(srgb_to_linear(color.r), srgb_to_linear(color.g), srgb_to_linear(color.b), color.a);
    }
    if ((steps & ENCODE_SRGB) != 0u) {
        color = vec4<f32>(linear_to_srgb(color.r), linear_to_srgb(color.g), linear_to_srgb(color.b), color.a);
    }
    if ((steps & PREMULTIPLY) != 0u) {
        color = vec4<f32>(color.rgb * color.a, color.a);
    }
    return color;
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
