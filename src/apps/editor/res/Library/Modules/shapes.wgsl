// After Inigo Quilez's "2D distance functions" (https://iquilezles.org/articles/distfunctions2d/).
// The signed distances to the simplest 2D shapes, which the shapes built of them start from.

/// The distance to the segment from `a` to `b`.
fn segment_distance(p: vec2f, a: vec2f, b: vec2f) -> f32 {
    let pa = p - a;
    let ba = b - a;
    // How far along the segment the nearest point is, from 0 at `a` to 1 at `b`.
    let h = clamp(dot(pa, ba) / max(dot(ba, ba), 1e-12), 0.0, 1.0);
    return length(pa - ba * h);
}

/// The signed distance to the box centred on the origin, `half_size` from its centre to its sides.
fn box_distance(p: vec2f, half_size: vec2f) -> f32 {
    let outside = abs(p) - half_size;
    return length(max(outside, vec2f(0.0))) + min(max(outside.x, outside.y), 0.0);
}
