// `coollab::mix` for an angle, in radians: around the circle the shortest way, so 350 and 10
// degrees mix through 0 rather than through 180.

/// The angle a fraction `t` of the way from `a` to `b`.
fn mix_values(a: T, b: T, t: f32) -> T {
    let turn = 6.2831855;
    let difference = b - a;
    return a + (difference - turn * round(difference / turn)) * t;
}
