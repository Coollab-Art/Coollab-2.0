use crate::ir::{IrGraph, IrNode, output_spec};
use crate::pin::InputPinGroup;
use runtime::operations::prelude::DataType;
use utils::{Result, internal_error, unsupported_error};

/// A ValueFunction never crosses a compilation unit, and once expanded, only another
/// `HirValueFunction` reads one: each consumer spliced what it reads into its own shader as it
/// expanded. So codegen meets no ValueFunction but the `HirValueFunction`s no operation reads.
pub(crate) fn verify_value_functions_stay_in_their_unit(graph: &IrGraph) -> Result<()> {
    for output in &graph.outputs {
        if let DataType::ValueFunction(_) = &output.data_type {
            return Err(unsupported_error!(
                "the output '{}' is a {}, which a function returns only once baked",
                output.name,
                output.data_type
            ));
        }
    }
    for node in &graph.nodes {
        if let IrNode::Parameter(parameter) = node
            && let DataType::ValueFunction(_) = &parameter.data_type
        {
            return Err(unsupported_error!(
                "the parameter {} is a {}, which a function takes from no call",
                parameter.index,
                parameter.data_type
            ));
        }
        if let IrNode::ValueFunction(_) = node {
            continue;
        }
        for pin in node.input_pins() {
            let Some(from) = pin.from() else {
                continue;
            };
            let data_type = output_spec(&graph.nodes, from)?.data_type;
            if let DataType::ValueFunction(_) = data_type {
                return Err(internal_error!(
                    "the input `{}` of a {} reads a {data_type} once expanded, which only a ValueFunction calls",
                    pin.name(),
                    <&'static str>::from(node)
                ));
            }
        }
    }
    Ok(())
}
