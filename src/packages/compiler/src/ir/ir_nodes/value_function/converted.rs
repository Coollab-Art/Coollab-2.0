//! What a ValueFunction computes, converted as the wire carrying it chose: a ValueFunction of its
//! own, composed into the shader of what reads it as any other, never an op on data - no data
//! carries a ValueFunction's values, an ImageData's read as a function sampling it
//! (`compiler::convert`). Its readings and fits call the functions of `value_conversion.wgsl`
//! (`value_conversion_wgsl`), which the shader composing it declares. See `315-Lifting and the Domain Rule.md`.

use super::value_conversion_wgsl::{affine_wgsl, fit_wgsl, wgsl_float_literal};
use super::{HirValueFunction, ValueFunctionType};
use crate::convert::target_showing;
use crate::gpu_helpers::subtype_read_as_colour;
use crate::uniform_field::shader_type_of;
use crate::wgsl_composer::CodeEnvironment;
use runtime::gpu::shader_type::ShaderType;
use runtime::gpu::texel_conversion::TexelConversion;
use slots::{
    AlphaEncoding, AlphaRemoval, ColorLosses, ColorSpace, ColorToNumber, Encoding, Family,
    InputKind, ReadIn, ReadOut, ResolvedConversion, Rounding, Route, SlotId, TimeEncodingUnit,
    ValueType, ValueTypeStep,
};
use utils::{Error, Result, internal_error, unsupported_error};

/// The input of a converting ValueFunction what it converts is wired into.
pub(crate) const CONVERTED_INPUT: &str = "converted_function";

impl HirValueFunction {
    /// A function of `to` computing what a function of `from` computes, converted value by value
    /// as `conversion` says: its ValueType step, then its fit. `from` takes `to`'s arguments as
    /// they are (`Form::calls_unconverted_as`: a percentage its Number reads as is). Its input
    /// [`CONVERTED_INPUT`] takes the function converted. A colour in a space known only at runtime
    /// is converted in linear sRGB (`CodeEncoding::fixed_or_linear`): its reader converts what it
    /// reads, or what it gives, from or into that space by the space's flags, as it converts a
    /// function it calls directly. An unsupported error on a conversion no shader applies yet: of
    /// a unit, of a vector's domain.
    pub fn converting(
        from: ValueFunctionType,
        to: ValueFunctionType,
        conversion: &ResolvedConversion,
    ) -> Result<Self> {
        if !from.form.calls_unconverted_as(&to.form) {
            return Err(internal_error!(
                "converting a function of {:?} into one of {:?}",
                from.form,
                to.form
            ));
        }
        let (from_encoding, to_encoding) = (
            from.encoding.fixed_or_linear(),
            to.encoding.fixed_or_linear(),
        );
        let (from, to) = (
            ValueFunctionType {
                encoding: from_encoding.into(),
                ..from
            },
            ValueFunctionType {
                encoding: to_encoding.into(),
                ..to
            },
        );
        let body = conversion_body_wgsl(conversion, &from_encoding, &to_encoding, "computed")?;
        let wgsl = to.wgsl_function(
            "main",
            &format!(
                "let computed = {CONVERTED_INPUT}({}); {body}",
                to.wgsl_argument_list()?
            ),
        )?;
        let converted = SlotId::new(CONVERTED_INPUT)?;
        let mut function = Self::new(
            wgsl,
            "main",
            to,
            vec![(converted.clone(), from, InputKind::Ordinary)],
            CodeEnvironment::none(),
        )?;
        function.set_pointwise_of(converted)?;
        Ok(function)
    }
}

/// The statements returning the variable `value`, a value of `from_encoding`, converted into
/// `to_encoding` as `conversion` says: its ValueType step, then its fit.
pub(crate) fn conversion_body_wgsl(
    conversion: &ResolvedConversion,
    from_encoding: &Encoding,
    to_encoding: &Encoding,
    value: &str,
) -> Result<String> {
    let stepped = value_type_step_wgsl(
        conversion.value.value_type_step,
        conversion.alpha,
        from_encoding,
        to_encoding,
        value,
    )?;
    let fitted = match conversion.value.fit {
        Some(fit) => scalar_wgsl(
            shader_type_of(to_encoding)?,
            "fitting",
            "stepped",
            |value| fit_wgsl(fit, value),
        )?,
        None => "stepped".to_owned(),
    };
    Ok(format!("let stepped = {stepped}; return {fitted};"))
}

