//! What a ValueFunction computes, converted as the wire carrying it chose: a ValueFunction of its
//! own, composed into the shader of what reads it as any other, never an op on data - no data
//! carries a ValueFunction's values. Its readings and fits call the functions an image's
//! conversion applies to each pixel (`runtime::gpu::texel_conversion::value_conversion_wgsl`),
//! which the shader composing it declares. See `315-Lifting and the Domain Rule.md`.

use super::{HirValueFunction, ValueFunctionType, parameter_wgsl_type};
use crate::gpu_helpers::{WHITE_AT_ALPHA_ENCODING, white_at_alpha_wgsl};
use crate::uniform_field::{shader_type_of, shader_type_of_code};
use crate::wgsl_composer::CodeEnvironment;
use runtime::gpu::shader_type::ShaderType;
use runtime::gpu::texel_conversion::{TexelConversion, affine_wgsl, fit_wgsl, wgsl_float_literal};
use slots::{
    AlphaEncoding, ColorLosses, ColorToNumber, Encoding, InputKind, ResolvedConversion, Rounding,
    SlotId, SubtypeReading, ValueTypeStep, WireReading,
};
use utils::{Result, internal_error, unsupported_error};

/// The input of a converting ValueFunction what it converts is wired into.
pub(crate) const CONVERTED_INPUT: &str = "converted_function";

impl HirValueFunction {
    /// A function of `to` computing what a function of `from` computes, converted value by value
    /// as `conversion` says: its ValueType step, then its fit. `from` takes `to`'s arguments as
    /// they are (`Form::calls_unconverted_as`: a percentage its Number reads as is). Its input
    /// [`CONVERTED_INPUT`] takes the function converted. An unsupported error on a conversion no
    /// shader applies yet: of a colour, of a unit, of a vector's domain.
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
        if conversion.alpha.is_some() {
            return Err(unsupported_error!(
                "removing the alpha of what a function computes on its wire"
            ));
        }
        let to_type = shader_type_of_code(&to.encoding)?;
        let parameters = to.parameters();
        let arguments = (parameters.iter())
            .map(|(id, value_type)| Ok(format!("{id}: {}", parameter_wgsl_type(*value_type)?)))
            .collect::<Result<Vec<_>>>()?;
        let ids: Vec<&str> = parameters.iter().map(|(id, _)| *id).collect();
        let fixed = |function: &ValueFunctionType| {
            function.encoding.fixed().ok_or_else(|| {
                unsupported_error!("converting a function computing a colour in a space chosen at runtime on its wire")
            })
        };
        let stepped = value_type_step_wgsl(
            conversion.value.value_type_step,
            &fixed(&from)?,
            &fixed(&to)?,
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
        Self::new(
            wgsl,
            "main",
            to,
            vec![(SlotId::new(CONVERTED_INPUT)?, from, InputKind::Ordinary)],
            CodeEnvironment::none(),
        )
    }
}

/// `value`, a value of `from_encoding`, as `step` reads it, in `to_encoding`'s shader type.
fn value_type_step_wgsl(
    step: Option<ValueTypeStep>,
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
    let reading = match step {
        None | Some(ValueTypeStep::Relabel | ValueTypeStep::NumberAsLength) => {
            return the_same_number();
        }
        Some(ValueTypeStep::Subtype) => {
            let (from_value_type, to_value_type) =
                (from_encoding.value_type(), to_encoding.value_type());
            return match from_value_type.subtype_reading(to_value_type) {
                Some(SubtypeReading::Kept) => the_same_number(),
                // A level of linear light, opaque, in the colour encoding it is read in.
                Some(SubtypeReading::Grey) => TexelConversion::between(
                    &Encoding::linear_color(AlphaEncoding::Straight),
                    to_encoding,
                    ColorLosses::default(),
                )?
                .wgsl_applied_to(&format!("vec4f(vec3f(f32({value})), 1.0)")),
                // In the colour encoding it is read in.
                Some(SubtypeReading::WhiteAtAlpha) => TexelConversion::between(
                    &WHITE_AT_ALPHA_ENCODING,
                    to_encoding,
                    ColorLosses::default(),
                )?
                .wgsl_applied_to(&white_at_alpha_wgsl(&format!("f32({value})"))),
                None => Err(internal_error!(
                    "a function of {from_value_type:?} converted as a subtype into one of {to_value_type:?}"
                )),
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
            // In linear straight light, as an image's conversion reads a pixel.
            let straight = TexelConversion::between(
                from_encoding,
                &Encoding::linear_color(AlphaEncoding::Straight),
                ColorLosses::default(),
            )?
            .wgsl_applied_to(value)?;
            let number = match reading {
                ColorToNumber::Luminance => "luminance",
                ColorToNumber::Average => "average_of",
            };
            Ok(format!("{to}({number}(({straight}).rgb))"))
        }
        WireReading::RadianceToColor(_)
        | WireReading::DurationToNumber(_)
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
