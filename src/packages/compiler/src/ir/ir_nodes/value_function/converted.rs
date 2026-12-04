//! What a ValueFunction computes, converted as the wire carrying it chose: a ValueFunction of its
//! own, composed into the shader of what reads it as any other, never an op on data - no data
//! carries a ValueFunction's values. Its readings and fits call the functions an image's
//! conversion applies to each pixel (`runtime::gpu::texel_conversion::value_conversion_wgsl`),
//! which the shader composing it declares. See `315-Lifting and the Domain Rule.md`.

use super::{HirValueFunction, ValueFunctionType, parameter_wgsl_type};
use crate::uniform_field::wgsl_type_of;
use crate::wgsl_composer::SharedModuleResolver;
use runtime::gpu::texel_conversion::{
    TexelConversion, affine_wgsl, domain_fit_wgsl, wgsl_float_literal,
};
use slots::{
    AlphaEncoding, ColorLosses, ColorToNumber, Encoding, NormalizedToNumber, ResolvedConversion,
    ResolvedDomainFit, Rounding, SlotId, ValueTypeStep, WireReading,
};
use utils::{Result, internal_error, unsupported_error};

/// The input of a converting ValueFunction what it converts is wired into.
const CONVERTED_INPUT: &str = "converted_function";

impl HirValueFunction {
    /// A function of `to` computing what a function of `from` - of the same form - computes,
    /// converted value by value as `conversion` says: its ValueType step, then its domain fit. Its
    /// input [`Self::converted_input`] takes the function converted. An unsupported error on a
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
        let to_type = wgsl_type_of(&to.encoding)?;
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
        let fitted = domain_fit_wgsl_of(conversion.value.domain_fit, to_type, "stepped")?;
        let wgsl = format!(
            "fn main({}) -> {to_type} {{ let computed = {CONVERTED_INPUT}({}); let stepped = {stepped}; return {fitted}; }}",
            arguments.join(", "),
            ids.join(", ")
        );
        Self::new(
            &wgsl,
            "main",
            to,
            vec![(SlotId::new(CONVERTED_INPUT)?, from)],
            SharedModuleResolver::none(),
        )
    }

    /// The input of a function [`Self::converting`] another that it is wired into.
    pub fn converted_input() -> &'static str {
        CONVERTED_INPUT
    }
}

/// `value`, a value of `from_encoding`, as `step` reads it, in the WGSL type `to`.
fn value_type_step_wgsl(
    step: Option<ValueTypeStep>,
    from_encoding: &Encoding,
    to: &str,
    value: &str,
) -> Result<String> {
    let from = wgsl_type_of(from_encoding)?;
    let the_same_number = || {
        if from == to {
            Ok(value.to_owned())
        } else if is_scalar(from) && is_scalar(to) {
            Ok(format!("{to}({value})"))
        } else {
            Err(unsupported_error!(
                "reading what a function computes, a `{from}`, as a `{to}`"
            ))
        }
    };
    let reading = match step {
        None
        | Some(ValueTypeStep::Subtype | ValueTypeStep::Narrowed | ValueTypeStep::NumberAsLength) => {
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
        WireReading::NormalizedToNumber(NormalizedToNumber::AsIs) => the_same_number(),
        WireReading::NormalizedToNumber(NormalizedToNumber::Remap(range)) => Ok(format!(
            "{to}({})",
            affine_wgsl(range.from_unit(), &format!("f32({value})"))?
        )),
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

/// `value`, of the WGSL type `ty`, brought into its domain as `fit` says.
fn domain_fit_wgsl_of(fit: Option<ResolvedDomainFit>, ty: &str, value: &str) -> Result<String> {
    let Some(fit) = fit else {
        return Ok(value.to_owned());
    };
    if !is_scalar(ty) {
        return Err(unsupported_error!(
            "fitting a `{ty}` a function computes into a domain"
        ));
    }
    Ok(format!(
        "{ty}({})",
        domain_fit_wgsl(fit, &format!("f32({value})"))?
    ))
}

fn is_scalar(ty: &str) -> bool {
    matches!(ty, "f32" | "i32" | "u32")
}
