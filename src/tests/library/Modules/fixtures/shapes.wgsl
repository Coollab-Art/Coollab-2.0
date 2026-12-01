import fixtures::geometry::{rotate, TAU};

/// The signed distance from `p` to a square centred on the origin, `half_side` from its centre to
/// each side, turned by `turns` of a full turn.
fn square(p: vec2f, half_side: f32, turns: f32) -> f32 {
    let q = abs(rotate(p, -TAU * turns)) - vec2f(half_side);
    return length(max(q, vec2f(0.0))) + min(max(q.x, q.y), 0.0);
}
