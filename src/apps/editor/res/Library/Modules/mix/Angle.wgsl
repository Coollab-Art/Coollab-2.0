// `coollab::mix` for an angle, in radians: around the circle the shortest way, so 350 and 10
// degrees mix through 0 rather than through 180.

import coollab::angle::mix_angles;

/// The angle a fraction `t` of the way from `a` to `b`.
fn mix_values(a: T, b: T, t: f32) -> T {
    return mix_angles(a, b, t);
}
