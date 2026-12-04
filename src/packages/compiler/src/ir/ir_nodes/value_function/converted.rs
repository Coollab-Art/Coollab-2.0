//! What a ValueFunction computes, converted as the wire carrying it chose: a ValueFunction of its
//! own, composed into the shader of what reads it as any other, never an op on data - no data
//! carries a ValueFunction's values. Its readings and fits call the functions an image's
//! conversion applies to each pixel (`runtime::gpu::texel_conversion::value_conversion_wgsl`),
//! which the shader composing it declares. See `315-Lifting and the Domain Rule.md`.

use super::{HirValueFunction, ValueFunctionType, parameter_wgsl_type};
use crate::uniform_field::shader_type_of;
use crate::wgsl_composer::CodeEnvironment;
use runtime::gpu::shader_type::ShaderType;
use runtime::gpu::texel_conversion::{
    TexelConversion, affine_wgsl, domain_fit_wgsl, wgsl_float_literal,
};
use slots::{
    AlphaEncoding, ColorLosses, ColorToNumber, Encoding, InputKind, ResolvedConversion,
    Rounding, SlotId, ValueTypeStep, WireReading,
};
use utils::{Result, internal_error, unsupported_error};

/// The input of a converting ValueFunction what it converts is wired into.
pub(crate) const CONVERTED_INPUT: &str = "converted_function";

impl HirValueFunction {
    /// A function of `to` computing what a function of `from` - of the same form - computes,
    /// converted value by value as `conversion` says: its ValueType step, then its domain fit. Its
    /// input [`CONVERTED_INPUT`] takes the function converted. An unsupported error on a
    /// conversion no shader applies yet: of a colour, of a unit, of a vector's domain.
    pub fn converting(
        from: ValueFunctionType,
        to: ValueFunctionType,
        conversion: &ResolvedConversion,
    ) -> Result<Self> {
        if from.form != to.form {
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
        let to_type = shader_type_of(&to.encoding)?;
        let parameters = to.parameters();
        let arguments = (parameters.iter())
            .map(|(id, value_type)| Ok(format!("{id}: {}", parameter_wgsl_type(*value_type)?)))
            .collect::<Result<Vec<_>>>()?;
        let ids: Vec<&str> = parameters.iter().map(|(id, _)| *id).collect();
        let stepped = value_type_step_wgsl(
            conversion.value.value_type_step,
            &from.encoding,
            to_type,
            "computed",
        )?;
        let remapped = match conversion.value.remap {
            Some(remap) => scalar_wgsl(to_type, "remapping", "stepped", |value| {
                affine_wgsl(remap, value)
            })?,
            None => "stepped".to_owned(),
        };
        let fitted = match conversion.value.domain_fit {
            Some(fit) => scalar_wgsl(to_type, "fitting into a domain", "remapped", |value| {
                domain_fit_wgsl(fit, value)
            })?,
            None => "remapped".to_owned(),
        };
        let wgsl = format!(
            "fn main({}) -> {} {{ let computed = {CONVERTED_INPUT}({}); let stepped = {stepped}; let remapped = {remapped}; return {fitted}; }}",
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

/// `value`, a value of `from_encoding`, as `step` reads it, in the shader type `to`.
fn value_type_step_wgsl(
    step: Option<ValueTypeStep>,
    from_encoding: &Encoding,
    to_type: ShaderType,
    value: &str,
) -> Result<String> {
    let from_type = shader_type_of(from_encoding)?;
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
        None
        | Some(
            ValueTypeStep::Subtype | ValueTypeStep::AsPercentage | ValueTypeStep::NumberAsLength,
        ) => {
            return the_same_number();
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
        // Its remap is the conversion's own (`ResolvedValueConversion::remap`).
        WireReading::PercentageToNumber(_) | WireReading::PercentageToPercentage(_) => {
            the_same_number()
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
                &Encoding::linear_float_color(AlphaEncoding::Straight),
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
