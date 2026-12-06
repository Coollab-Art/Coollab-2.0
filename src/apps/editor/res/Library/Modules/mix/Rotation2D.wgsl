// `coollab::mix` for a 2D rotation, an angle in radians: around the circle the shortest way, as
// an angle mixes.

import coollab::angle::mix_angles;

/// The rotation a fraction `t` of the way from `a` to `b`.
fn mix_values(a: T, b: T, t: f32) -> T {
    return mix_angles(a, b, t);
}
