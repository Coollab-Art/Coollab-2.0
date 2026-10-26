//! The one way the document changes. An `Edit` is atomic - it does one thing
//! to the graph - and applying it hands back the edit that undoes it, so the
//! undo history is a list of these and nothing else. Commands decompose what
//! the user asked for into edits; see `command` and `177-Command and Edit.md`.

use super::{Document, GraphNode, NodeId};
use egui::Pos2;
use egui_noodle::{Connected, InputId, Wire};
use utils::{Result, internal_error};
use values::prelude::Value;

/// An atomic, invertible change to the document. Seven primitives, kept few:
/// every extra variant is one more inverse to get wrong. Anything a command
/// wants to do to the model is a sequence of these.
///
/// The preconditions are the command's to meet, and breaking one is a bug in
/// the command, reported as an internal error rather than silently fixed up:
/// a node is removed only once its wires are gone, and a wire is added into an
/// input only once the input is free - every input holds one wire in Coollab,
/// and the graph itself does not know that, so it is checked here.
#[derive(Clone, Debug)]
pub enum Edit {
    /// The node arrives isolated: its wires are separate edits.
    AddNode {
        id: NodeId,
        payload: GraphNode,
        pos: Pos2,
    },
    /// The node must be isolated.
    RemoveNode(NodeId),
    /// The wire's input must be free.
    AddWire(Wire<NodeId>),
    RemoveWire(Wire<NodeId>),
    /// Absolute, not a delta - which is what lets consecutive moves of one
    /// node coalesce by keeping the oldest inverse. See `History`.
    MoveNode {
        id: NodeId,
        to: Pos2,
    },
    /// Replaces what the node is - everything stored in it besides its
    /// position and the values set on its pins, which it keeps: those change
    /// through `SetPinValue` only. One variant covers every payload field,
    /// present and future, at the cost of cloning the payload.
    SetPayload {
        id: NodeId,
        payload: GraphNode,
    },
    /// The value of one of the node's pins; `None` puts it back to its
    /// default. Rebuilds nothing: a pin value is not part of what the node is
    /// instantiated from. Whether the value fits the pin is the command's to
    /// check - after a reload the pin may be gone while the value stays.
    SetPinValue {
        id: NodeId,
        input: InputId,
        value: Option<Value>,
    },
}

impl Edit {
    /// Applies the edit and returns the one that undoes it.
    pub fn apply(self, document: &mut Document) -> Result<Edit> {
        let graph = &mut document.graph;
        match self {
            Edit::AddNode { id, payload, pos } => {
                graph.add_node(id, payload, pos).map_err(|_| {
                    internal_error!("adding node {id}, which the graph already holds")
                })?;
                Ok(Edit::RemoveNode(id))
            }
            Edit::RemoveNode(id) => {
                if graph
                    .wires()
                    .iter()
                    .any(|wire| wire.from.node == id || wire.to.node == id)
                {
                    return Err(internal_error!(
                        "removing node {id} while wires still touch it - the command must remove them first"
                    ));
                }
                let removed = graph.remove_node(id).ok_or_else(|| {
                    internal_error!("removing node {id}, which is not in the graph")
                })?;
                Ok(Edit::AddNode {
                    id,
                    payload: removed.node.payload,
                    pos: removed.node.pos,
                })
            }
            Edit::AddWire(wire) => {
                if graph.sources_of(wire.to).next().is_some() {
                    return Err(internal_error!(
                        "wiring into an input of node {} that already holds a wire - the command must remove it first",
                        wire.to.node
                    ));
                }
                match graph.connect(wire) {
                    Ok(Connected::New) => Ok(Edit::RemoveWire(wire)),
                    Ok(Connected::AlreadyExisted) => Err(internal_error!(
                        "adding a wire that is already there - the command should have checked"
                    )),
                    Err(unknown) => Err(internal_error!(
                        "wiring to node {}, which is not in the graph",
                        unknown.0
                    )),
                }
            }
            Edit::RemoveWire(wire) => {
                if !graph.disconnect(wire) {
                    return Err(internal_error!(
                        "removing a wire from node {} to node {} that is not there",
                        wire.from.node,
                        wire.to.node
                    ));
                }
                Ok(Edit::AddWire(wire))
            }
            Edit::MoveNode { id, to } => {
                let previous = graph.set_pos(id, to).ok_or_else(|| {
                    internal_error!("moving node {id}, which is not in the graph")
                })?;
                Ok(Edit::MoveNode { id, to: previous })
            }
            Edit::SetPayload { id, mut payload } => {
                let node = graph.node_mut(id).ok_or_else(|| {
                    internal_error!("editing node {id}, which is not in the graph")
                })?;
                payload.pin_values = std::mem::take(&mut node.payload.pin_values);
                let previous = std::mem::replace(&mut node.payload, payload);
                Ok(Edit::SetPayload {
                    id,
                    payload: previous,
                })
            }
            Edit::SetPinValue { id, input, value } => {
                let node = graph.node_mut(id).ok_or_else(|| {
                    internal_error!("setting a pin value on node {id}, which is not in the graph")
                })?;
                let previous = node.payload.replace_pin_value(input, value);
                Ok(Edit::SetPinValue {
                    id,
                    input,
                    value: previous,
                })
            }
        }
    }

