// One number converted as a wire's value conversion says (`slots::ResolvedValueConversion`): a
// ValueFunction's conversion applies them to what it computes, an image's included, read as a
// function. `luminance` is written beside them, from the Rust holding its weights
// (`luminance_wgsl`).

fn affine_mapped(value: f32, scale: f32, offset: f32) -> f32 {
    return value * scale + offset;
}

// Into `start + [0, period)`, as `rem_euclid` does (`ResolvedDomainFit::fitted`).
fn wrapped_into(value: f32, start: f32, period: f32) -> f32 {
    return start + (value - start) - period * floor((value - start) / period);
}

fn average_of(rgb: vec3<f32>) -> f32 {
    return (rgb.r + rgb.g + rgb.b) / 3.0;
}
