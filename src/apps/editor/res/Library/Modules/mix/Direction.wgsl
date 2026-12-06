// `coollab::mix` for a direction, a unit vector: along the arc between the two, at a constant
// speed (a slerp), so every mix is a direction too.

import coollab::angle::slerp_weights;

/// The direction a fraction `t` of the way from `a` to `b`.
fn mix_values(a: T, b: T, t: f32) -> T {
    let angle = acos(clamp(dot(a, b), -1.0, 1.0));
    // Nearly one direction: a straight line, which the slerp's division would blow up.
    if angle < 0.001 {
        return normalize(mix(a, b, t));
    }
    // Opposite directions: no arc is shorter than another, so none is taken.
    if sin(angle) < 0.001 {
        return select(a, b, t >= 0.5);
    }
    let weights = slerp_weights(angle, t);
    return weights.x * a + weights.y * b;
}
