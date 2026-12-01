/// A full turn, in radians.
const TAU: f32 = 6.2831855;

/// `p` turned around the origin by `angle` radians, counterclockwise.
fn rotate(p: vec2f, angle: f32) -> vec2f {
    let c = cos(angle);
    let s = sin(angle);
    return vec2f(c * p.x - s * p.y, s * p.x + c * p.y);
}
