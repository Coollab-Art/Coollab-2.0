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
    AlphaEncoding, AlphaRemoval, ColorLosses, ColorSpace, ColorToNumber, Encoding, InputKind,
    ResolvedConversion, Rounding, SlotId, ValueTypeStep, WireReading,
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
    let (from, to) = (from_type.wgsl(), to_type.wgsl());
    let the_same_number = || {
        if from_type == to_type {
            Ok(value.to_owned())
        } else if from_type.component_count() == 1 && to_type.component_count() == 1 {
            Ok(format!("{to}({value})"))
        } else {
            Err(unsupported_error!(
                "reading what a function computes, a `{from}`, as a `{to}`"
            ))
        }
    };
    let colours = from_encoding.value_type().is_color() && to_encoding.value_type().is_color();
    // A colour read as another, `Radiance` as a `Color` as its reading shows it: one conversion
    // of colours.
    let colour_read_as_colour = colours
        && matches!(
            step,
            None | Some(
                ValueTypeStep::Subtype | ValueTypeStep::Reading(WireReading::RadianceToColor(_))
            )
        );
    if alpha.is_some()
        && !(colour_read_as_colour
            || matches!(
                step,
                Some(ValueTypeStep::Reading(WireReading::ColorToNumber(_)))
            ))
    {
        return Err(unsupported_error!(
            "removing the alpha of what a function computes on its wire, but to read it as a colour or a number"
        ));
    }
    let reading = match step {
        // A colour of another encoding or colour ValueType, its alpha removed as the wire chose
        // where it has one no longer, `Radiance` shown as a `Color` as its reading says.
        _ if colour_read_as_colour => {
            let radiance = match step {
                Some(ValueTypeStep::Reading(WireReading::RadianceToColor(radiance))) => {
                    Some(radiance)
                }
                _ => None,
            };
            let losses = ColorLosses {
                alpha: alpha.unwrap_or_default(),
                radiance,
            };
            // Shown into [0, 1], which `to_encoding` holds number for number: a clamp of
            // `Radiance` into a colour that may overshoot would clamp nothing.
            let shown = target_showing(*to_encoding, radiance);
            return Ok(
                TexelConversion::between(from_encoding, &shown, losses)?.wgsl_applied_to(value)
            );
        }
        None | Some(ValueTypeStep::Relabel | ValueTypeStep::NumberAsLength) => {
            return the_same_number();
        }
        Some(ValueTypeStep::Subtype) => {
            let (from_value_type, to_value_type) =
                (from_encoding.value_type(), to_encoding.value_type());
            let Some(reading) = from_value_type.subtype_reading(to_value_type) else {
                return Err(internal_error!(
                    "a function of {from_value_type:?} converted as a subtype into one of {to_value_type:?}"
                ));
            };
            // A colour, in the colour encoding it is read in.
            return match subtype_read_as_colour(reading) {
                Some((encoding, wgsl)) => {
                    Ok(
                        TexelConversion::between(&encoding, to_encoding, ColorLosses::default())?
                            .wgsl_applied_to(&wgsl(value)),
                    )
                }
                None => the_same_number(),
            };
        }
        Some(ValueTypeStep::Remap(affine)) => {
            return scalar_wgsl(to_type, "remapping", &the_same_number()?, |value| {
                affine_wgsl(affine, value)
            });
        }
        Some(ValueTypeStep::Reading(reading)) => reading,
        Some(ValueTypeStep::Drawn) => {
            return Err(internal_error!(
                "a shape drawn on its wire, which the shader reading it draws"
            ));
        }
        Some(step @ (ValueTypeStep::ShaderStorage | ValueTypeStep::EnumPosition(_))) => {
            return Err(internal_error!("{step:?} on a wire"));
        }
    };
    match reading {
        WireReading::PercentageToNumber(_) | WireReading::PercentageToPercentage(_) => {
            Err(internal_error!(
                "a percentage's reading left unresolved (`WireReading::resolved_step`)"
            ))
        }
        WireReading::NumberToInteger(rounding) => {
            let rounded = match rounding {
                Rounding::Round => "round",
                Rounding::Floor => "floor",
                Rounding::Ceil => "ceil",
            };
            Ok(format!("{to}({rounded}(f32({value})))"))
        }
        WireReading::BoolToNumber => Ok(format!("{to}({value})")),
        WireReading::NumberToBool(threshold) => Ok(format!(
            "{to}(f32({value}) > {})",
            wgsl_float_literal(threshold.0.0)?
        )),
        WireReading::ColorToNumber(reading) => {
            // Straight, or made opaque as the wire chose where it removes the alpha; in Oklab for
            // its lightness, in linear light for its average.
            let read_alpha = match alpha {
                Some(_) => AlphaEncoding::Opaque,
                None => AlphaEncoding::Straight,
            };
            let losses = ColorLosses {
                alpha: alpha.unwrap_or_default(),
                ..ColorLosses::default()
            };
            let read = |encoding: Encoding| {
                Ok::<_, Error>(
                    TexelConversion::between(from_encoding, &encoding, losses)?
                        .wgsl_applied_to(value),
                )
            };
            let number = match reading {
                ColorToNumber::Lightness => format!(
                    "({}).x",
                    read(Encoding::color(ColorSpace::Oklab, read_alpha))?
                ),
                ColorToNumber::Average => format!(
                    "average_of(({}).rgb)",
                    read(Encoding::linear_color(read_alpha))?
                ),
            };
            Ok(format!("{to}({number})"))
        }
        WireReading::NumberToAngle(unit) => {
            let Encoding::Angle { unit: held_in } = to_encoding else {
                return Err(internal_error!(
                    "a number read as an angle into a {to_encoding:?}"
                ));
            };
            let factor = wgsl_float_literal(unit.converted(1., *held_in))?;
            scalar_wgsl(to_type, "reading as an angle", value, |number| {
                Ok(format!("{number} * {factor}"))
            })
        }
        WireReading::RadianceToColor(_)
        | WireReading::DurationToNumber(_)
        | WireReading::NumberToDuration(_)
        | WireReading::TimePointToNumber(_)
        | WireReading::FrequencyToNumber(_)
        | WireReading::Size2DToImageSize(_) => Err(unsupported_error!(
            "converting what a function computes by {reading:?}"
        )),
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
        AngleValue, ColorValue, IntegerValue, NumberValue, PercentageValue, RadianceValue, Value,
    };
    use slots::{
        AngleUnit, Bound, Domain, Fit, Form, RadianceToColor, ResolvedFit, ResolvedValueConversion,
        ValueRange, ValueType, srgb_channel_from_linear, srgb_channel_to_linear,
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
        let reading = |reading| of_value(Some(ValueTypeStep::Reading(reading)), None);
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
                reading(WireReading::RadianceToColor(RadianceToColor::Tonemap)),
            ),
            radiance(
                [4.; 3],
                DataType::COLOR,
                straight,
                reading(WireReading::RadianceToColor(RadianceToColor::Clamp)),
            ),
            radiance(
                [0.18; 3],
                DataType::COLOR,
                straight,
                reading(WireReading::RadianceToColor(RadianceToColor::Tonemap)),
            ),
            radiance(
                [2., 0.5, 0.1],
                DataType::COLOR,
                straight,
                reading(WireReading::RadianceToColor(RadianceToColor::Tonemap)),
            ),
            radiance(
                [1.5, 0.5, -0.2],
                DataType::COLOR,
                straight,
                reading(WireReading::RadianceToColor(RadianceToColor::Clamp)),
            ),
            radiance(
                [0.6, 0.2, 0.05],
                DataType::NUMBER,
                Encoding::Number,
                reading(WireReading::ColorToNumber(ColorToNumber::Lightness)),
            ),
            number(
                0.25,
                DataType::ANGLE,
                Encoding::Angle {
                    unit: AngleUnit::Radians,
                },
                reading(WireReading::NumberToAngle(AngleUnit::Turns)),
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
                reading(WireReading::NumberToInteger(Rounding::Floor)),
            ),
            number(
                0.3,
                DataType::INTEGER,
                Encoding::Integer,
                reading(WireReading::NumberToInteger(Rounding::Ceil)),
            ),
            Case {
                value: Value::Percentage(PercentageValue(0.25)),
                pixel: "0.25".to_owned(),
                from_encoding: Encoding::Percentage,
                to: DataType::NUMBER,
                to_encoding: Encoding::Number,
                conversion: of_value(
                    Some(ValueTypeStep::Remap(
                        ValueRange::new(0.0, 1.0).onto(ValueRange::new(0.2, 0.8)),
                    )),
                    None,
                ),
            },
            colour(
                [0.2, 0.5, 0.9],
                1.,
                DataType::NUMBER,
                Encoding::Number,
                reading(WireReading::ColorToNumber(ColorToNumber::Lightness)),
            ),
            colour(
                [0.2, 0.5, 0.9],
                1.,
                DataType::NUMBER,
                Encoding::Number,
                reading(WireReading::ColorToNumber(ColorToNumber::Average)),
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
                    ..reading(WireReading::ColorToNumber(ColorToNumber::Average))
                },
            ),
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
