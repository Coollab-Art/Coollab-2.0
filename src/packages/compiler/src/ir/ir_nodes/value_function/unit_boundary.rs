use crate::ir::{IrGraph, IrNode, output_spec};
use crate::pin::{InputPinGroup, PinType};
use utils::{Result, internal_error};

/// A ValueFunction never crosses a compilation unit, and once expanded and baked
/// (`insert_bakes`), only a `HirValueFunction` reads one: each consumer spliced what it reads into
/// its own shader as it expanded. So codegen meets no ValueFunction but the `HirValueFunction`s
/// no operation reads.
pub(crate) fn verify_value_functions_stay_in_their_unit(graph: &IrGraph) -> Result<()> {
    for output in &graph.outputs {
        let pin_type = output_spec(&graph.nodes, output.from)?.pin_type;
        if let PinType::ValueFunction(_) = pin_type {
            return Err(internal_error!(
                "the output '{}' is still a {pin_type} at codegen: a function returned crosses its call as code, or is baked",
                output.name,
            ));
        }
    }
    for node in &graph.nodes {
        if let IrNode::Parameter(parameter) = node
            && let PinType::ValueFunction(_) = &parameter.pin_type
        {
            return Err(internal_error!(
                "the parameter {} is still a {} at codegen: a function passed to a call crosses it as code and captures",
                parameter.index,
                parameter.pin_type
            ));
        }
        if let IrNode::ValueFunction(_) = node {
            continue;
        }
        for pin in node.input_pins() {
            let Some(from) = pin.from() else {
                continue;
            };
            let pin_type = output_spec(&graph.nodes, from)?.pin_type;
            if let PinType::ValueFunction(_) = pin_type {
                return Err(internal_error!(
                    "the input `{}` of {} reads a {pin_type} once expanded, which only a ValueFunction calls",
                    pin.name(),
                    node.display_name()
                ));
            }
        }
    }
    Ok(())
}
