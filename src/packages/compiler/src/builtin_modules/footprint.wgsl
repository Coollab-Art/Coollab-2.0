/// The footprint: the size, in the scene frame (`slots`'s `frame.rs`), of the area one evaluation
/// stands for, always greater than 0. It starts as one pixel of the reference frame, 1024 pixels
/// high (`REFERENCE_FRAME_HEIGHT_IN_PIXELS`, which a unit test holds this value to); an entry point
/// replaces it before it calls a ValueFunction. Set by the entry point rather than measured by a
/// derivative, it composes anywhere: in non-uniform control flow, in a compute kernel.
var<private> footprint_of_the_entry: vec2f = vec2f(2.0 / 1024.0);

/// The footprint's widest side: to antialias an edge, pick a level of detail, size a filter.
fn footprint() -> f32 {
    return max(footprint_of_the_entry.x, footprint_of_the_entry.y);
}

/// The footprint's extent along each axis.
fn footprint_per_axis() -> vec2f {
    return footprint_of_the_entry;
}
