// `coollab::mix` for a 2D rotation, an angle in radians: around the circle the shortest way, as
// an angle mixes.

/// The rotation a fraction `t` of the way from `a` to `b`.
fn mix_values(a: T, b: T, t: f32) -> T {
    let turn = 6.2831855;
    let difference = b - a;
    return a + (difference - turn * round(difference / turn)) * t;
}
