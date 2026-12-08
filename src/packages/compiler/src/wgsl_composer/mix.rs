//! `coollab::mix`, the module the composer writes for the encoding the importing code computes its
//! value in (`GenericBindings::computes`), as `coollab::dimension` is read per dimension: its
//! `mix_values(a, b, t)` mixes two values of that encoding, a fraction `t` of the way from `a` to
//! `b`. A value described axis by axis (`Encoding::axes`) is mixed premultiplied - each linear axis
//! along a straight line, each periodic one the short way round, one undefined on one side (OkLCh's
//! hue at zero chroma) taking the other side's value; a direction and a 3D rotation along their
//! arc.

use super::imports::ModulePath;
use crate::uniform_field::wgsl_type_of;
use slots::{AlphaEncoding, AxisKind, Encoding};
use utils::{Result, user_error};

/// The path code imports `mix_values` from.
const MIX_MODULE: &str = "coollab::mix";

/// Whether `path` names the module the composer writes ([`mix_module_wgsl`]).
pub(super) fn is_mix_module(path: &ModulePath) -> bool {
    path.to_string() == MIX_MODULE
}

/// Below it, an axis that makes another undefined is about 0 (`slots::Axis::undefined_when`): a
/// chroma this small has no hue a mix should turn through.
const UNDEFINED_BELOW: f32 = 1e-4;

/// The WGSL of `coollab::mix` for code computing values of `encoding`; `None` for code computing
/// none, which a user error refuses to import it.
pub(super) fn mix_module_wgsl(encoding: Option<&Encoding>) -> Result<String> {
    let Some(encoding) = encoding else {
        return Err(
            user_error!("`{MIX_MODULE}` is imported by code computing no value")
                .fix("import it from code computing the values it mixes"),
        );
    };
    let wgsl_type = wgsl_type_of(encoding)?;
    let body = match encoding {
        Encoding::Direction2D | Encoding::Direction3D { .. } => DIRECTION_BODY.to_owned(),
        Encoding::Rotation3D => ROTATION_3D_BODY.to_owned(),
        // TODO(Color) a body reading its axes from a descriptor, for a slot whose encoding is
        // known only at runtime (`space: {input: "space"}`).
        encoding => axis_by_axis_body(encoding)?,
    };
    Ok(format!(
        "/// The value a fraction `t` of the way from `a` to `b`.
fn mix_values(a: {wgsl_type}, b: {wgsl_type}, t: f32) -> {wgsl_type} {{
{body}}}
{HELPERS}"
    ))
}

/// The body mixing two values of `encoding` axis by axis: premultiplied first where it holds a
/// straight alpha, its result unpremultiplied.
fn axis_by_axis_body(encoding: &Encoding) -> Result<String> {
    let axes = encoding.axes().ok_or_else(|| {
        user_error!("`{MIX_MODULE}` mixes no {}", encoding.value_type().label())
            .fix("import it from code computing values two of which mix")
    })?;
    let alpha = encoding.alpha().filter(|alpha| alpha.has_alpha());
    // A single value has no component to index.
    let component = |value: &str, index: usize| match axes.len() + usize::from(alpha.is_some()) {
        1 => value.to_owned(),
        _ => format!("{value}[{index}]"),
    };
    let linear: Vec<usize> = (axes.iter().enumerate())
        .filter(|(_, axis)| axis.kind == AxisKind::Linear)
        .map(|(index, _)| index)
        .collect();
    let mut body = String::new();
    let straight = alpha == Some(AlphaEncoding::Straight);
    if straight {
        for side in ["a", "b"] {
            body += &format!("    var {side}_premultiplied = {side};\n");
            for &index in &linear {
                let axis = component(&format!("{side}_premultiplied"), index);
                body += &format!("    {axis} *= {side}.a;\n");
            }
        }
    } else {
        body += "    let a_premultiplied = a;\n    let b_premultiplied = b;\n";
    }
    body += "    var mixed = mix(a_premultiplied, b_premultiplied, t);\n";
    for (index, axis) in axes.iter().enumerate() {
        let AxisKind::Periodic { period } = axis.kind else {
            continue;
        };
        let from = component("a_premultiplied", index);
        let to = component("b_premultiplied", index);
        let around = format!("mix_around({from}, {to}, t, {period:?})");
        let mixed = component("mixed", index);
        body += &match axis.undefined_when {
            Some(defining) => {
                let defined = |side: &str| {
                    format!("abs({}) > {UNDEFINED_BELOW:?}", component(side, defining))
                };
                // Defined on one side only, the other side's value; on neither, `a`'s.
                let (a_defined, b_defined) =
                    (defined("a_premultiplied"), defined("b_premultiplied"));
                format!(
                    "    {mixed} = select(select({from}, {to}, {b_defined}), select({from}, {around}, {b_defined}), {a_defined});\n",
                )
            }
            None => format!("    {mixed} = {around};\n"),
        };
    }
    if straight {
        body += "    if mixed.a > 0.0 {\n";
        for &index in &linear {
            let axis = component("mixed", index);
            body += &format!("        {axis} /= mixed.a;\n");
        }
        body += "    }\n";
    }
    body += "    return mixed;\n";
    Ok(body)
}

