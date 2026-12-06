// `coollab::mix` for a 3D rotation, a unit quaternion: along the shortest arc between the two, at
// a constant speed (a slerp), as glTF interpolates rotation keys.

import coollab::angle::slerp_weights;

/// The rotation a fraction `t` of the way from `a` to `b`.
fn mix_values(a: T, b: T, t: f32) -> T {
    // `b` and `-b` are one rotation: the one nearer `a` takes the shortest arc.
    var to = b;
    var cosine = dot(a, b);
    if cosine < 0.0 {
        to = -b;
        cosine = -cosine;
    }
    // Nearly one rotation: a straight line, which the slerp's division would blow up.
    if cosine > 0.9995 {
        return normalize(mix(a, to, t));
    }
    let angle = acos(cosine);
    let weights = slerp_weights(angle, t);
    return weights.x * a + weights.y * to;
}
