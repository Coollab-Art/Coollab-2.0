// Evaluating a `KeyframeTable`: what the Bricks reading one (Keyframes, Color Gradient) share. A
// module cannot call the accessors its importer reads its table through (`keys_position(i)`), so
// each Brick finds the keys around a position itself, then calls these on them.

/// How a table extends before its first key and after its last, as its `extrapolation` option
/// says, by the option's number.
const CLAMP: i32 = 0;
const REPEAT: i32 = 1;
const PING_PONG: i32 = 2;

/// How the segment a key starts goes to the next key, as its `interpolation` cell says.
const CONSTANT: f32 = 0.0;
const LINEAR: f32 = 1.0;
const BEZIER: f32 = 2.0;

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
/// exist; solved in closed form, degenerating to the quadratic and the linear case when the
/// leading terms vanish. Where rounding loses every root, the end nearer one.
fn smallest_root_in_unit(a: f32, b: f32, c: f32, d: f32) -> f32 {
    let scale = max(max(abs(a), abs(b)), max(abs(c), abs(d)));
    if scale == 0.0 {
        return 0.0;
    }
    var roots = array<f32, 3>(2.0, 2.0, 2.0);
    if abs(a) < 1e-5 * scale {
        if abs(b) < 1e-5 * scale {
            // Vertical when c is 0 too: the segment's start.
            if abs(c) < 1e-5 * scale {
                return 0.0;
            }
            roots[0] = -d / c;
        } else {
            let discriminant = c * c - 4.0 * b * d;
            // A double root grazing 0 lost to rounding.
            let root = sqrt(max(discriminant, 0.0));
            roots[0] = (-c - root) / (2.0 * b);
            roots[1] = (-c + root) / (2.0 * b);
        }
    } else {
        // u^3 + p u^2 + q u + r, its roots shifted by p / 3 (Cardano's, or the trigonometric
        // form when it has three).
        let p = b / a;
        let q = c / a;
        let r = d / a;
        let shift = p / 3.0;
        let big_q = (3.0 * q - p * p) / 9.0;
        let big_r = (9.0 * p * q - 27.0 * r - 2.0 * p * p * p) / 54.0;
        let discriminant = big_q * big_q * big_q + big_r * big_r;
        if discriminant >= 0.0 {
            let root = sqrt(discriminant);
            let s = cube_root(big_r + root);
            let t = cube_root(big_r - root);
            roots[0] = s + t - shift;
            // The double root when there is one, which the check below drops otherwise.
            roots[1] = -(s + t) / 2.0 - shift;
        } else {
            let theta = acos(clamp(big_r / sqrt(-big_q * big_q * big_q), -1.0, 1.0));
            let m = 2.0 * sqrt(-big_q);
            roots[0] = m * cos(theta / 3.0) - shift;
            roots[1] = m * cos((theta + 6.2831855) / 3.0) - shift;
            roots[2] = m * cos((theta + 12.566371) / 3.0) - shift;
        }
    }
    let tolerance = 1e-4;
    var smallest = 2.0;
    for (var index = 0; index < 3; index++) {
        let root = roots[index];
        let residual = ((a * root + b) * root + c) * root + d;
        if root >= -tolerance && root <= 1.0 + tolerance && abs(residual) <= 1e-3 * scale {
            smallest = min(smallest, root);
        }
    }
    if smallest > 1.0 + tolerance {
        // No root left by rounding: the end whose x is nearer.
        let at_one = a + b + c + d;
        return select(1.0, 0.0, abs(d) <= abs(at_one));
    }
    return clamp(smallest, 0.0, 1.0);
}

fn cube_root(x: f32) -> f32 {
    return sign(x) * pow(abs(x), 1.0 / 3.0);
}