/// `value`, a value of `from_encoding`, as `step` reads it, in `to_encoding`'s shader type, a
/// colour's alpha removed as `alpha` says where it is read as another colour or as a number. An
/// unsupported error on an alpha removed anywhere else.
fn value_type_step_wgsl(
    step: Option<ValueTypeStep>,
    alpha: Option<AlphaRemoval>,
    from_encoding: &Encoding,
    to_encoding: &Encoding,
    value: &str,
) -> Result<String> {
    let (from_type, to_type) = (shader_type_of(from_encoding)?, shader_type_of(to_encoding)?);
    let route = step.as_ref().and_then(ValueTypeStep::route);
    let shown_as_colour = match route.map(|route| route.into) {
        Some(ReadIn::ShownAsColor(radiance)) => Some(radiance),
        _ => None,
    };
    let colours = from_encoding.value_type().is_color() && to_encoding.value_type().is_color();
    // A colour read as another, `Radiance` as a `Color` as its reading shows it: one conversion
    // of colours.
    let colour_read_as_colour = colours
        && (matches!(step, None | Some(ValueTypeStep::Subtype)) || shown_as_colour.is_some());
    let reads_a_colour = route.is_some_and(|route| {
        matches!(
            route.out,
            ReadOut::ColorAsNumber(_) | ReadOut::Channels(_)
        )
    });
    if alpha.is_some() && !(colour_read_as_colour || reads_a_colour) {
        return Err(unsupported_error!(
            "removing the alpha of what a function computes on its wire, but to read it as a colour or a number"
        ));
    }
    if colour_read_as_colour {
        // A colour of another encoding or colour ValueType, its alpha removed as the wire chose
        // where it has one no longer, `Radiance` shown as a `Color` as its reading says.
        let losses = ColorLosses {
            alpha: alpha.unwrap_or_default(),
            radiance: shown_as_colour,
        };
        // Shown into [0, 1], which `to_encoding` holds number for number: a clamp of
        // `Radiance` into a colour that may overshoot would clamp nothing.
        let shown = target_showing(*to_encoding, shown_as_colour);
        return Ok(TexelConversion::between(from_encoding, &shown, losses)?.wgsl_applied_to(value));
    }
    match step {
        None => same_numbers_wgsl(from_type, to_type, value),
        Some(ValueTypeStep::Subtype) => subtype_wgsl(from_encoding, to_encoding, value),
        Some(ValueTypeStep::Route(route)) => {
            let plain = read_out_wgsl(route, alpha, from_encoding, value)?;
            read_in_wgsl(route, &plain, to_encoding)
        }
        Some(ValueTypeStep::Drawn) => Err(internal_error!(
            "a shape drawn on its wire, which the shader reading it draws"
        )),
        Some(step @ (ValueTypeStep::ShaderStorage | ValueTypeStep::EnumPosition(_))) => {
            Err(internal_error!("{step:?} on a wire"))
        }
    }
}

/// `value`, of the shader type `from`, as the same numbers of the shader type `to`: cast where
/// they differ in their components' type, an unsupported error where they differ in their count.
fn same_numbers_wgsl(from: ShaderType, to: ShaderType, value: &str) -> Result<String> {
    if from == to {
        Ok(value.to_owned())
    } else if from.component_count() == to.component_count() {
        Ok(format!("{}({value})", to.wgsl()))
    } else {
        Err(unsupported_error!(
            "reading what a function computes, a `{}`, as a `{}`",
            from.wgsl(),
            to.wgsl()
        ))
    }
}

/// `value`, of `from_encoding`, as the supertype `to_encoding` reads it: a number as a grey, an
/// opacity as white at that alpha, anything else as the same numbers.
fn subtype_wgsl(from_encoding: &Encoding, to_encoding: &Encoding, value: &str) -> Result<String> {
    let (from_value_type, to_value_type) = (from_encoding.value_type(), to_encoding.value_type());
    let Some(reading) = from_value_type.subtype_reading(to_value_type) else {
        return Err(internal_error!(
            "a function of {from_value_type:?} converted as a subtype into one of {to_value_type:?}"
        ));
    };
    // A colour, in the colour encoding it is read in.
    match subtype_read_as_colour(reading) {
        Some((encoding, wgsl)) => Ok(TexelConversion::between(
            &encoding,
            to_encoding,
            ColorLosses::default(),
        )?
        .wgsl_applied_to(&wgsl(value))),
        None => same_numbers_wgsl(shader_type_of(from_encoding)?, shader_type_of(to_encoding)?, value),
    }
}

