// After Mercury's "hg_sdf" (https://mercury.sexy/hg_sdf/).
// The edges a union of two shapes can give the corner where they meet, of size `size`, on the
// distances `a` and `b` to them: hg_sdf's combination operators. An intersection is the union of
// the shapes' outsides turned inside out, `-union(-a, -b)`, and a difference `-union(-a, b)`: the
// edge then cuts the corner instead of filling it.

const SQRT_2: f32 = 1.4142135;
const SQRT_HALF: f32 = 0.70710677;

/// A quarter circle.
fn union_smooth(a: f32, b: f32, size: f32) -> f32 {
    let inner = max(vec2f(size - a, size - b), vec2f(0.0));
    return max(size, min(a, b)) - length(inner);
}

/// A 45 degree chamfer.
fn union_slope(a: f32, b: f32, size: f32) -> f32 {
    return min(min(a, b), (a - size + b) * SQRT_HALF);
}

/// `count` round beads along a 45 degree chamfer.
fn union_beads(a: f32, b: f32, size: f32, count: i32) -> f32 {
    if size <= 0.0 || a >= size || b >= size {
        return min(a, b);
    }
    let columns = max(count, 1);
    let radius = size * SQRT_2 / (f32(columns) * 2.0 + SQRT_2);
    // Turned 45 degrees and moved onto the chamfer's diagonal, along which the beads repeat.
    var p = vec2f(a + b, b - a) * SQRT_HALF;
    p.x += radius * SQRT_2 - SQRT_HALF * size;
    if (columns + 1) % 2 == 1 {
        p.y += radius;
    }
    p.y = floor_mod(p.y + radius, 2.0 * radius) - radius;
    return min(min(min(length(p) - radius, p.x), a), b);
}

/// `count` steps of a staircase, after paniq's version.
fn union_stairs(a: f32, b: f32, size: f32, count: i32) -> f32 {
    if size <= 0.0 {
        return min(a, b);
    }
    let step = size / f32(max(count, 1) + 1);
    let u = b - size;
    return min(min(a, b), 0.5 * (u + a + abs(floor_mod(u - a + step, 2.0 * step) - step)));
}

/// GLSL's `mod`, which rounds down where WGSL's `%` truncates.
fn floor_mod(x: f32, period: f32) -> f32 {
    return x - period * floor(x / period);
}
