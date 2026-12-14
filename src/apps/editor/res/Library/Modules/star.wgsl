// After Inigo Quilez's "2D distance functions" (https://iquilezles.org/articles/distfunctions2d/).
// Stars and regular polygons.

import coollab::angle::TAU;

/// The distance to a star centred on the origin, its `branches` tips `radius` from its centre, one
/// pointing up. `sides_angle_divisor` turns its sides between two tips, from 2, the sharpest star,
/// to `branches`, a regular polygon.
fn star_distance(p: vec2f, radius: f32, branches: i32, sides_angle_divisor: f32) -> f32 {
    let half_branch = TAU / 2.0 / f32(branches);
    let side_angle = TAU / 2.0 / sides_angle_divisor;
    let tip = vec2f(cos(half_branch), sin(half_branch));
    let side = vec2f(cos(side_angle), sin(side_angle));
    // Folded into half of the branch around the up axis, its tip along x.
    let angle = atan2(p.x, p.y);
    let in_branch = angle - 2.0 * half_branch * floor(angle / (2.0 * half_branch)) - half_branch;
    var q = length(p) * vec2f(cos(in_branch), abs(sin(in_branch)));
    q -= radius * tip;
    q += side * clamp(-dot(q, side), 0.0, radius * tip.y / side.y);
    return length(q) * sign(q.x);
}
