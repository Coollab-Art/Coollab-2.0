//! The compiler's entry point, and the signature check a gated container runs
//! against the body it holds.

use crate::data_graph::{DataNode, ErasedDataNode};
use crate::ir::{IrGraph, codegen, codegen_function};
use runtime::operations::prelude::{DataType, FunctionId, Module, ModuleBuilder};
use utils::Result;
use utils::internal_error;

/// **The whole compiler**: expand `node` into a fresh `IrGraph`, then codegen
/// that into the module the runtime runs, `node` its entry function. Each
/// *gated* container body (a switcher scene, a state's initial value, a
/// `PerChannel` body) is a compilation unit of its own (`compile_unit`), a
/// function of the module its container calls. A unit's own blackboard
/// variables travel on its function (each `DtnVariable` carries its
/// declaration), so a gated unit declares variables like any other.
/// See `135-Dtn Nodes and Compiler Phases.md`, `85-IrGraph and OpList.md` and
/// `222-Flat Module.md`.
pub fn compile(node: Box<dyn ErasedDataNode>) -> Result<Module> {
    codegen(&expand(node)?)
}

/// One gated body: compiled into a function added to `builder`, with the
/// functions it calls in turn.
pub(crate) fn compile_unit(
    node: Box<dyn ErasedDataNode>,
    builder: &mut ModuleBuilder,
) -> Result<FunctionId> {
    let function = codegen_function(&expand(node)?, builder)?;
    builder.add(function)
}

/// The **expand** phase on its own: `node` into a fresh `IrGraph`, its output
/// wired to the graph's. Callers that only want `compile` should use it instead;
/// this exists for tooling that inspects the graph between the phases (the test
/// runner's `--graph` dump).
pub fn expand(node: Box<dyn ErasedDataNode>) -> Result<IrGraph> {
    let mut graph = IrGraph::new();
    let outputs = node.expand_into_dyn(&mut graph)?;
    graph.set_output(outputs.output_pin()?);
    Ok(graph)
}

/// Verify a gated container's body against the signature the container needs:
/// its declared input pins are the unit's *parameters* (the container feeds one
/// per call, so they are legitimately unconnected - anything else unconnected is
/// a codegen error), and its outputs are what the container reads back.
pub fn verify_signature(
    node: &dyn DataNode,
    parameters: &[DataType],
    outputs: &[DataType],
) -> Result<()> {
    let actual_parameters: Vec<DataType> = node
        .input_pins()
        .iter()
        .map(|pin| pin.data_type())
        .collect();
    if actual_parameters != parameters {
        return Err(internal_error!(
            "this container needs a body taking {parameters:?}, but the node it holds takes {actual_parameters:?}"
        ));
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
    use crate::ir::{DtnConstant, DtnFlatColorImage, DtnRenderSize};
    use crate::pin::{NodeIndex, OutputPin, OutputPinAddress, TypedAtConstruction};
    use runtime::operations::prelude::{DtyFloat, DtyImage};
    use values::prelude::{ColorValue, FloatValue};

    /// A container's declared signature is what separates a legitimate
    /// *parameter* (fed per call) from a wrong body: the parameter list and the
    /// output list must both match exactly.
    #[test]
    fn verify_signature_checks_parameters_and_outputs() {
        // A generator: no parameters, one Image out - a switcher scene or a
        // state's initial value.
        let mut generator = DataGraph::new();
        let size = generator.add_node(DtnRenderSize);
        let flat_color = {
            let mut flat_color = DtnFlatColorImage::new();
            flat_color
                .color
                .connect(generator.add_node(DtnConstant::new(ColorValue::new(1., 0., 1., 1.))));
            flat_color.size.connect(size);
            generator.add_node(flat_color)
        };
        generator.set_output(flat_color);

        assert!(verify_signature(&generator, &[], &[DataType::Image]).is_ok());
        // Right outputs, but this container feeds a parameter the body doesn't take.
        assert!(verify_signature(&generator, &[DataType::Buffer], &[DataType::Image]).is_err());
        // Right parameters, wrong output type.
        assert!(verify_signature(&generator, &[], &[DataType::Buffer]).is_err());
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
                DataType::ImageSize,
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
        let constant = graph.add_node(DtnConstant::new(FloatValue(1.0)));
        graph.set_output(constant);

        assert_eq!(graph.output_pin_specs()[0].data_type, DataType::Float);

        let mut parent = IrGraph::new();
        let subgraph = parent.add_node(graph).unwrap();
        let output = subgraph.output_pin().unwrap();
        assert_eq!(output.data_type(), DataType::Float);
        assert!(output.try_typed::<DtyImage>().is_err());
        assert!(output.try_typed::<DtyFloat>().is_ok());
    }
}
