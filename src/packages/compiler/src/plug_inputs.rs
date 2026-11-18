//! Gives the user control over the value inputs a graph doesn't drive itself.
//!
//! Compiled nodes expose their value inputs (ISF INPUTS, ...) as input pins
//! and never decide who feeds them - that's the caller's call: an upstream node,
//! a constant, or (via this helper) a blackboard variable the user can edit /
//! drive with MIDI/OSC. See `133-ISF Inputs as Boundary Ports.md`.
//!
//! **A frontend calls these; no compiler phase may.** Reading an unwired pin as
//! "the user wants to drive this themselves" is a policy about what authoring
//! means, not a fact about the graph: to `expand`, `codegen` and `compile`, an
//! unconnected pin stays an error, full stop. These helpers live here only
//! because they are entirely generic over `dyn DataNode` - any frontend, not
//! just Coollab's, would want them. The crate boundary does not enforce the
//! rule today; a `compiler-helpers` crate would.

use crate::data_graph::{DataGraph, DataNode};
use crate::ir::DtnVariableDyn;
use crate::pin::OutputPin;
use runtime::operations::prelude::DtyImage;
use slots::RoleScope;
use utils::Result;
use variables::prelude::*;

// TODO(Variables) two nodes with the same label (every node without one shares
// `UNNAMED_SCOPE`) produce colliding variable IDs. Within one compilation unit
// codegen now catches it; across units it still reaches `Blackboard::register`'s
// debug_assert. Needs a real per-node identity, as a call's state has
// (`AuthoredId`, `229-State Across Recompiles.md`).
/// The scope a node with no label of its own gets. Every such node shares it,
/// which is the collision the TODO above is about.
const UNNAMED_SCOPE: &str = "<unnamed>";

/// The variable `plug_unwired_value_inputs_with_variables` gives a pin, from
/// the three things it is derived from: the node's label, the pin's display
/// label and the pin's name. Public because an app that *writes* one of these
/// variables - the editor, pushing the value the user set on a pin they left
/// unwired - has to name the same id, and deriving it twice is how the two
/// drift apart.
pub fn variable_id_of_unwired_pin(node_label: &str, pin_label: &str, pin_name: &str) -> VariableId {
    VariableId::stable(pin_label, node_label, pin_name)
}

/// Plug every still-unwired value input of `node` with a blackboard variable
/// node added to `graph` - the node carries the variable's declaration, so it
/// reaches the function of whatever unit it lands in. Call before appending `node`
/// to the graph. Pins without metadata are left alone: non-value pins (Image,
/// Buffer, ...) never carry any, and value pins carry their kind's defaults
/// from construction unless explicitly cleared.
pub fn plug_unwired_value_inputs_with_variables(
    graph: &mut DataGraph,
    node: &mut dyn DataNode,
) -> Result<()> {
    let scope = node.label().unwrap_or(UNNAMED_SCOPE).to_owned();
    for pin in node.input_pins_mut() {
        // An inherited role's pin is its caller's to fill (`DataGraph::add_node`).
        let is_inherited = pin
            .role()
            .is_some_and(|role| role.scope() == RoleScope::Inherited);
        if pin.from().is_some() || is_inherited {
            continue;
        }
        let Some(metadata) = pin.metadata() else {
            continue;
        };
        let value = metadata.with_default_value();
        let label = pin.label().to_owned();
        let variable_id = variable_id_of_unwired_pin(&scope, &label, pin.name());
        let producer = graph.add_node(DtnVariableDyn::declared(
            variable_id,
            pin.data_type(),
            NamedVariable { name: label, value },
        ));
        pin.connect(producer)?;
    }
    Ok(())
}

