//! Gives the user control over the value inputs a graph doesn't drive itself.
//!
//! Compiled HirNodes expose their value inputs (ISF INPUTS, ...) as input pins
//! and never decide who feeds them - that's the caller's call: an upstream HirNode,
//! or (via these helpers) a constant at the pin's default, a read of an entry of the simulation's
//! value store, which the user can edit and drive with MIDI/OSC, or an input
//! of the graph itself, which its caller or driver gives. See
//! `133-ISF Inputs as Boundary Ports.md`.
//!
//! **A frontend calls these; no compiler phase may.** Reading an unwired pin as
//! "the user wants to drive this themselves" is a policy about what authoring
//! means, not a fact about the graph: to `expand`, `codegen` and `compile`, an
//! unconnected pin stays an error, full stop. These helpers live here only
//! because they are entirely generic over `dyn InputPinGroup` - any frontend, not
//! just Coollab's, would want them. The crate boundary does not enforce the
//! rule today; a `compiler-helpers` crate would.

use crate::hir_graph::HirGraph;
use crate::ir::HirConstantDyn;
use crate::pin::{InputPinGroup, IntoOutputPin, PinType};
use runtime::{EntryDeclaration, ValueKey};
use slots::prelude::Value;
use utils::{OptionExt, Result};

/// Plug every still-unwired value input of `node` with a read of the entry
/// `key_of` gives for the pin's name, `graph`'s ([`HirGraph::stored_read`]),
/// starting at the value `key_of` gives with it, else at the pin's default -
/// it carries the entry's declaration (the pin's type, label and default), so
/// it reaches the function of whatever unit it lands in. Call before
/// appending `node` to the graph. Pins without a default are left alone:
/// non-value pins (Image, Buffer, ...) never carry one, and value pins carry
/// their ValueType's from construction unless explicitly cleared.
pub fn plug_unwired_value_inputs_with_stored_reads(
    graph: &mut HirGraph,
    node: &mut dyn InputPinGroup,
    key_of: impl Fn(&str) -> Result<(ValueKey, Option<Value>)>,
) -> Result<()> {
    for pin in node.input_pins_mut() {
        // An inherited role's pin is its caller's to fill (`HirGraph::add_node`).
        if pin.from().is_some() || pin.is_inherited() {
            continue;
        }
        let Some(default) = pin.default_value() else {
            continue;
        };
        let (key, declared) = key_of(pin.name())?;
        // A ValueFunction input of a single value reads it as a constant function of it: one
        // uniform, so editing it never recompiles.
        let declaration = EntryDeclaration {
            data_type: (pin.pin_type().single_value_data()).with_internal_context(|| {
                format!(
                    "storing the value of the input '{}', a function of something",
                    pin.name()
                )
            })?,
            label: pin.label().to_owned(),
            default: declared.unwrap_or_else(|| default.clone()),
        };
        let producer = graph.stored_read(key, declaration)?;
        pin.connect(producer)?;
    }
    Ok(())
}

/// Make every still-unwired value input of `node` an input of `graph`, with
/// its default and editing spec ([`HirGraph::forward_input`]): what a
/// driver giving the root's inputs as arguments (a test's) builds its root
/// with. Call before appending `node` to the graph. Pins without a default
/// are left alone, as [`plug_unwired_value_inputs_with_stored_reads`] leaves
/// them.
pub fn forward_unwired_value_inputs(
    graph: &mut HirGraph,
    node: &mut dyn InputPinGroup,
) -> Result<()> {
    for pin in node.input_pins_mut() {
        if pin.from().is_none() && !pin.is_inherited() && pin.default_value().is_some() {
            graph.forward_input(pin)?;
        }
    }
    Ok(())
}

/// Plug every still-unwired value input of `node` with a constant at its
/// default, a HirNode added to `graph`: for a caller nothing edits, which
/// wants each input it leaves alone at the value its HirNode suggests. Call
/// before appending `node` to the graph. Pins without a default are left
/// alone, as [`plug_unwired_value_inputs_with_stored_reads`] leaves them.
pub fn plug_unwired_value_inputs_with_constants(
    graph: &mut HirGraph,
    node: &mut dyn InputPinGroup,
) -> Result<()> {
    for pin in node.input_pins_mut() {
        if pin.from().is_some() || pin.is_inherited() {
            continue;
        }
        let Some(default) = pin.default_value() else {
            continue;
        };
        let constant = graph.add_node(HirConstantDyn::new(default.clone()));
        pin.connect(constant)?;
    }
    Ok(())
}

