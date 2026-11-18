//! The compiler's entry point, and the signature check a gated container's
//! body goes through.

use crate::callee::ForwardsRoles;
use crate::data_graph::{DataNode, ErasedDataNode};
use crate::ir::{IrGraph, codegen};
use runtime::operations::prelude::{DataType, Module};
use slots::RoleScope;
use tasks::TaskContext;
use utils::{Error, Result, internal_error};

/// **The whole compiler**: expand `node`, then codegen it into the module the
/// runtime runs, `node` its entry function, and what compiled degraded. What
/// the unit calls - a scene, a gated container's body - compiles in a task of
/// its own, a child of `task`, and is linked in. See `222-Flat Module.md`.
#[tracing::instrument(skip_all)]
pub async fn compile(
    node: Box<dyn ErasedDataNode>,
    task: &TaskContext,
) -> Result<(Module, Vec<Error>)> {
    codegen(expand(node)?, task).await
}

/// The expand phase alone: `node` into a fresh `IrGraph`, its output wired to
/// the graph's, for inspecting the graph before codegen.
#[tracing::instrument(skip_all)]
pub fn expand(node: Box<dyn ErasedDataNode>) -> Result<IrGraph> {
    let mut graph = IrGraph::new();
    let outputs = node.expand_into_dyn(&mut graph)?;
    graph.set_output(outputs.output_pin()?);
    Ok(graph)
}

/// Verify a gated container's body against the signature the container needs:
/// its declared input pins are the unit's *parameters* (the container feeds one
/// per call, so they are legitimately unconnected - anything else unconnected is
/// a codegen error): `parameters`, then, when the container `forwards_roles`,
/// ones playing an inherited role. Its outputs are what the container reads
/// back.
pub(crate) fn verify_signature(
    node: &dyn DataNode,
    parameters: &[DataType],
    outputs: &[DataType],
    forwards_roles: ForwardsRoles,
) -> Result<()> {
    let pins = node.input_pins();
    let actual_parameters: Vec<DataType> = pins
        .iter()
        .take(parameters.len())
        .map(|pin| pin.data_type())
        .collect();
    if actual_parameters != parameters {
        return Err(internal_error!(
            "this container needs a body taking {parameters:?}, but the node it holds takes {actual_parameters:?}"
        ));
    }
    for pin in pins.iter().skip(parameters.len()) {
        let is_inherited = pin
            .role()
            .is_some_and(|role| role.scope() == RoleScope::Inherited);
        if forwards_roles == ForwardsRoles::No || !is_inherited {
            return Err(internal_error!(
                "this container needs a body taking {parameters:?}, but the node it holds also takes '{}'",
                pin.name()
            ));
        }
    }
    let actual_outputs: Vec<DataType> = node
        .output_pin_specs()
        .iter()
        .map(|spec| spec.data_type.clone())
        .collect();
    if actual_outputs != outputs {
        return Err(internal_error!(
            "this container needs a body returning {outputs:?}, but the node it holds returns {actual_outputs:?}"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data_graph::DataGraph;
    use crate::ir::{DtnConstant, DtnFlatColorImage};
    use crate::pin::{NodeIndex, OutputPin, OutputPinAddress, TypedAtConstruction};
    use runtime::operations::prelude::{DtyImage, DtyNumber};
    use slots::prelude::{ColorValue, NumberValue};

    /// A container's declared signature is what separates a legitimate
    /// *parameter* (fed per call) from a wrong body: the parameter list and the
    /// output list must both match exactly.
    #[test]
    fn verify_signature_checks_parameters_and_outputs() {
        // A generator: no parameters, one Image out - a switcher scene or a
        // state's initial value.
        let mut generator = DataGraph::new();
        let size = generator.render_size();
        let flat_color = {
            let mut flat_color = DtnFlatColorImage::new();
            flat_color
                .color
                .connect(generator.add_node(DtnConstant::new(ColorValue::new(1., 0., 1., 1.))));
            flat_color.size.connect(size);
            generator.add_node(flat_color)
        };
        generator.set_output(flat_color);

        assert!(verify_signature(&generator, &[], &[DataType::IMAGE], ForwardsRoles::Yes).is_ok());
        // Its render size is a parameter only a container forwarding roles fills.
        assert!(verify_signature(&generator, &[], &[DataType::IMAGE], ForwardsRoles::No).is_err());
        // Right outputs, but this container feeds a parameter the body doesn't take.
        assert!(
            verify_signature(
                &generator,
                &[DataType::BUFFER],
                &[DataType::IMAGE],
                ForwardsRoles::No
            )
            .is_err()
        );
        // Right parameters, wrong output type.
        assert!(verify_signature(&generator, &[], &[DataType::BUFFER], ForwardsRoles::No).is_err());
    }

    /// A `DataGraph` child may only read a child added before it - a forward
    /// reference is a construction bug, not a silently-dropped edge.
    #[test]
    fn a_data_graph_child_cannot_read_a_later_node() {
        let mut graph = DataGraph::new();
        let mut flat_color = DtnFlatColorImage::new();
        // An address one past the end: no node lives there yet.
        flat_color
            .size
            .connect(OutputPin::<TypedAtConstruction>::new_typed(
                OutputPinAddress::new(NodeIndex(7)),
                DataType::IMAGE_SIZE,
            ))
            .unwrap();
        graph.add_node(flat_color);

        let mut target = IrGraph::new();
        assert!(target.add_node(graph).is_err());
    }

    /// A graph output reports its producer's real data type - a Float-outputting
    /// subgraph must not pass for an Image (`try_typed` errs).
    #[test]
    fn graph_outputs_report_their_producers_data_type() {
        let mut graph = DataGraph::new();
        let constant = graph.add_node(DtnConstant::new(NumberValue(1.0)));
        graph.set_output(constant);

        assert_eq!(graph.output_pin_specs()[0].data_type, DataType::NUMBER);

        let mut parent = IrGraph::new();
        let subgraph = parent.add_node(graph).unwrap();
        let output = subgraph.output_pin().unwrap();
        assert_eq!(output.data_type(), DataType::NUMBER);
        assert!(output.try_typed::<DtyImage>().is_err());
        assert!(output.try_typed::<DtyNumber>().is_ok());
    }
}
