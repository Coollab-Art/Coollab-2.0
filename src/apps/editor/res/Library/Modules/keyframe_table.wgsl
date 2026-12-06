// Evaluating a `KeyframeTable`: what the Bricks reading one (Keyframes, Color Gradient) share. A
// module cannot call the accessors its importer reads its table through (`keys_position(i)`), so
// each Brick finds the keys around a position (`keys_segment(x)`), then calls these on them; it
// compares a key's `interpolation` with the constants generated beside its accessors
// (`keys_LINEAR`).

/// How a table extends before its first key and after its last, as a Keyframes' `extrapolation`
/// option says, by the option's number (a test keeps them in step with its options).
const CLAMP: i32 = 0;
const REPEAT: i32 = 1;
const PING_PONG: i32 = 2;

/// The position `x` brought between `first` and `last`, a table's first and last keys, as
/// `extrapolation` extends the table beyond them: held at the nearest key, repeated, or repeated
/// back and forth.
fn keyframe_extrapolated(x: f32, first: f32, last: f32, extrapolation: i32) -> f32 {
    let length = last - first;
    if length <= 0.0 {
        return first;
    }
    if extrapolation == REPEAT {
        return first + length * fract((x - first) / length);
    }
    if extrapolation == PING_PONG {
        let along = (x - first) / length;
        return first + length * (1.0 - abs(2.0 * fract(along / 2.0) - 1.0));
    }
    return clamp(x, first, last);
}

/// How far `x` is from the position `start` to the position `end`, from 0 to 1: 0 when they are
/// one.
fn keyframe_fraction(x: f32, start: f32, end: f32) -> f32 {
    if end <= start {
        return 0.0;
    }
    return clamp((x - start) / (end - start), 0.0, 1.0);
}

/// The value at the position `x` of a Bezier segment from the key `start` (its position, its
/// value) leaving along `out_handle` to the key `end` arriving along `in_handle`, each handle an
/// offset from its key in (position, value). The curve crosses `x` at its first point along it
/// (the smallest root in [0, 1]): a segment whose handles cross folds back over itself, and jumps
/// where it folds rather than taking any one of its values there.
fn keyframe_bezier(x: f32, start: vec2<f32>, out_handle: vec2<f32>, in_handle: vec2<f32>, end: vec2<f32>) -> f32 {
    let p1 = start + out_handle;
    let p2 = end + in_handle;
    // x(u) = a u^3 + b u^2 + c u + start.x
    let a = -start.x + 3.0 * p1.x - 3.0 * p2.x + end.x;
    let b = 3.0 * start.x - 6.0 * p1.x + 3.0 * p2.x;
    let c = 3.0 * (p1.x - start.x);
    let u = smallest_root_in_unit(a, b, c, start.x - x);
    let v = 1.0 - u;
    return v * v * v * start.y + 3.0 * v * v * u * p1.y + 3.0 * v * u * u * p2.y + u * u * u * end.y;
}

/// The smallest root in [0, 1] of `a u^3 + b u^2 + c u + d`, which the segment's ends make
/// exist: the cubic is cut where it turns (the roots of its derivative), each piece monotonic, and
/// the first piece changing sign is bisected. Bisection keeps f32 precision where a closed form
/// loses it: a cubic term near 0 but not 0 makes Cardano's divide by it. Where rounding loses
/// every sign change (a double root grazing 0), the cut nearest a root.
fn smallest_root_in_unit(a: f32, b: f32, c: f32, d: f32) -> f32 {
    // Where the derivative, 3a u^2 + 2b u + c, is 0, in the form that keeps its precision when its
    // leading term vanishes; 2 for a root it lacks.
    var turns = array<f32, 2>(2.0, 2.0);
    let discriminant = 4.0 * b * b - 12.0 * a * c;
    if discriminant >= 0.0 {
        let half = -0.5 * (2.0 * b + select(-1.0, 1.0, b >= 0.0) * sqrt(discriminant));
        if half != 0.0 {
            turns[0] = c / half;
            if a != 0.0 {
                turns[1] = half / (3.0 * a);
            }
        }
    }
    var cuts = array<f32, 4>(0.0, min(turns[0], turns[1]), max(turns[0], turns[1]), 1.0);
    var nearest = 0.0;
    var nearest_residual = abs(d);
    var low = 0.0;
    for (var index = 1; index < 4; index++) {
        let high = cuts[index];
        if high <= low || high > 1.0 {
            continue;
        }
        let at_low = cubic(a, b, c, d, low);
        let at_high = cubic(a, b, c, d, high);
        if abs(at_high) < nearest_residual {
            nearest = high;
            nearest_residual = abs(at_high);
        }
        if at_low == 0.0 {
            return low;
        }
        if (at_low < 0.0) != (at_high < 0.0) {
            var below = low;
            var above = high;
            for (var iteration = 0; iteration < 24; iteration++) {
                let middle = 0.5 * (below + above);
                if (cubic(a, b, c, d, middle) < 0.0) == (at_low < 0.0) {
                    below = middle;
                } else {
                    above = middle;
                }
            }
            return 0.5 * (below + above);
        }
        low = high;
    }
    return nearest;
}

fn cubic(a: f32, b: f32, c: f32, d: f32, u: f32) -> f32 {
    return ((a * u + b) * u + c) * u + d;
}
