// Oklab (Bjorn Ottosson's), from and to linear sRGB, for code converting by hand: a Brick reading
// its colours in Oklab declares it (`space: "Oklab"`), and is given them converted. A cube root of
// each sign, so a colour beyond the sRGB gamut, or brighter than white, still has one.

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