/// `value`, of `from_encoding`, read as the plain type of `route`'s family as its `out` half says:
/// an expression of `f32`s, a colour's alpha removed as `alpha` says.
fn read_out_wgsl(
    route: Route,
    alpha: Option<AlphaRemoval>,
    from_encoding: &Encoding,
    value: &str,
) -> Result<String> {
    let plain = plain_shader_type(route.family);
    let from_value_type = from_encoding.value_type();
    let number = || format!("f32({value})");
    let scaled = |factor: f64| Ok::<_, Error>(format!("{} * {}", number(), wgsl_float_literal(factor)?));
    // Straight, or made opaque as the wire chose where it removes the alpha.
    let colour_in = |encoding: fn(AlphaEncoding) -> Encoding| {
        let read_alpha = match alpha {
            Some(_) => AlphaEncoding::Opaque,
            None => AlphaEncoding::Straight,
        };
        let losses = ColorLosses {
            alpha: alpha.unwrap_or_default(),
            ..ColorLosses::default()
        };
        Ok::<_, Error>(
            TexelConversion::between(from_encoding, &encoding(read_alpha), losses)?
                .wgsl_applied_to(value),
        )
    };
    match route.out {
        ReadOut::AsIs if from_value_type.is_color() => {
            channels_wgsl(&colour_in(Encoding::linear_color)?, plain)
        }
        ReadOut::AsIs if from_value_type.is_subtype_of(&route.family.plain()) => {
            subtype_wgsl(from_encoding, &plain_encoding(route.family), value)
        }
        ReadOut::AsIs => same_numbers_wgsl(shader_type_of(from_encoding)?, plain, value),
        ReadOut::InTimeUnit(unit) => scaled(1. / unit.seconds_per_unit() / seconds_per_held(from_encoding)?),
        ReadOut::InFrequencyUnit(unit) => scaled(1. / unit.hertz_per_unit()),
        ReadOut::InAngleUnit(unit) => {
            let Encoding::Angle { unit: held_in } = from_encoding else {
                return Err(internal_error!("an angle read in a unit from a {from_encoding:?}"));
            };
            scaled(held_in.converted(1., unit))
        }
        ReadOut::OfRange(_) => match route.out.remap_of(from_value_type)? {
            Some(affine) => affine_wgsl(affine, &number()),
            None => Ok(number()),
        },
        ReadOut::ColorAsNumber(reading) => Ok(match reading {
            // In Oklab for its lightness, in linear light for its average.
            ColorToNumber::Lightness => format!(
                "({}).x",
                colour_in(|alpha| Encoding::color(ColorSpace::Oklab, alpha))?
            ),
            ColorToNumber::Average => format!(
                "average_of(({}).rgb)",
                colour_in(Encoding::linear_color)?
            ),
        }),
        ReadOut::Channels(space) => {
            let in_space = TexelConversion::between(
                from_encoding,
                &Encoding::color(space.overshooting(), match alpha {
                    Some(_) => AlphaEncoding::Opaque,
                    None => AlphaEncoding::Straight,
                }),
                ColorLosses {
                    alpha: alpha.unwrap_or_default(),
                    ..ColorLosses::default()
                },
            )?
            .wgsl_applied_to(value);
            channels_wgsl(&in_space, plain)
        }
    }
}

/// `plain`, an expression of `route`'s family's plain type, read as `to_encoding` as its `into`
/// half says.
fn read_in_wgsl(route: Route, plain: &str, to_encoding: &Encoding) -> Result<String> {
    let to_type = shader_type_of(to_encoding)?;
    let to = to_type.wgsl();
    let plain_type = plain_shader_type(route.family);
    let scaled = |factor: f64| Ok::<_, Error>(format!("{to}(({plain}) * {})", wgsl_float_literal(factor)?));
    match route.into {
        ReadIn::AsIs if route.family.plain().is_subtype_of(&to_encoding.value_type()) => {
            subtype_wgsl(&plain_encoding(route.family), to_encoding, plain)
        }
        ReadIn::AsIs => same_numbers_wgsl(plain_type, to_type, plain),
        ReadIn::InTimeUnit(unit) => scaled(unit.seconds_per_unit() * seconds_per_held(to_encoding)?),
        ReadIn::InFrequencyUnit(unit) => scaled(unit.hertz_per_unit()),
        ReadIn::InAngleUnit(unit) => {
            let Encoding::Angle { unit: held_in } = to_encoding else {
                return Err(internal_error!("a number read as an angle into a {to_encoding:?}"));
            };
            scaled(unit.converted(1., *held_in))
        }
        ReadIn::Rounded(rounding) => {
            let rounded = match rounding {
                Rounding::Round => "round",
                Rounding::Floor => "floor",
                Rounding::Ceil => "ceil",
            };
            Ok(if to_encoding.value_type() == ValueType::ImageSize {
                // At least 1: every consumer of an image size allocates.
                format!("{to}(max({rounded}({plain}), {}(1.)))", plain_type.wgsl())
            } else {
                format!("{to}({rounded}({plain}))")
            })
        }
        ReadIn::AboveThreshold(threshold) => Ok(format!(
            "{to}(({plain}) > {})",
            wgsl_float_literal(threshold.0.0)?
        )),
        // A vector of no length points nowhere: it stays 0, as on the CPU.
        ReadIn::Normalized => Ok(format!(
            "{to}(select({zero}(0.), normalize({plain}), length({plain}) > 0.))",
            zero = plain_type.wgsl()
        )),
        ReadIn::Channels(space) => {
            let rgba = match route.family {
                Family::Vector4 => plain.to_owned(),
                _ => format!("vec4f({plain}, 1.)"),
            };
            Ok(TexelConversion::between(
                &Encoding::color(space.overshooting(), AlphaEncoding::Straight),
                to_encoding,
                ColorLosses::default(),
            )?
            .wgsl_applied_to(&rgba))
        }
        ReadIn::ShownAsColor(_) => Err(internal_error!(
            "`Radiance` shown as a `Color` through its channels, which one conversion of colours shows"
        )),
    }
}

