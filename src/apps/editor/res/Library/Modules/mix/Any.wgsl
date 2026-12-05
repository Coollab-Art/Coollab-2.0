// `coollab::mix` for a ValueType with no mix of its own (numbers, positions, vectors): each
// component a straight line from one value to the other.

/// The value a fraction `t` of the way from `a` to `b`.
fn mix_values(a: T, b: T, t: f32) -> T {
    return mix(a, b, t);
}
