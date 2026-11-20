//! Gives the user control over the value inputs a graph doesn't drive itself.
//!
//! Compiled DataNodes expose their value inputs (ISF INPUTS, ...) as input pins
//! and never decide who feeds them - that's the caller's call: an upstream DataNode,
//! a constant, or (via these helpers) a read of an entry of the simulation's
//! value store, which the user can edit and drive with MIDI/OSC, or an input
//! of the graph itself, which its caller or driver gives. See
//! `133-ISF Inputs as Boundary Ports.md`.
//!
//! **A frontend calls these; no compiler phase may.** Reading an unwired pin as
//! "the user wants to drive this themselves" is a policy about what authoring
//! means, not a fact about the graph: to `expand`, `codegen` and `compile`, an
//! unconnected pin stays an error, full stop. These helpers live here only
//! because they are entirely generic over `dyn DataNode` - any frontend, not
//! just Coollab's, would want them. The crate boundary does not enforce the
//! rule today; a `compiler-helpers` crate would.

use crate::data_graph::{DataGraph, DataNode};
use crate::ir::DtnStoredReadDyn;
use crate::pin::OutputPin;
use runtime::operations::prelude::DtyImage;
use runtime::{EntryDeclaration, ValueKey};
use utils::Result;

/// Plug every still-unwired value input of `node` with a read of the entry
/// `key_of` gives for the pin's name, a DataNode added to `graph` - it
/// carries the entry's declaration (the pin's type, label and metadata), so
/// it reaches the function of whatever unit it lands in. Call before
/// appending `node` to the graph. Pins without metadata are left alone:
/// non-value pins (Image, Buffer, ...) never carry any, and value pins carry
/// their kind's defaults from construction unless explicitly cleared.
pub fn plug_unwired_value_inputs_with_stored_reads(
    graph: &mut DataGraph,
    node: &mut dyn DataNode,
    key_of: impl Fn(&str) -> Result<ValueKey>,
) -> Result<()> {
    for pin in node.input_pins_mut() {
        // An inherited role's pin is its caller's to fill (`DataGraph::add_node`).
        if pin.from().is_some() || pin.is_inherited() {
            continue;
        }
        let Some(metadata) = pin.metadata() else {
            continue;
        };
        let declaration = EntryDeclaration {
            data_type: pin.data_type(),
            label: pin.label().to_owned(),
            default: metadata.default_value(),
            editing_spec: metadata.clone(),
        };
        let producer = graph.add_node(DtnStoredReadDyn::new(key_of(pin.name())?, declaration));
        pin.connect(producer)?;
    }
    Ok(())
}

