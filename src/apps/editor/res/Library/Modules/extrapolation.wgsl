// Extending a range of positions beyond its ends: what the Bricks offering a choice of it share
// (Keyframes, Color Ramp, Palette). Held at the nearest end, a position is `clamp(x, first, last)`.

/// The position `x` brought between `first` and `last`, the range repeated beyond them.
fn repeated(x: f32, first: f32, last: f32) -> f32 {
    let length = last - first;
    if length <= 0.0 {
        return first;
    }
    return first + length * fract((x - first) / length);
}

/// The position `x` brought between `first` and `last`, the range repeated back and forth beyond
/// them.
fn ping_ponged(x: f32, first: f32, last: f32) -> f32 {
    let length = last - first;
    if length <= 0.0 {
        return first;
    }
    let along = (x - first) / length;
    return first + length * (1.0 - abs(2.0 * fract(along / 2.0) - 1.0));
}