/// Plug every still-unwired image input of `node`, and every input taking an image of colours as a
/// function (`slots::LeafType::is_image_function`: an ISF's image read as a function), with a
/// producer that
/// `make_producer` adds to `graph`. Called once per such pin, with that pin's
/// name, so each can be fed differently. Two pins asking for the same thing get
/// two producers; collapsing those is the optimize phase's job, not this one's.
/// See `161-ISF Transition Tests.md` and `148-Load Image Split.md`.
pub fn plug_unwired_image_inputs_with<Producer: IntoOutputPin>(
    graph: &mut HirGraph,
    node: &mut dyn InputPinGroup,
    mut make_producer: impl FnMut(&mut HirGraph, &str) -> Producer,
) -> Result<()> {
    for pin in node.input_pins_mut() {
        let takes_an_image = match pin.pin_type() {
            PinType::Data(data_type) => data_type.is_image(),
            PinType::ValueFunction(function) => function.leaf_type().is_image_function(),
        };
        if takes_an_image && pin.from().is_none() {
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
    use runtime::operations::prelude::{DataType, DtyColorImage};
    use runtime::{NodeId, SceneId, StoredRead};
    use slots::prelude::*;
    use slots::{Encoding, Form, SlotId, SlotPath};

    fn at_its_default(pin: &str) -> Result<(ValueKey, Option<Value>)> {
        Ok((key_of(pin)?, None))
    }

    /// Each pin's own entry, as a UiNode's unwired input is keyed.
    fn key_of(pin: &str) -> Result<ValueKey> {
        Ok(ValueKey::UnwiredNodeInput {
            scene: SceneId::from_raw(1),
            node: NodeId::new(0, 1),
            slot: SlotPath::of_slot(SlotId::new(pin)?),
        })
    }

    /// A HirNode exposing the given input pins, labeled "test node".
    fn node_with_ports(pins: impl IntoIterator<Item = InputPin<TypedAtConstruction>>) -> HirGraph {
        let mut graph = HirGraph::new();
        graph.label = Some("test node".to_owned());
        graph.parameters.extend(pins);
        graph
    }

    /// The values a graph reads, off the `HirStoredReadDyn` HirNodes the plugger
    /// added (which is where a declaration lives).
    fn declared_reads(graph: HirGraph) -> Vec<StoredRead> {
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
    fn value_port_with_a_default_gets_a_read_at_that_default() {
        let default = Value::Number(NumberValue(0.25));
        let mut node = node_with_ports([InputPin::new_typed("amount", DataType::NUMBER)
            .with_label("Amount")
            .with_default(default.clone())]);

        let mut parent = HirGraph::new();
        plug_unwired_value_inputs_with_stored_reads(&mut parent, &mut node, at_its_default)
            .unwrap();

        assert!(
            node.input_pins()[0].from().is_some(),
            "pin should be plugged"
        );
        let read = &declared_reads(parent)[0];
        assert_eq!(read.key, key_of("amount").unwrap());
        assert_eq!(read.declaration.label, "Amount");
        assert_eq!(read.declaration.default, default);
    }

    #[test]
    fn value_port_without_explicit_default_is_exposed_with_its_types() {
        let mut node = node_with_ports([InputPin::new_typed("threshold", DataType::NUMBER)]);

        let mut parent = HirGraph::new();
        plug_unwired_value_inputs_with_stored_reads(&mut parent, &mut node, at_its_default)
            .unwrap();

        assert!(
            node.input_pins()[0].from().is_some(),
            "pin should be plugged"
        );
        let read = &declared_reads(parent)[0];
        assert_eq!(read.declaration.label, "threshold"); // label falls back to the name
        assert!(matches!(read.declaration.default, Value::Number(..)));
    }

    /// A ValueFunction input of a single value reads its value from the store, as the single
    /// value it is: a uniform, so editing it never recompiles. One of a function of a position
    /// has no value to edit.
    #[test]
    fn a_function_input_of_a_single_value_gets_a_read_of_its_value() {
        use crate::ir::ValueFunctionType;
        let number = |form| {
            ValueFunctionType {
                encoding: Encoding::Number.into(),
                form,
            }
            .pin_type()
        };
        let mut node = node_with_ports([
            InputPin::new_typed("radius", number(Form::Value)),
            InputPin::new_typed("shape", number(Form::FUNCTION_OF_A_POSITION_2D)),
        ]);

        let mut parent = HirGraph::new();
        plug_unwired_value_inputs_with_stored_reads(&mut parent, &mut node, at_its_default)
            .unwrap();

        let plugged: Vec<bool> = (node.input_pins().iter())
            .map(|pin| pin.from().is_some())
            .collect();
        assert_eq!(plugged, [true, false]);
        assert_eq!(
            declared_reads(parent)[0].declaration.data_type,
            DataType::NUMBER
        );
    }

    /// A bare `DataType::ENUM` pin has no options (its domain is unknowable from
    /// the data type alone), so it must NOT become a stored value - codegen will
    /// error on the unplugged pin instead of the user getting an empty dropdown.
    #[test]
    fn enum_port_without_default_is_not_exposed() {
        let mut node = node_with_ports([InputPin::new_typed("mode", DataType::ENUM)]);

        let mut parent = HirGraph::new();
        plug_unwired_value_inputs_with_stored_reads(&mut parent, &mut node, at_its_default)
            .unwrap();

        assert!(declared_reads(parent).is_empty());
        assert!(node.input_pins()[0].from().is_none());
    }

    /// A forwarded input is declared on the graph as it was on the
    /// HirNode, its default included: what a driver gives when told nothing.
    #[test]
    fn a_forwarded_value_input_keeps_its_default() {
        let default = Value::Number(NumberValue(0.25));
        let mut node = node_with_ports([
            InputPin::new_typed("amount", DataType::NUMBER).with_default(default.clone()),
            InputPin::new_typed("mode", DataType::ENUM),
        ]);

        let mut parent = HirGraph::new();
        forward_unwired_value_inputs(&mut parent, &mut node).unwrap();

        let forwarded: Vec<(&str, Option<&Value>)> = parent
            .input_pins()
            .iter()
            .map(|pin| (pin.name(), pin.default_value()))
            .collect();
        assert_eq!(forwarded, [("amount", Some(&default))]);
        assert!(node.input_pins()[0].from().is_some());
    }

    /// A pin with a default gets a constant; a bare enum has none to give,
    /// and an image never carries one.
    #[test]
    fn only_a_value_input_with_a_default_gets_a_constant() {
        let mut node = node_with_ports([
            InputPin::new_typed("amount", DataType::NUMBER),
            InputPin::new_typed("mode", DataType::ENUM),
        ]);
        node.add_parameter::<DtyColorImage>("image");

        let mut parent = HirGraph::new();
        plug_unwired_value_inputs_with_constants(&mut parent, &mut node).unwrap();

        let plugged: Vec<bool> = (node.input_pins().iter())
            .map(|pin| pin.from().is_some())
            .collect();
        assert_eq!(plugged, [true, false, false]);
    }

    /// The factory sees each unwired image pin's name, so a caller can feed
    /// a transition's two images different pictures.
    #[test]
    fn each_image_pin_gets_the_producer_its_name_asks_for() {
        let mut node = {
            let mut graph = HirGraph::new();
            graph.add_parameter::<DtyColorImage>("first");
            graph.add_parameter::<DtyColorImage>("second");
            graph
        };

        let mut parent = HirGraph::new();
        let mut names_seen = Vec::new();
        plug_unwired_image_inputs_with(&mut parent, &mut node, |parent, pin_name| {
            names_seen.push(pin_name.to_owned());
            parent.add_parameter::<DtyColorImage>(format!("for_{pin_name}"))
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
            let mut graph = HirGraph::new();
            graph.add_parameter::<DtyColorImage>("image");
            let constant = graph.add_node(crate::ir::HirConstant::new(NumberValue(1.0)));
            graph.parameters.push(InputPin::new_connected(
                "wired",
                constant,
                slots::AcceptedEncodings::Any,
            ));
            graph
        };

        let mut parent = HirGraph::new();
        plug_unwired_value_inputs_with_stored_reads(&mut parent, &mut node, at_its_default)
            .unwrap();

        assert!(declared_reads(parent).is_empty());
        assert!(
            node.input_pins()[0].from().is_none(),
            "image pin stays unwired"
        );
    }
}