/// The channels of `rgba`, an expression of a `vec4f`, `plain` takes: the first three into a
/// `vec3f`, all four into a `vec4f`.
fn channels_wgsl(rgba: &str, plain: ShaderType) -> Result<String> {
    match plain.component_count() {
        3 => Ok(format!("({rgba}).rgb")),
        4 => Ok(rgba.to_owned()),
        count => Err(internal_error!("a colour's channels read as {count} numbers")),
    }
}

/// The seconds one of what `encoding`, of a time or a duration, holds lasts: an unsupported error
/// on one counted in an integer, which no shader holds.
fn seconds_per_held(encoding: &Encoding) -> Result<f64> {
    match encoding {
        Encoding::Duration { unit } | Encoding::TimePoint { unit } => match unit {
            TimeEncodingUnit::Seconds => Ok(1.),
            TimeEncodingUnit::Nanoseconds => Err(unsupported_error!(
                "reading a time a function computes in nanoseconds"
            )),
        },
        other => Err(internal_error!("reading a time in a unit of a {other:?}")),
    }
}

fn plain_encoding(family: Family) -> Encoding {
    match family {
        Family::Number => Encoding::Number,
        Family::Vector2 => Encoding::Vector2,
        Family::Vector3 => Encoding::Vector3,
        Family::Vector4 => Encoding::Vector4,
    }
}

fn plain_shader_type(family: Family) -> ShaderType {
    match family {
        Family::Number => ShaderType::F32,
        Family::Vector2 => ShaderType::Vec2F32,
        Family::Vector3 => ShaderType::Vec3F32,
        Family::Vector4 => ShaderType::Vec4F32,
    }
}

