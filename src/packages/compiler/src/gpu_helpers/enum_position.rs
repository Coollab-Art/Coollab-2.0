//! An Enum pin a shader reads: the position of its option, an integer uniform, which the shader
//! matches against constants numbered the same way.

use crate::ir::{HirConvertTo, IrGraph};
use crate::pin::{IntoOutputPin, OutputPin};
use runtime::operations::prelude::{DataType, DtyInteger};
use slots::{EnumValueBridge, OptionId, ResolvedConversion, ValueTypeStep};
use utils::Result;

/// `enum_value`, an Enum of `E`'s options, as the position of its option among them, for a
/// shader's `i32` uniform ([`enum_position_constants_wgsl`]).
pub(crate) fn enum_position_pin<E: EnumValueBridge>(
    graph: &mut IrGraph,
    enum_value: impl IntoOutputPin,
) -> Result<OutputPin<DtyInteger>> {
    let mut position = HirConvertTo::<DtyInteger>::new_from(DataType::ENUM);
    position.conversion =
        ResolvedConversion::of_value_type_step(ValueTypeStep::enum_position::<E>());
    position.input.connect(enum_value.into_output_pin())?;
    Ok(graph.add_node(position))
}

/// A WGSL constant `<prefix>_<LABEL>` per option of `E`, of its position, as
/// [`enum_position_pin`] numbers them.
pub(crate) fn enum_position_constants_wgsl<E: EnumValueBridge>(prefix: &str) -> String {
    let options =
        (E::variants().iter().zip(0..)).map(|(variant, position)| (variant.label(), position));
    (option_constants_wgsl(prefix, "i32", options).into_iter())
        .map(|(_, wgsl)| wgsl + "\n")
        .collect()
}

/// The name [`enum_position_constants_wgsl`] gives `variant`'s constant.
pub(crate) fn enum_position_constant<E: EnumValueBridge>(prefix: &str, variant: E) -> String {
    option_constant(prefix, variant.label())
}

/// A WGSL constant of `wgsl_type` per option of an Enum, each a label and its number, named as
/// [`option_constant`] names it: the name and the WGSL of each.
pub(crate) fn option_constants_wgsl<'a>(
    prefix: &str,
    wgsl_type: &str,
    options: impl IntoIterator<Item = (&'a str, i64)>,
) -> Vec<(String, String)> {
    (options.into_iter())
        .map(|(label, number)| {
            let name = option_constant(prefix, label);
            let wgsl = format!("const {name}: {wgsl_type} = {wgsl_type}({number});");
            (name, wgsl)
        })
        .collect()
}

/// The WGSL constant a shader compares an Enum with for its option `label`, after `prefix`: its id
/// in uppercase (`keys_LINEAR`, `extrapolation_PING_PONG`).
pub(crate) fn option_constant(prefix: &str, label: &str) -> String {
    format!(
        "{prefix}_{}",
        OptionId::normalized_from(label).as_str().to_uppercase()
    )
}