/// Plug every still-unwired image input of `node` with a producer that
/// `make_producer` adds to `graph`. Called once per such pin, with that pin's
/// name, so each can be fed differently. Two pins asking for the same thing get
/// two producers; collapsing those is the optimize phase's job, not this one's.
/// See `161-ISF Transition Tests.md` and `148-Load Image Split.md`.
pub fn plug_unwired_image_inputs_with(
    graph: &mut DataGraph,
    node: &mut dyn DataNode,
    mut make_producer: impl FnMut(&mut DataGraph, &str) -> OutputPin<DtyImage>,
) -> Result<()> {
    for pin in node.input_pins_mut() {
        if pin.data_type().is_image() && pin.from().is_none() {
            let producer = make_producer(graph, pin.name());
            pin.connect(producer)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{IrGraph, IrNode, VariableOrigin};
    use crate::pin::{InputPin, TypedAtConstruction};
    use runtime::operations::prelude::DataType;
    use slots::prelude::*;

    /// A node exposing the given input pins, labeled "test node".
    fn node_with_ports(pins: impl IntoIterator<Item = InputPin<TypedAtConstruction>>) -> DataGraph {
        let mut graph = DataGraph::new();
        graph.label = Some("test node".to_owned());
        graph.parameters.extend(pins);
        graph
    }

    /// The variables a graph declares, read off the `DtnVariable` nodes the
    /// plugger added (which is where a declaration lives).
    fn declared_variables(graph: DataGraph) -> Vec<(VariableId, NamedVariable)> {
        let mut target = IrGraph::new();
        target.add_node(graph).unwrap();
        target
            .nodes
            .iter()
            .filter_map(|node| match node {
                IrNode::Variable(source) => match &source.origin {
                    VariableOrigin::Declared(variable) => {
                        Some((source.id.clone(), (**variable).clone()))
                    }
                    VariableOrigin::Ambient => None,
                },
                _ => None,
            })
            .collect()
    }

    #[test]
    fn value_port_with_metadata_gets_a_variable_with_that_metadata() {
        let metadata = NumberMetadata {
            default: 0.25,
            min: Some(-1.0),
            max: Some(2.0),
            ..Default::default()
        };
        let mut node = node_with_ports([InputPin::new_typed("amount", DataType::NUMBER)
            .with_label("Amount")
            .with_metadata(ValueMetadata::Number(metadata.clone()))]);

        let mut parent = DataGraph::new();
        plug_unwired_value_inputs_with_variables(&mut parent, &mut node).unwrap();

        assert!(
            node.input_pins()[0].from().is_some(),
            "pin should be plugged"
        );
        let (id, variable) = &declared_variables(parent)[0];
        assert_eq!(variable.name, "Amount");
        assert!(id.as_str().starts_with("Amount@"));
        assert_eq!(
            variable.value,
            ValueWithMetadata::Number(NumberValue(0.25), metadata)
        );
    }

    #[test]
    fn value_port_without_explicit_metadata_is_exposed_with_its_types_defaults() {
        let mut node = node_with_ports([InputPin::new_typed("threshold", DataType::NUMBER)]);

        let mut parent = DataGraph::new();
        plug_unwired_value_inputs_with_variables(&mut parent, &mut node).unwrap();

        assert!(
            node.input_pins()[0].from().is_some(),
            "pin should be plugged"
        );
        let (_, variable) = &declared_variables(parent)[0];
        assert_eq!(variable.name, "threshold"); // label falls back to the name
        assert!(matches!(variable.value, ValueWithMetadata::Number(..)));
    }

    /// A bare `DataType::ENUM` pin has no options (its domain is unknowable from
    /// the data type alone), so it must NOT become a variable - codegen will
    /// error on the unplugged pin instead of the user getting an empty dropdown.
    #[test]
    fn enum_port_without_metadata_is_not_exposed() {
        let mut node = node_with_ports([InputPin::new_typed("mode", DataType::ENUM)]);

        let mut parent = DataGraph::new();
        plug_unwired_value_inputs_with_variables(&mut parent, &mut node).unwrap();

        assert!(declared_variables(parent).is_empty());
        assert!(node.input_pins()[0].from().is_none());
    }

    /// The factory sees each unwired image pin's name, so a caller can feed
    /// a transition's two images different pictures.
    #[test]
    fn each_image_pin_gets_the_producer_its_name_asks_for() {
        let mut node = {
            let mut graph = DataGraph::new();
            graph.add_parameter::<DtyImage>("first");
            graph.add_parameter::<DtyImage>("second");
            graph
        };

        let mut parent = DataGraph::new();
        let mut names_seen = Vec::new();
        plug_unwired_image_inputs_with(&mut parent, &mut node, |parent, pin_name| {
            names_seen.push(pin_name.to_owned());
            parent.add_parameter::<DtyImage>(format!("for_{pin_name}"))
        })
        .unwrap();

        assert_eq!(names_seen, ["first", "second"]);
        let pins = node.input_pins();
        assert!(pins[0].from().is_some() && pins[1].from().is_some());
        assert_ne!(
            pins[0].from(),
            pins[1].from(),
            "each pin should get its own producer"
        );
    }

    #[test]
    fn wired_and_image_pins_are_left_alone() {
        // An unwired image port and an already-wired value port.
        let mut node = {
            let mut graph = DataGraph::new();
            graph.add_parameter::<DtyImage>("image");
            let constant = graph.add_node(crate::ir::DtnConstant::new(NumberValue(1.0)));
            graph
                .parameters
                .push(InputPin::new_connected("wired", constant));
            graph
        };

        let mut parent = DataGraph::new();
        plug_unwired_value_inputs_with_variables(&mut parent, &mut node).unwrap();

        assert!(declared_variables(parent).is_empty());
        assert!(
            node.input_pins()[0].from().is_none(),
            "image pin stays unwired"
        );
    }
}