/// `value`, of the shader type `ty`, a single number, as `apply` computes it from its `f32`.
/// An unsupported error on a vector, `doing` saying what was being done to it.
fn scalar_wgsl(
    ty: ShaderType,
    doing: &str,
    value: &str,
    apply: impl FnOnce(&str) -> Result<String>,
) -> Result<String> {
    let ty_wgsl = ty.wgsl();
    if ty.component_count() != 1 {
        return Err(unsupported_error!(
            "{doing} a `{ty_wgsl}` a function computes"
        ));
    }
    Ok(format!("{ty_wgsl}({})", apply(&format!("f32({value})"))?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu_helpers::conversions_wgsl;
    use crate::test_utils::run_on_the_gpu;
    use runtime::operations::input_pin::UntypedInputPin;
    use runtime::operations::prelude::{DataType, OpConvert, Operand};
    use slots::prelude::{
        AngleValue, BoolValue, ColorValue, Direction2DValue, FrequencyValue,
        IntVector2Value, IntegerValue, LengthValue, NumberValue, PercentageValue, RadianceValue,
        TimePointValue, Value, Vector2Value, Vector3Value, Vector4Value,
    };
    use slots::{
        AngleUnit, Bound, ColorSpaceId, Domain, Fit, Form, FrequencyUnit, PercentageToNumber,
        RadianceToColor, ResolvedFit, ResolvedValueConversion, SlotType, TimeUnit, ValueRange,
        srgb_channel_from_linear, srgb_channel_to_linear,
    };

    /// A value conversion gives on a pixel what it gives on a single value: the code converting
    /// what a function computes - an ImageData read as one - and `OpConvert` on the CPU apply the
    /// same numbers, for each ValueType step, fit and alpha removal a wire may choose.
    #[test]
    fn a_value_conversion_gives_on_a_pixel_what_it_gives_on_a_value() {
        let cases = cases();
        let mut declarations = format!("{}\n", conversions_wgsl());
        let mut body = String::new();
        for (index, case) in cases.iter().enumerate() {
            let from = ValueFunctionType {
                encoding: case.from_encoding.into(),
                form: Form::Value,
            };
            let to = ValueFunctionType {
                encoding: case.to_encoding.into(),
                form: Form::Value,
            };
            let converting = HirValueFunction::converting(from, to, &case.conversion)
                .unwrap_or_else(|error| panic!("case {index}: {error:?}"));
            // Each case's functions renamed apart, all in one shader.
            let code = (converting.wgsl())
                .replace("fn main(", &format!("fn converted_{index}("))
                .replace(CONVERTED_INPUT, &format!("computed_{index}"));
            let (from_type, to_type) = (
                shader_type_of(&case.from_encoding).unwrap(),
                shader_type_of(&case.to_encoding).unwrap(),
            );
            let as_vec4 = match to_type.component_count() {
                1 => format!("vec4f(f32(converted_{index}()))"),
                2 => format!("vec4f(vec2f(converted_{index}()), 0., 0.)"),
                3 => format!("vec4f(vec3f(converted_{index}()), 0.)"),
                _ => format!("vec4f(converted_{index}())"),
            };
            declarations += &format!(
                "fn computed_{index}() -> {} {{ return {}; }}\n{code}\nfn case_{index}() -> vec4f {{ return {as_vec4}; }}\n",
                from_type.wgsl(),
                case.pixel
            );
            body += &format!("    let case_{index} = case_{index}();\n");
            for component in 0..4 {
                body += &format!(
                    "    results[{}] = bitcast<u32>(case_{index}[{component}]);\n",
                    index * 4 + component
                );
            }
        }
        let words = run_on_the_gpu(&declarations, &[], &body, cases.len() * 4);
        let on_pixels: Vec<f32> = words.iter().map(|word| f32::from_bits(*word)).collect();
        for (index, (case, on_pixel)) in cases.iter().zip(on_pixels.chunks(4)).enumerate() {
            let op = OpConvert {
                input: UntypedInputPin {
                    from: Operand::Parameter(0),
                },
                to: case.to.clone(),
                conversion: case.conversion,
            };
            let on_value = linear_numbers(&op.converted(&case.value).unwrap());
            for (on_pixel, on_value) in on_pixel.iter().zip(&on_value) {
                assert!(
                    (on_pixel - on_value).abs() <= 1e-3,
                    "case {index}: {:?} gives {on_value:?} on a value, {on_pixel:?} on a pixel",
                    case.conversion
                );
            }
        }
        // A highlight of 4 tonemapped keeps a little room under white (ACES fitted, linear 0.909)
        // where a clamp burns it out.
        let highlight = |index: usize| on_pixels[index * 4];
        assert!((highlight(0) - 0.909).abs() <= 0.01, "{}", highlight(0));
        assert_eq!(highlight(1), 1.);
    }

    /// A value and the pixel standing for it, converted as a wire chose.
    struct Case {
        value: Value,
        /// The WGSL expression of the value, as the function reading the pixel computes it, in
        /// `from_encoding`.
        pixel: String,
        from_encoding: Encoding,
        to: DataType,
        to_encoding: Encoding,
        conversion: ResolvedConversion,
    }

    fn cases() -> Vec<Case> {
        let number = |value: f64, to: DataType, to_encoding, conversion| Case {
            value: Value::Number(NumberValue(value)),
            pixel: wgsl_float_literal(value).unwrap(),
            from_encoding: Encoding::Number,
            to,
            to_encoding,
            conversion,
        };
        // An sRGB colour value, and its pixel in linear light, premultiplied.
        let colour = |linear: [f32; 3], alpha: f32, to: DataType, to_encoding, conversion| {
            let [red, green, blue] = linear.map(srgb_channel_from_linear);
            let [r, g, b] = linear.map(|channel| channel * alpha);
            Case {
                value: Value::Color(ColorValue::new(red, green, blue, alpha)),
                pixel: format!("vec4f({r:?}, {g:?}, {b:?}, {alpha:?})"),
                from_encoding: Encoding::linear_color(AlphaEncoding::Premultiplied),
                to,
                to_encoding,
                conversion,
            }
        };
        let radiance = |light: [f32; 3], to: DataType, to_encoding, conversion| {
            let [r, g, b] = light;
            Case {
                value: Value::Radiance(RadianceValue::new(r, g, b, 1.)),
                pixel: format!("vec4f({r:?}, {g:?}, {b:?}, 1.0)"),
                from_encoding: Encoding::relative_radiance(AlphaEncoding::Premultiplied),
                to,
                to_encoding,
                conversion,
            }
        };
        let of_value = |value_type_step, fit| ResolvedConversion {
            alpha: None,
            value: ResolvedValueConversion {
                value_type_step,
                fit,
            },
        };
        // The route from `from` to `to`, each half as given or else its default.
        let route = |from: ValueType, to: ValueType, out: Option<ReadOut>, into: Option<ReadIn>| {
            let route = (ValueTypeStep::route_between(&from, &to))
                .and_then(|step| step.route())
                .unwrap();
            let route = Route {
                out: out.unwrap_or(route.out),
                into: into.unwrap_or(route.into),
                ..route
            };
            of_value(Some(ValueTypeStep::Route(route)), None)
        };
        let shown = |reading| {
            route(
                ValueType::Radiance,
                ValueType::Color,
                None,
                Some(ReadIn::ShownAsColor(reading)),
            )
        };
        let single = |value_type| DataType::Slot(SlotType::single(value_type));
        let seconds = slots::TimeEncodingUnit::Seconds;
        let subtype = of_value(Some(ValueTypeStep::Subtype), None);
        let fit = |fit, domain: Domain, value_type| {
            Some(ResolvedFit::new(fit, &domain, value_type).unwrap())
        };
        let half_open = Domain::new(Bound::inclusive(0.2), Bound::exclusive(0.6)).unwrap();
        let middle = Domain::inclusive(0.25, 0.75).unwrap();
        let straight = Encoding::linear_color(AlphaEncoding::Straight);
        let opaque = Encoding::linear_color(AlphaEncoding::Opaque);
        let composited_over_black = Some(AlphaRemoval::CompositeOverBlack);
        vec![
            // The two the tonemap's highlight is checked on, first.
            radiance(
                [4.; 3],
                DataType::COLOR,
                straight,
                shown(RadianceToColor::Tonemap),
            ),
            radiance(
                [4.; 3],
                DataType::COLOR,
                straight,
                shown(RadianceToColor::Clamp),
            ),
            radiance(
                [0.18; 3],
                DataType::COLOR,
                straight,
                shown(RadianceToColor::Tonemap),
            ),
            radiance(
                [2., 0.5, 0.1],
                DataType::COLOR,
                straight,
                shown(RadianceToColor::Tonemap),
            ),
            radiance(
                [1.5, 0.5, -0.2],
                DataType::COLOR,
                straight,
                shown(RadianceToColor::Clamp),
            ),
            radiance(
                [0.6, 0.2, 0.05],
                DataType::NUMBER,
                Encoding::Number,
                route(ValueType::Radiance, ValueType::Number, None, None),
            ),
            number(
                0.25,
                DataType::ANGLE,
                Encoding::Angle {
                    unit: AngleUnit::Radians,
                },
                route(ValueType::Number, ValueType::Angle, None, None),
            ),
            number(
                0.9,
                DataType::NUMBER,
                Encoding::Number,
                of_value(None, fit(Fit::Clamp, middle, ValueType::Number)),
            ),
            number(
                0.9,
                DataType::NUMBER,
                Encoding::Number,
                of_value(None, fit(Fit::Clamp, half_open, ValueType::Number)),
            ),
            number(
                0.7,
                DataType::NUMBER,
                Encoding::Number,
                of_value(None, fit(Fit::Wrap, half_open, ValueType::Number)),
            ),
            number(
                -0.3,
                DataType::NUMBER,
                Encoding::Number,
                of_value(None, fit(Fit::Wrap, half_open, ValueType::Number)),
            ),
            number(
                1.5,
                DataType::NUMBER,
                Encoding::Number,
                of_value(
                    None,
                    fit(
                        Fit::Remap(ValueRange::new(0., 2.)),
                        half_open,
                        ValueType::Number,
                    ),
                ),
            ),
            Case {
                value: Value::Integer(IntegerValue(3)),
                pixel: "3i".to_owned(),
                from_encoding: Encoding::Integer,
                to: DataType::INTEGER,
                to_encoding: Encoding::Integer,
                conversion: of_value(
                    None,
                    fit(
                        Fit::Wrap,
                        Domain::inclusive(0., 1.).unwrap(),
                        ValueType::Integer,
                    ),
                ),
            },
            number(
                0.7,
                DataType::INTEGER,
                Encoding::Integer,
                route(
                    ValueType::Number,
                    ValueType::Integer,
                    None,
                    Some(ReadIn::Rounded(Rounding::Floor)),
                ),
            ),
            number(
                0.3,
                DataType::INTEGER,
                Encoding::Integer,
                route(
                    ValueType::Number,
                    ValueType::Integer,
                    None,
                    Some(ReadIn::Rounded(Rounding::Ceil)),
                ),
            ),
            Case {
                value: Value::Percentage(PercentageValue(0.25)),
                pixel: "0.25".to_owned(),
                from_encoding: Encoding::Percentage,
                to: DataType::NUMBER,
                to_encoding: Encoding::Number,
                conversion: route(
                    ValueType::Percentage,
                    ValueType::Number,
                    Some(ReadOut::OfRange(PercentageToNumber::Remap(ValueRange::new(
                        0.2, 0.8,
                    )))),
                    None,
                ),
            },
            colour(
                [0.2, 0.5, 0.9],
                1.,
                DataType::NUMBER,
                Encoding::Number,
                route(ValueType::Color, ValueType::Number, None, None),
            ),
            colour(
                [0.2, 0.5, 0.9],
                1.,
                DataType::NUMBER,
                Encoding::Number,
                route(
                    ValueType::Color,
                    ValueType::Number,
                    Some(ReadOut::ColorAsNumber(ColorToNumber::Average)),
                    None,
                ),
            ),
            // A number and a percentage read as a grey, a colour as light.
            number(0.5, DataType::COLOR, straight, subtype),
            Case {
                value: Value::Percentage(PercentageValue(0.25)),
                pixel: "0.25".to_owned(),
                from_encoding: Encoding::Percentage,
                to: DataType::COLOR,
                to_encoding: straight,
                conversion: subtype,
            },
            colour(
                [0.6, 0.2, 0.05],
                1.,
                DataType::RADIANCE,
                Encoding::relative_radiance(AlphaEncoding::Straight),
                subtype,
            ),
            // A colour's alpha removed, composited over black: read as an opaque colour, and as a
            // number.
            colour(
                [0.9, 0.5, 0.1],
                0.5,
                DataType::COLOR,
                opaque,
                ResolvedConversion {
                    alpha: composited_over_black,
                    ..ResolvedConversion::default()
                },
            ),
            colour(
                [0.9, 0.5, 0.1],
                0.5,
                DataType::NUMBER,
                Encoding::Number,
                ResolvedConversion {
                    alpha: composited_over_black,
                    ..route(
                        ValueType::Color,
                        ValueType::Number,
                        Some(ReadOut::ColorAsNumber(ColorToNumber::Average)),
                        None,
                    )
                },
            ),
            // Each half of a route, in its unit.
            Case {
                value: Value::TimePoint(TimePointValue::from_seconds_f64(90.)),
                pixel: "90.0".to_owned(),
                from_encoding: Encoding::TimePoint { unit: seconds },
                to: DataType::NUMBER,
                to_encoding: Encoding::Number,
                conversion: route(
                    ValueType::TimePoint,
                    ValueType::Number,
                    Some(ReadOut::InTimeUnit(TimeUnit::Minutes)),
                    None,
                ),
            },
            number(
                250.,
                single(ValueType::Duration),
                Encoding::Duration { unit: seconds },
                route(
                    ValueType::Number,
                    ValueType::Duration,
                    None,
                    Some(ReadIn::InTimeUnit(TimeUnit::Milliseconds)),
                ),
            ),
            Case {
                value: Value::TimePoint(TimePointValue::from_seconds_f64(0.25)),
                pixel: "0.25".to_owned(),
                from_encoding: Encoding::TimePoint { unit: seconds },
                to: DataType::ANGLE,
                to_encoding: Encoding::Angle {
                    unit: AngleUnit::Radians,
                },
                conversion: route(ValueType::TimePoint, ValueType::Angle, None, None),
            },
            Case {
                value: Value::Angle(AngleValue(std::f64::consts::PI)),
                pixel: wgsl_float_literal(std::f64::consts::PI).unwrap(),
                from_encoding: Encoding::Angle {
                    unit: AngleUnit::Radians,
                },
                to: DataType::NUMBER,
                to_encoding: Encoding::Number,
                conversion: route(
                    ValueType::Angle,
                    ValueType::Number,
                    Some(ReadOut::InAngleUnit(AngleUnit::Degrees)),
                    None,
                ),
            },
            Case {
                value: Value::Frequency(FrequencyValue(2.)),
                pixel: "2.0".to_owned(),
                from_encoding: Encoding::Frequency,
                to: DataType::NUMBER,
                to_encoding: Encoding::Number,
                conversion: route(
                    ValueType::Frequency,
                    ValueType::Number,
                    Some(ReadOut::InFrequencyUnit(FrequencyUnit::Bpm)),
                    None,
                ),
            },
            Case {
                value: Value::Length(LengthValue(-0.7)),
                pixel: "-0.7".to_owned(),
                from_encoding: Encoding::Length,
                to: DataType::NUMBER,
                to_encoding: Encoding::Number,
                conversion: route(ValueType::Length, ValueType::Number, None, None),
            },
            number(
                0.6,
                single(ValueType::Bool),
                Encoding::Bool,
                route(ValueType::Number, ValueType::Bool, None, None),
            ),
            // A vector normalized into a direction, rounded into integers.
            Case {
                value: Value::Vector2(Vector2Value(glam::DVec2::new(3., -4.))),
                pixel: "vec2f(3.0, -4.0)".to_owned(),
                from_encoding: Encoding::Vector2,
                to: single(ValueType::Direction2D),
                to_encoding: Encoding::Direction2D,
                conversion: route(ValueType::Vector2, ValueType::Direction2D, None, None),
            },
            Case {
                value: Value::Vector2(Vector2Value(glam::DVec2::new(2.4, -1.))),
                pixel: "vec2f(2.4, -1.0)".to_owned(),
                from_encoding: Encoding::Vector2,
                to: single(ValueType::IntVector2),
                to_encoding: Encoding::IntVector2,
                conversion: route(ValueType::Vector2, ValueType::IntVector2, None, None),
            },
            // A colour's channels in a space, and channels read into a colour.
            colour(
                [0.2, 0.5, 0.9],
                1.,
                single(ValueType::Vector3),
                Encoding::Vector3,
                route(
                    ValueType::Color,
                    ValueType::Vector3,
                    Some(ReadOut::Channels(ColorSpaceId::Oklab)),
                    None,
                ),
            ),
            colour(
                [0.2, 0.5, 0.9],
                0.5,
                single(ValueType::Vector4),
                Encoding::Vector4,
                route(ValueType::Color, ValueType::Vector4, None, None),
            ),
            Case {
                value: Value::Vector4(Vector4Value(glam::DVec4::new(0.5, 0.25, 1., 0.5))),
                pixel: "vec4f(0.5, 0.25, 1.0, 0.5)".to_owned(),
                from_encoding: Encoding::Vector4,
                to: DataType::COLOR,
                to_encoding: straight,
                conversion: route(ValueType::Vector4, ValueType::Color, None, None),
            },
            Case {
                value: Value::Vector3(Vector3Value(glam::DVec3::new(0.6, 0.1, -0.1))),
                pixel: "vec3f(0.6, 0.1, -0.1)".to_owned(),
                from_encoding: Encoding::Vector3,
                to: DataType::RADIANCE,
                to_encoding: Encoding::relative_radiance(AlphaEncoding::Straight),
                conversion: route(
                    ValueType::Vector3,
                    ValueType::Radiance,
                    Some(ReadOut::AsIs),
                    Some(ReadIn::Channels(ColorSpaceId::Oklab)),
                ),
            },
        ]
    }

    /// The numbers of `value` as the code converting a function computes them: a colour in
    /// linear light, straight.
    fn linear_numbers(value: &Value) -> Vec<f32> {
        match value {
            Value::Number(NumberValue(number)) | Value::Percentage(PercentageValue(number)) => {
                vec![*number as f32]
            }
            Value::Integer(IntegerValue(integer)) => vec![*integer as f32],
            Value::Bool(BoolValue(value)) => vec![if *value { 1. } else { 0. }],
            Value::Length(LengthValue(number)) => vec![*number as f32],
            Value::Duration(duration) => vec![duration.in_seconds_f64() as f32],
            Value::Vector2(Vector2Value(vector))
            | Value::Direction2D(Direction2DValue(vector)) => {
                vector.to_array().map(|component| component as f32).to_vec()
            }
            Value::Vector3(Vector3Value(vector)) => {
                vector.to_array().map(|component| component as f32).to_vec()
            }
            Value::Vector4(Vector4Value(vector)) => {
                vector.to_array().map(|component| component as f32).to_vec()
            }
            Value::IntVector2(IntVector2Value(vector)) => {
                vector.to_array().map(|component| component as f32).to_vec()
            }
            Value::Angle(AngleValue(radians)) => vec![*radians as f32],
            Value::Color(color) => [color.r, color.g, color.b]
                .map(srgb_channel_to_linear)
                .into_iter()
                .chain([color.a])
                .collect(),
            Value::Radiance(light) => vec![light.r, light.g, light.b, light.a],
            other => panic!("a {other:?} out"),
        }
    }
}
