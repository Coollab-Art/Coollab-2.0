
/// A fraction `t` of the way from `a` to `b` around a circle of `period`, the short way: 350 and 10
/// degrees mix through 0 rather than through 180.
fn mix_around(a: f32, b: f32, t: f32, period: f32) -> f32 {
    let difference = b - a;
    return a + (difference - period * round(difference / period)) * t;
}

/// The weights of the two ends of an arc spanning `angle`, at a fraction `t` along it at a
/// constant speed (a slerp): `weights.x * a + weights.y * b`. Blows up as `sin(angle)` nears 0.
fn slerp_weights(angle: f32, t: f32) -> vec2f {
    return vec2f(sin((1.0 - t) * angle), sin(t * angle)) / sin(angle);
}
