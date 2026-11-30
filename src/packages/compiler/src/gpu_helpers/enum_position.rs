//! An Enum pin a shader reads: the position of its option, an integer uniform, which the shader
//! matches against constants numbered the same way.

use crate::ir::{HirConvertTo, IrGraph};
use crate::pin::{IntoOutputPin, OutputPin};
use runtime::operations::prelude::{DataType, DtyInteger};
use slots::{EnumValueBridge, ResolvedConversion, ValueTypeStep};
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
    (E::variants().iter().enumerate())
        .map(|(position, variant)| {
            format!(
                "const {} = {position}i;\n",
                enum_position_constant(prefix, *variant)
            )
        })
        .collect()
}

/// The name [`enum_position_constants_wgsl`] gives `variant`'s constant.
pub(crate) fn enum_position_constant<E: EnumValueBridge>(prefix: &str, variant: E) -> String {
    format!("{prefix}_{}", variant.label().to_uppercase())
}
