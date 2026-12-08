//! `coollab::mix`, the module the composer writes for the encoding the importing code computes its
//! value in (`GenericBindings::computes`): its `mix_values(a, b, t)` mixes two values of that
//! encoding, a fraction `t` of the way from `a` to `b`. See `335-Colour Spaces.md`.

use super::imports::ModulePath;
use crate::uniform_field::wgsl_type_of_code;
use slots::{AlphaEncoding, AxisKind, CodeEncoding, Encoding};
use utils::{Result, user_error};

/// The path code imports `mix_values` from.
const MIX_MODULE: &str = "coollab::mix";

/// The function `coollab::mix` calls for the space it mixes colours in where known only at runtime,
/// bound to the importer's input naming it (`GenericBindings::computes_in_space_of`).
pub(super) const MIX_SPACE_FUNCTION: &str = "mix_space";

/// Whether `path` names the module the composer writes ([`mix_module_wgsl`]).
pub(super) fn is_mix_module(path: &ModulePath) -> bool {
    path.to_string() == MIX_MODULE
}

/// Below it, an axis that makes another undefined is about 0 (`slots::Axis::undefined_when`): a
/// chroma this small has no hue a mix should turn through.
const UNDEFINED_BELOW: f32 = 1e-4;

/// The WGSL of `coollab::mix` for code computing values of `encoding`; `None` for code computing
/// none, which a user error refuses to import it.
pub(super) fn mix_module_wgsl(encoding: Option<&CodeEncoding>) -> Result<String> {
    let Some(encoding) = encoding else {
        return Err(
            user_error!("`{MIX_MODULE}` is imported by code computing no value")
                .fix("import it from code computing the values it mixes"),
        );
    };
    let wgsl_type = wgsl_type_of_code(encoding)?;
    let MixValues { body, called } = match encoding {
        CodeEncoding::Fixed(encoding) => MixValues {
            body: fixed_body(encoding)?,
            called: String::new(),
        },
        CodeEncoding::ColorSpaceAtRuntime { .. } => mix_in_a_runtime_space(encoding, wgsl_type)?,
    };
    Ok(format!(
        "/// The value a fraction `t` of the way from `a` to `b`.
fn mix_values(a: {wgsl_type}, b: {wgsl_type}, t: f32) -> {wgsl_type} {{
{body}}}
{called}{HELPERS}"
    ))
}

/// The body of `mix_values`, and the functions it calls.
struct MixValues {
    body: String,
    called: String,
}

/// The body mixing two values of `encoding`: a direction and a 3D rotation along their arc,
/// anything else axis by axis ([`axis_by_axis_body`]).
fn fixed_body(encoding: &Encoding) -> Result<String> {
    Ok(match encoding {
        Encoding::Direction2D | Encoding::Direction3D { .. } => DIRECTION_BODY.to_owned(),
        Encoding::Rotation3D => ROTATION_3D_BODY.to_owned(),
        encoding => axis_by_axis_body(encoding)?,
    })
}

/// `mix_values` for two colours of `encoding`, in a space known only at runtime: mixing them in
/// the one [`MIX_SPACE_FUNCTION`] names, as the module for that space does, by calling the
/// function mixing in each space it may be in.
fn mix_in_a_runtime_space(encoding: &CodeEncoding, wgsl_type: &str) -> Result<MixValues> {
    let possible = encoding.possible_encodings();
    let mut called = String::new();
    let mut cases = String::new();
    for (index, in_space) in possible.iter().enumerate() {
        let body = axis_by_axis_body(in_space)?;
        called += &format!(
            r"fn mix_in_space_{index}(a: {wgsl_type}, b: {wgsl_type}, t: f32) -> {wgsl_type} {{
{body}}}
"
        );
        // The options are generated, so no number is past the last: the `default` WGSL requires
        // shares the last's case.
        let selector = if index + 1 == possible.len() {
            format!("{index}u, default")
        } else {
            format!("{index}u")
        };
        cases += &format!(
            r"        case {selector}: {{
            return mix_in_space_{index}(a, b, t);
        }}
