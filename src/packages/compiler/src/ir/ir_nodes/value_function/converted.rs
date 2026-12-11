//! What a ValueFunction computes, converted as the wire carrying it chose: a ValueFunction of its
//! own, composed into the shader of what reads it as any other, never an op on data - no data
//! carries a ValueFunction's values, an ImageData's read as a function sampling it
//! (`compiler::convert`). Its readings and fits call the functions of `value_conversion.wgsl`
//! (`value_conversion_wgsl`), which the shader composing it declares. See `315-Lifting and the Domain Rule.md`.

use super::value_conversion_wgsl::{affine_wgsl, fit_wgsl, wgsl_float_literal};
use super::{HirValueFunction, ValueFunctionType, parameter_wgsl_type};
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
        let to_type = shader_type_of(&to_encoding)?;
        let parameters = to.parameters();
        let arguments = (parameters.iter())
            .map(|(id, value_type)| Ok(format!("{id}: {}", parameter_wgsl_type(*value_type)?)))
            .collect::<Result<Vec<_>>>()?;
        let ids: Vec<&str> = parameters.iter().map(|(id, _)| *id).collect();
        let stepped = value_type_step_wgsl(
            conversion.value.value_type_step,
            conversion.alpha,
            &from_encoding,
            &to_encoding,
            "computed",
        )?;
        let fitted = match conversion.value.fit {
            Some(fit) => scalar_wgsl(to_type, "fitting", "stepped", |value| fit_wgsl(fit, value))?,
            None => "stepped".to_owned(),
        };
        let wgsl = format!(
            "fn main({}) -> {} {{ let computed = {CONVERTED_INPUT}({}); let stepped = {stepped}; return {fitted}; }}",
            arguments.join(", "),
            to_type.wgsl(),
            ids.join(", ")
        );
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
            return Ok(
                TexelConversion::between(from_encoding, to_encoding, losses)?
                    .wgsl_applied_to(value),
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