/// Make every still-unwired value input of `node` an input of `graph`, with
/// its metadata ([`DataGraph::forward_input`]): what a driver giving the
/// root's inputs as arguments (a test's) builds its root with. Call before
/// appending `node` to the graph. Pins without metadata are left alone, as
/// [`plug_unwired_value_inputs_with_stored_reads`] leaves them.
pub fn forward_unwired_value_inputs(graph: &mut DataGraph, node: &mut dyn DataNode) -> Result<()> {
    for pin in node.input_pins_mut() {
        if pin.from().is_none() && !pin.is_inherited() && pin.metadata().is_some() {
            graph.forward_input(pin)?;
        }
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
    use crate::ir::{IrGraph, IrNode};
    use crate::pin::{InputPin, TypedAtConstruction};
    use runtime::operations::prelude::DataType;
    use runtime::{NodeId, SceneId, StoredRead};
    use slots::prelude::*;
    use slots::{SlotId, SlotPath};

    /// Each pin's own entry, as a UiNode's unwired input is keyed.
    fn key_of(pin: &str) -> Result<ValueKey> {
        Ok(ValueKey::UnwiredNodeInput {
            scene: SceneId::from_raw(1),
            node: NodeId::new(0, 1),
            slot: SlotPath::of_slot(SlotId::new(pin)?),
        })
    }

    /// A DataNode exposing the given input pins, labeled "test node".
    fn node_with_ports(pins: impl IntoIterator<Item = InputPin<TypedAtConstruction>>) -> DataGraph {
        let mut graph = DataGraph::new();
        graph.label = Some("test node".to_owned());
        graph.parameters.extend(pins);
        graph
    }

    /// The values a graph reads, off the `DtnStoredRead` nodes the plugger
    /// added (which is where a declaration lives).
    fn declared_reads(graph: DataGraph) -> Vec<StoredRead> {
        let mut target = IrGraph::new();
        target.add_node(graph).unwrap();
        target
            .nodes
            .iter()
            .filter_map(|node| match node {
                IrNode::StoredRead(source) => Some((*source.read).clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn value_port_with_metadata_gets_a_read_with_that_metadata() {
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
        plug_unwired_value_inputs_with_stored_reads(&mut parent, &mut node, key_of).unwrap();

        assert!(
            node.input_pins()[0].from().is_some(),
            "pin should be plugged"
        );
        let read = &declared_reads(parent)[0];
        assert_eq!(read.key, key_of("amount").unwrap());
        assert_eq!(read.declaration.label, "Amount");
        assert_eq!(
            read.declaration.editing_spec,
            ValueMetadata::Number(metadata)
        );
    }

    #[test]
    fn value_port_without_explicit_metadata_is_exposed_with_its_types_defaults() {
        let mut node = node_with_ports([InputPin::new_typed("threshold", DataType::NUMBER)]);

        let mut parent = DataGraph::new();
        plug_unwired_value_inputs_with_stored_reads(&mut parent, &mut node, key_of).unwrap();

        assert!(
            node.input_pins()[0].from().is_some(),
            "pin should be plugged"
        );
        let read = &declared_reads(parent)[0];
        assert_eq!(read.declaration.label, "threshold"); // label falls back to the name
        assert!(matches!(
            read.declaration.editing_spec,
            ValueMetadata::Number(..)
        ));
    }

    /// A bare `DataType::ENUM` pin has no options (its domain is unknowable from
    /// the data type alone), so it must NOT become a stored value - codegen will
    /// error on the unplugged pin instead of the user getting an empty dropdown.
    #[test]
    fn enum_port_without_metadata_is_not_exposed() {
        let mut node = node_with_ports([InputPin::new_typed("mode", DataType::ENUM)]);

        let mut parent = DataGraph::new();
        plug_unwired_value_inputs_with_stored_reads(&mut parent, &mut node, key_of).unwrap();

        assert!(declared_reads(parent).is_empty());
        assert!(node.input_pins()[0].from().is_none());
    }

    /// A forwarded input is declared on the graph as it was on the
    /// DataNode, its default included: what a driver gives when told nothing.
    #[test]
    fn a_forwarded_value_input_keeps_its_metadata() {
        let metadata = ValueMetadata::Number(NumberMetadata {
            default: 0.25,
            ..Default::default()
        });
        let mut node = node_with_ports([
            InputPin::new_typed("amount", DataType::NUMBER).with_metadata(metadata.clone()),
            InputPin::new_typed("mode", DataType::ENUM),
        ]);

        let mut parent = DataGraph::new();
        forward_unwired_value_inputs(&mut parent, &mut node).unwrap();

        let forwarded: Vec<(&str, Option<&ValueMetadata>)> = parent
            .input_pins()
            .iter()
            .map(|pin| (pin.name(), pin.metadata()))
            .collect();
        assert_eq!(forwarded, [("amount", Some(&metadata))]);
        assert!(node.input_pins()[0].from().is_some());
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
        plug_unwired_value_inputs_with_stored_reads(&mut parent, &mut node, key_of).unwrap();

        assert!(declared_reads(parent).is_empty());
        assert!(
            node.input_pins()[0].from().is_none(),
            "image pin stays unwired"
        );
    }
}
