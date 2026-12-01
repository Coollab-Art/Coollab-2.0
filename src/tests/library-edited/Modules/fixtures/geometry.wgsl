/// A full turn, in radians.
const TAU: f32 = 6.2831855;

/// `p` turned around the origin by `angle` radians, counterclockwise: the same rotation as the
/// first version's, written as a matrix product, so the shaders importing it compile again.
fn rotate(p: vec2f, angle: f32) -> vec2f {
    let c = cos(angle);
    let s = sin(angle);
    return mat2x2f(c, s, -s, c) * p;
}
