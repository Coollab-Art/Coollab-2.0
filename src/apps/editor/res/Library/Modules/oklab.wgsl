// Oklab (Bjorn Ottosson's), from and to linear sRGB: a space where a colour halfway between two
// looks halfway, which mixes colours without the dull, darker middle a mix of linear light gives.
// A cube root of each sign, so a colour beyond the sRGB gamut, or brighter than white, still has
// one.

/// The linear sRGB colour `rgb` in Oklab: its lightness, then its a and b axes.
fn oklab_from_linear_srgb(rgb: vec3<f32>) -> vec3<f32> {
    let lms = vec3<f32>(
        dot(rgb, vec3<f32>(0.4122214708, 0.5363325363, 0.0514459929)),
        dot(rgb, vec3<f32>(0.2119034982, 0.6806995451, 0.1073969566)),
        dot(rgb, vec3<f32>(0.0883024619, 0.2817188376, 0.6299787005)),
    );
    let root = sign(lms) * pow(abs(lms), vec3<f32>(1.0 / 3.0));
    return vec3<f32>(
        dot(root, vec3<f32>(0.2104542553, 0.7936177850, -0.0040720468)),
        dot(root, vec3<f32>(1.9779984951, -2.4285922050, 0.4505937099)),
        dot(root, vec3<f32>(0.0259040371, 0.7827717662, -0.8086757660)),
    );
}

/// The Oklab colour `lab` in linear sRGB.
fn linear_srgb_from_oklab(lab: vec3<f32>) -> vec3<f32> {
    let root = vec3<f32>(
        dot(lab, vec3<f32>(1.0, 0.3963377774, 0.2158037573)),
        dot(lab, vec3<f32>(1.0, -0.1055613458, -0.0638541728)),
        dot(lab, vec3<f32>(1.0, -0.0894841775, -1.2914855480)),
    );
    let lms = root * root * root;
    return vec3<f32>(
        dot(lms, vec3<f32>(4.0767416621, -3.3077115913, 0.2309699292)),
        dot(lms, vec3<f32>(-1.2684380046, 2.6097574011, -0.3413193965)),
        dot(lms, vec3<f32>(-0.0041960863, -0.7034186147, 1.7076147010)),
    );
}

/// The colour a fraction `t` of the way from `a` to `b`, both linear and premultiplied, mixed in
/// Oklab: each colour weighted by its alpha, so one fading toward transparent keeps its hue rather
/// than darkening on the way (no dark fringe).
fn oklab_mix(a: vec4<f32>, b: vec4<f32>, t: f32) -> vec4<f32> {
    let alpha = mix(a.a, b.a, t);
    if alpha <= 0.0 {
        return vec4<f32>(0.0);
    }
    let lab = mix(oklab_of(a) * a.a, oklab_of(b) * b.a, t) / alpha;
    return vec4<f32>(linear_srgb_from_oklab(lab) * alpha, alpha);
}

/// The premultiplied colour `color` in Oklab; black where it is transparent.
fn oklab_of(color: vec4<f32>) -> vec3<f32> {
    if color.a <= 0.0 {
        return vec3<f32>(0.0);
    }
    return oklab_from_linear_srgb(color.rgb / color.a);
}