    /// Whether two edits set the same property of the same node, so that in a
    /// coalesced history entry the older one can stand for both. Only true
    /// for edits that set an absolute value - a relative edit would need its
    /// own fold instead of being dropped.
    pub fn overwrites(&self, other: &Edit) -> bool {
        match (self, other) {
            (Edit::MoveNode { id: a, .. }, Edit::MoveNode { id: b, .. }) => a == b,
            (Edit::SetPayload { id: a, .. }, Edit::SetPayload { id: b, .. }) => a == b,
            (
                Edit::SetPinValue {
                    id: a,
                    input: input_a,
                    ..
                },
                Edit::SetPinValue {
                    id: b,
                    input: input_b,
                    ..
                },
            ) => a == b && input_a == input_b,
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::test_support::*;
    use crate::document::{AuthoredNode, NodeIdMinter, input_id};
    use std::collections::BTreeSet;
    use values::prelude::FloatValue;

    /// What the round-trip tests compare: the wires, and where every node is,
    /// what it is and the values set on its pins.
    type Shape = (BTreeSet<Wire<NodeId>>, Vec<(NodeId, Pos2, String, String)>);

    fn shape(document: &Document) -> Shape {
        (
            document.graph().wires().iter().copied().collect(),
            document
                .graph()
                .nodes()
                .map(|(id, node)| {
                    let what = match node.payload.authored() {
                        AuthoredNode::Classical(classical) => classical.definition.name.clone(),
                        AuthoredNode::Switcher(_) => "switcher".to_owned(),
                    };
                    let pin_values = format!("{:?}", node.payload.pin_values());
                    (id, node.pos, what, pin_values)
                })
                .collect(),
        )
    }

    /// `apply` is an involution: undoing then redoing lands exactly where the
    /// edit did, twice round, for every primitive.
    #[test]
    fn every_edit_round_trips_through_its_inverse() {
        let mut minter = NodeIdMinter::new().unwrap();
        let mut document = Document::new();
        let a = place(&mut document, &mut minter, "generator.fs");
        let b = place(&mut document, &mut minter, "post.fs");
        let c = minter.mint();
        let edits = [
            Edit::AddNode {
                id: c,
                payload: classical("generator.fs", c),
                pos: Pos2::new(50.0, 60.0),
            },
            Edit::AddWire(wire(a, b, "inputImage")),
            Edit::MoveNode {
                id: a,
                to: Pos2::new(1.0, 2.0),
            },
            Edit::SetPayload {
                id: a,
                payload: classical("post.fs", a),
            },
            // From the default to a value, then from one value to another.
            Edit::SetPinValue {
                id: b,
                input: input_id("amount"),
                value: Some(Value::Float(FloatValue(0.25))),
            },
            Edit::SetPinValue {
                id: b,
                input: input_id("amount"),
                value: Some(Value::Float(FloatValue(0.75))),
            },
            // And back to the default.
            Edit::SetPinValue {
                id: b,
                input: input_id("amount"),
                value: None,
            },
        ];
        for edit in edits {
            let before = shape(&document);
            let inverse = edit.clone().apply(&mut document).unwrap();
            let after = shape(&document);
            assert_ne!(before, after, "{edit:?} changed nothing");
            for _ in 0..2 {
                let redo = inverse.clone().apply(&mut document).unwrap();
                assert_eq!(shape(&document), before, "undoing {edit:?}");
                redo.apply(&mut document).unwrap();
                assert_eq!(shape(&document), after, "redoing {edit:?}");
            }
        }
    }

    /// A coalesced history entry keeps the oldest inverse per pin, so values
    /// set on two different pins must not stand for each other.
    #[test]
    fn a_pin_value_overwrites_only_the_same_pin_of_the_same_node() {
        let mut minter = NodeIdMinter::new().unwrap();
        let (a, b) = (minter.mint(), minter.mint());
        let set = |id, name: &str| Edit::SetPinValue {
            id,
            input: input_id(name),
            value: None,
        };
        assert!(set(a, "amount").overwrites(&set(a, "amount")));
        assert!(!set(a, "amount").overwrites(&set(a, "speed")));
        assert!(!set(a, "amount").overwrites(&set(b, "amount")));
    }

    #[test]
    fn a_removed_node_comes_back_with_its_payload_and_position() {
        let mut minter = NodeIdMinter::new().unwrap();
        let mut document = Document::new();
        let id = minter.mint();
        Edit::AddNode {
            id,
            payload: classical("post.fs", id),
            pos: Pos2::new(7.0, 8.0),
        }
        .apply(&mut document)
        .unwrap();

        let restore = Edit::RemoveNode(id).apply(&mut document).unwrap();
        assert!(!document.graph().contains(id));
        restore.apply(&mut document).unwrap();

        let node = document.graph().node(id).unwrap();
        assert_eq!(node.pos, Pos2::new(7.0, 8.0));
        assert!(matches!(
            node.payload.authored(),
            AuthoredNode::Classical(classical) if classical.definition == def_id("post.fs")
        ));
    }

    /// The preconditions a command owes the edit layer, reported as bugs.
    #[test]
    fn breaking_a_precondition_is_an_internal_error_not_a_fixup() {
        let mut minter = NodeIdMinter::new().unwrap();
        let mut document = Document::new();
        let a = place(&mut document, &mut minter, "generator.fs");
        let b = place(&mut document, &mut minter, "generator.fs");
        let c = place(&mut document, &mut minter, "post.fs");
        add_wire(&mut document, wire(a, c, "inputImage"));

        let occupied = Edit::AddWire(wire(b, c, "inputImage")).apply(&mut document);
        assert_eq!(occupied.unwrap_err().kind(), utils::ErrorKind::Internal);
        assert_eq!(document.graph().wires().len(), 1, "nothing was fixed up");

        let wired = Edit::RemoveNode(c).apply(&mut document);
        assert_eq!(wired.unwrap_err().kind(), utils::ErrorKind::Internal);
        assert!(document.graph().contains(c));

        let missing = Edit::MoveNode {
            id: minter.mint(),
            to: Pos2::ZERO,
        }
        .apply(&mut document);
        assert_eq!(missing.unwrap_err().kind(), utils::ErrorKind::Internal);
    }
}