/// Along the arc between the two, at a constant speed (a slerp), so every mix is a direction.
const DIRECTION_BODY: &str = r"    let angle = acos(clamp(dot(a, b), -1.0, 1.0));
    // Nearly one direction: a straight line, which the slerp's division would blow up.
    if angle < 0.001 {
        return normalize(mix(a, b, t));
    }
    // Opposite directions: no arc is shorter than another, so none is taken.
    if sin(angle) < 0.001 {
        return select(a, b, t >= 0.5);
    }
    let weights = slerp_weights(angle, t);
    return weights.x * a + weights.y * b;
";

/// A unit quaternion: along the shortest arc between the two, at a constant speed (a slerp), as
/// glTF interpolates rotation keys.
const ROTATION_3D_BODY: &str = r"    // `b` and `-b` are one rotation: the one nearer `a` takes the shortest arc.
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
";

const HELPERS: &str = r"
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
";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_utils::run_on_the_gpu;
    use slots::{AngleUnit, ColorSpace};

    /// What `mix_values` of the module for `encoding` gives for each of `mixes`, each a WGSL
    /// expression of `a` and `b` and a `t`, read as `component_count` floats.
    fn mixed(
        encoding: Encoding,
        mixes: &[(&str, &str, f32)],
        component_count: usize,
    ) -> Vec<Vec<f32>> {
        let module = mix_module_wgsl(Some(&encoding)).unwrap();
        let mut body = String::new();
        for (index, (a, b, t)) in mixes.iter().enumerate() {
            body += &format!("    let mixed_{index} = mix_values({a}, {b}, {t:?});\n");
            for component in 0..component_count {
                let read = match component_count {
                    1 => format!("mixed_{index}"),
                    _ => format!("mixed_{index}[{component}]"),
                };
                let offset = index * component_count + component;
                body += &format!("    results[{offset}] = bitcast<u32>({read});\n");
            }
        }
        let words = run_on_the_gpu(&module, &[], &body, mixes.len() * component_count);
        (words.chunks(component_count))
            .map(|chunk| chunk.iter().map(|word| f32::from_bits(*word)).collect())
            .collect()
    }

    #[test]
    fn an_angle_mixes_the_short_way_round() {
        let degrees = Encoding::Angle {
            unit: AngleUnit::Degrees,
        };
        let [through_zero, straight] =
            &mixed(degrees, &[("350.0", "10.0", 0.5), ("10.0", "30.0", 0.5)], 1)[..]
        else {
            panic!("two mixes");
        };
        let through_zero = through_zero[0].rem_euclid(360.);
        assert!(
            through_zero < 1e-3 || through_zero > 360. - 1e-3,
            "{through_zero}"
        );
        assert!((straight[0] - 20.).abs() < 1e-4);
    }

    /// White has no hue: mixed toward blue, it takes blue's, rather than turning through others.
    #[test]
    fn white_to_blue_in_oklch_keeps_blue_s_hue() {
        let oklch = Encoding::color(ColorSpace::OkLCh, AlphaEncoding::Premultiplied);
        let blue_hue = 264.;
        let blue = format!("vec4f(0.45, 0.31, {blue_hue:?}, 1.0)");
        let white = "vec4f(1.0, 0.0, 0.0, 1.0)";
        for t in [0.25, 0.5, 0.75] {
            let hue = mixed(oklch, &[(white, &blue, t)], 4)[0][2];
            assert!((hue - blue_hue).abs() < 1e-3, "at {t}: {hue}");
        }
    }

    /// Premultiplied, a colour fading toward transparent keeps its colour, rather than darkening
    /// through the transparent one's black.
    #[test]
    fn a_colour_toward_transparent_has_no_dark_fringe() {
        for alpha in [AlphaEncoding::Premultiplied, AlphaEncoding::Straight] {
            let linear = Encoding::color(
                ColorSpace::LinearSrgb {
                    range: slots::ColorRange::Overshoot,
                },
                alpha,
            );
            let red = "vec4f(1.0, 0.0, 0.0, 1.0)";
            let transparent = "vec4f(0.0, 0.0, 0.0, 0.0)";
            let halfway = &mixed(linear, &[(red, transparent, 0.5)], 4)[0];
            let unpremultiplied_red = match alpha {
                AlphaEncoding::Premultiplied => halfway[0] / halfway[3],
                AlphaEncoding::Straight | AlphaEncoding::Opaque => halfway[0],
            };
            assert!((halfway[3] - 0.5).abs() < 1e-5);
            assert!(
                (unpremultiplied_red - 1.).abs() < 1e-5,
                "{alpha:?}: {halfway:?}"
            );
        }
    }

    #[test]
    fn a_text_does_not_mix() {
        assert!(mix_module_wgsl(Some(&Encoding::Text)).is_err());
        assert!(mix_module_wgsl(None).is_err());
    }
}
