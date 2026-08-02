//! Gives the user control over the value inputs a graph doesn't drive itself.
//!
//! Compiled nodes expose their value inputs (ISF INPUTS, ...) as boundary ports
//! and never decide who feeds them - that's the caller's call: an upstream node,
//! a constant, or (via this helper) a blackboard variable the user can edit /
//! drive with MIDI/OSC. See `133-ISF Inputs as Boundary Ports.md`.

use compiler_backend::ir::{
    InputPinView, IrConstructionCtx, IrNode, IrNodeView, IrnGraph, OutputPin,
};
use runtime::operations::prelude::{DataType, DtyImage};
use utils::Result;
use variables::prelude::*;

/// Plug every still-unwired value input of `node` with a blackboard variable
/// added to `graph`, registered into `ctx`. Call before `graph.add_node(node)`.
/// Pins without metadata are left alone: non-value pins (Image, Buffer, ...)
/// never carry any, and value pins carry their kind's defaults from
/// construction unless explicitly cleared.
// TODO(Variables) two nodes with the same label (e.g. two layers using the same
// ISF file) produce colliding variable IDs - `Blackboard::register` debug_asserts.
pub fn plug_unwired_value_inputs_with_variables(
    graph: &mut IrnGraph,
    node: &mut IrNode,
    ctx: &mut IrConstructionCtx,
) -> Result<()> {
    let scope = node.label().unwrap_or("<unnamed>").to_owned();
    for pin in node.input_pins_mut() {
        if pin.from().is_some() {
            continue;
        }
        let Some(metadata) = pin.metadata() else {
            continue;
        };
        let value = metadata.with_default_value();
        let label = pin.label().to_owned();
        let variable_id = VariableId::stable(&label, &scope, pin.name());
        let producer = graph.add_variable_node(variable_id.clone(), pin.data_type());
        pin.connect(producer)?;
        ctx.register_variable(variable_id, NamedVariable { name: label, value });
    }
    Ok(())
}

/// Plug every still-unwired image input of `node` with one shared producer that
/// `make_producer` adds to `graph` - called lazily, only when at least one such
/// pin exists (e.g. the linker's magenta debug fallback, the test harness's
/// shared test image).
pub fn plug_unwired_image_inputs_with(
    graph: &mut IrnGraph,
    node: &mut IrNode,
    make_producer: impl FnOnce(&mut IrnGraph) -> OutputPin<DtyImage>,
) -> Result<()> {
    let is_unwired_image =
        |pin: &&dyn InputPinView| pin.data_type() == DataType::Image && pin.from().is_none();
    if !node.input_pins().iter().any(is_unwired_image) {
        return Ok(());
    }
    let producer = make_producer(graph);
    for pin in node.input_pins_mut() {
        if pin.data_type() == DataType::Image && pin.from().is_none() {
            pin.connect(producer)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use compiler_backend::ir::{InputPin, IntoIrNode, IrnGraph, TypedAtConstruction};
    use values::prelude::*;

    /// A node (a nested graph) exposing the given boundary input pins, labeled "test node".
    fn node_with_ports(pins: impl IntoIterator<Item = InputPin<TypedAtConstruction>>) -> IrNode {
        let mut graph = IrnGraph::new();
        graph.label = Some("test node".to_owned());
        for pin in pins {
            graph.add_boundary_input_dyn(pin);
        }
        graph.into_node()
    }

    #[test]
    fn value_port_with_metadata_gets_a_variable_with_that_metadata() {
        let metadata = ValueMetadata::Float(FloatMetadata {
            default: 0.25,
            min: Some(-1.0),
            max: Some(2.0),
            ..Default::default()
        });
        let mut node = node_with_ports([InputPin::new_typed("amount", DataType::Float)
            .with_label("Amount")
            .with_metadata(metadata)]);

        let mut parent = IrnGraph::new();
        let mut ctx = IrConstructionCtx::default();
        plug_unwired_value_inputs_with_variables(&mut parent, &mut node, &mut ctx).unwrap();

        assert!(
            node.input_pins()[0].from().is_some(),
            "pin should be plugged"
        );
        let (id, variable) = &ctx.variables()[0];
        assert_eq!(variable.name, "Amount");
        assert!(id.as_str().starts_with("Amount@"));
        let ValueWithMetadata::Float(value, metadata) = &variable.value else {
            panic!("expected a Float variable");
        };
        assert_eq!(value.0, 0.25);
        assert_eq!(metadata.min, Some(-1.0));
        assert_eq!(metadata.max, Some(2.0));
    }

    #[test]
    fn value_port_without_explicit_metadata_is_exposed_with_its_types_defaults() {
        let mut node = node_with_ports([InputPin::new_typed("threshold", DataType::Float)]);

        let mut parent = IrnGraph::new();
        let mut ctx = IrConstructionCtx::default();
        plug_unwired_value_inputs_with_variables(&mut parent, &mut node, &mut ctx).unwrap();

        assert!(
            node.input_pins()[0].from().is_some(),
            "pin should be plugged"
        );
        let (_, variable) = &ctx.variables()[0];
        assert_eq!(variable.name, "threshold"); // label falls back to the name
        assert!(matches!(variable.value, ValueWithMetadata::Float(..)));
    }

    /// A bare `DataType::Enum` pin has no options (its domain is unknowable from
    /// the data type alone), so it must NOT become a variable - lowering will
    /// error on the unplugged pin instead of the user getting an empty dropdown.
    #[test]
    fn enum_port_without_metadata_is_not_exposed() {
        let mut node = node_with_ports([InputPin::new_typed("mode", DataType::Enum)]);

        let mut parent = IrnGraph::new();
        let mut ctx = IrConstructionCtx::default();
        plug_unwired_value_inputs_with_variables(&mut parent, &mut node, &mut ctx).unwrap();

        assert!(ctx.variables().is_empty());
        assert!(node.input_pins()[0].from().is_none());
    }

    #[test]
    fn wired_and_image_pins_are_left_alone() {
        let mut node = {
            let mut graph = IrnGraph::new();
            graph.add_boundary_input::<DtyImage>("inputImage");
            let wired = InputPin::new_connected(
                "wired",
                graph.add_node_constant(FloatValue(1.0)).output_pin(),
            );
            graph.inputs.push(wired);
            graph.into_node()
        };

        let mut parent = IrnGraph::new();
        let mut ctx = IrConstructionCtx::default();
        plug_unwired_value_inputs_with_variables(&mut parent, &mut node, &mut ctx).unwrap();

        assert!(ctx.variables().is_empty());
        assert!(
            node.input_pins()[0].from().is_none(),
            "image pin stays unwired"
        );
    }
}
