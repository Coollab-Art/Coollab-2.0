// One number converted as a wire's value conversion says (`slots::ResolvedValueConversion`): a
// ValueFunction's conversion applies them to what it computes, an image's conversion to each
// channel (`texel_conversion.wgsl`), through the `_rgb` twins - WGSL has no overloads.
// `luminance` is written beside them, from the Rust holding its weights (`luminance_wgsl`).

fn affine_mapped(value: f32, scale: f32, offset: f32) -> f32 {
    return value * scale + offset;
}

fn affine_mapped_rgb(rgb: vec3<f32>, scale: f32, offset: f32) -> vec3<f32> {
    return rgb * scale + offset;
}

// Into `start + [0, period)`, as `rem_euclid` does (`ResolvedDomainFit::fitted`).
fn wrapped_into(value: f32, start: f32, period: f32) -> f32 {
    return start + (value - start) - period * floor((value - start) / period);
}

fn wrapped_rgb_into(rgb: vec3<f32>, start: f32, period: f32) -> vec3<f32> {
    return start + (rgb - start) - period * floor((rgb - start) / period);
}

fn average_of(rgb: vec3<f32>) -> f32 {
    return (rgb.r + rgb.g + rgb.b) / 3.0;
}