"
        );
    }
    let body = format!(
        r"    switch u32({MIX_SPACE_FUNCTION}()) {{
{cases}    }}
"
    );
    Ok(MixValues { body, called })
}

/// The body mixing two values of `encoding` axis by axis (`Encoding::axes`): each linear axis
/// along a straight line, each periodic one the short way round, one undefined on one side (OkLCh's
/// hue at zero chroma) taking the other side's value - premultiplied first where it holds a
/// straight alpha, its result unpremultiplied.
fn axis_by_axis_body(encoding: &Encoding) -> Result<String> {
    // TODO(Color) a slot of a periodic `Domain` (a phase) mixes the short way round, as the
    // domain promises: the mix is composed per encoding, never per slot, so its call would name
    // the slot whose domain makes its one axis periodic.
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
        body += r"    let a_premultiplied = a;
    let b_premultiplied = b;
";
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
                    r"    if {a_defined} {{
        if {b_defined} {{
            {mixed} = {around};
        }} else {{
            {mixed} = {from};
        }}
    }} else if {b_defined} {{
        {mixed} = {to};
    }} else {{
        {mixed} = {from};
    }}
"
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
    use slots::{AngleUnit, ColorRange, ColorSpace};

    /// What `mix_values` of the module for `encoding` gives for each of `mixes`, each a WGSL
    /// expression of `a` and `b` and a `t`, read as `component_count` floats.
    fn mixed(
        encoding: Encoding,
        mixes: &[(&str, &str, f32)],
        component_count: usize,
    ) -> Vec<Vec<f32>> {
        let module = mix_module_wgsl(Some(&encoding.into())).unwrap();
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
                    range: ColorRange::Overshoot,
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

    /// Mixing in a space known only at runtime mixes as the module written for that space, for
    /// each space it may be in: OkLCh's hue the short way, an undefined hue taking the other's.
    #[test]
    fn a_runtime_space_mixes_as_the_module_for_that_space() {
        let read = CodeEncoding::ColorSpaceAtRuntime {
            alpha: AlphaEncoding::Premultiplied,
        };
        let mixes = [
            (
                "vec4f(0.2, 0.1, 350.0, 1.0)",
                "vec4f(0.8, 0.3, 10.0, 0.5)",
                0.25,
            ),
            (
                "vec4f(1.0, 0.0, 0.0, 1.0)",
                "vec4f(0.45, 0.31, 264.0, 1.0)",
                0.5,
            ),
        ];
        let module = mix_module_wgsl(Some(&read)).unwrap();
        let declarations = format!(
            r"var<private> chosen_space: i32;
fn {MIX_SPACE_FUNCTION}() -> i32 {{ return chosen_space; }}
{module}"
        );
        let possible = read.possible_encodings();
        let mut body = String::new();
        for space in 0..possible.len() {
            body += &format!("    chosen_space = {space};\n");
            for (index, (a, b, t)) in mixes.iter().enumerate() {
                for component in 0..4 {
                    let offset = (space * mixes.len() + index) * 4 + component;
                    body += &format!(
                        "    results[{offset}] = bitcast<u32>(mix_values({a}, {b}, {t:?})[{component}]);\n"
                    );
                }
            }
        }
        let words = run_on_the_gpu(&declarations, &[], &body, possible.len() * mixes.len() * 4);
        let at_runtime: Vec<f32> = words.iter().map(|word| f32::from_bits(*word)).collect();
        for (space, encoding) in possible.iter().enumerate() {
            let written_for_it = mixed(*encoding, &mixes, 4);
            for (index, expected) in written_for_it.iter().enumerate() {
                let offset = (space * mixes.len() + index) * 4;
                let got = &at_runtime[offset..offset + 4];
                for (got, expected) in got.iter().zip(expected) {
                    assert!(
                        (got - expected).abs() < 1e-4,
                        "{encoding:?}, mix {index}: {got:?} at runtime, {expected:?} written for it"
                    );
                }
            }
        }
    }

    #[test]
    fn a_text_does_not_mix() {
        assert!(mix_module_wgsl(Some(&Encoding::Text.into())).is_err());
        assert!(mix_module_wgsl(None).is_err());
    }
}
