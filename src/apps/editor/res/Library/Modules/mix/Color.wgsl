// `coollab::mix` for a colour, linear and premultiplied: through Oklab, where a mix halfway looks
// halfway, and toward transparent without a dark fringe.

import coollab::oklab::oklab_mix;

/// The colour a fraction `t` of the way from `a` to `b`.
fn mix_values(a: T, b: T, t: f32) -> T {
    return oklab_mix(a, b, t);
}
