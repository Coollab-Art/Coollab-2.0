//! The one way the document changes. An `Edit` is atomic - it does one thing
//! to the graph - and writes it to the Loro document, which records it for
//! undo and for peers. Commands decompose what the user asked for into edits;
//! see `command` and `177-Command and Edit.md`.

use super::{Document, GraphNode, NodeId, store};
use egui::Pos2;
use egui_noodle::{InputId, Wire};
use utils::{Result, internal_error};
use values::prelude::Value;

/// An atomic change to the document. Seven primitives, kept few: anything a
/// command wants to do to the model is a sequence of these.
///
/// The preconditions are the command's to meet, and breaking one is a bug in
/// the command, reported as an internal error rather than silently fixed up:
/// a node is removed only once its wires are gone, and a wire is added into an
/// input only once the input is free - every input holds one wire in Coollab,
/// and the graph itself does not know that, so it is checked here. They are
/// checked against the graph the user sees.
#[derive(Clone, Debug)]
pub enum Edit {
    /// The node arrives isolated: its wires are separate edits.
    AddNode {
        id: NodeId,
        payload: GraphNode,
        pos: Pos2,
    },
    /// The node must be isolated. The wires the graph hides - into an input
    /// it lost - go with it.
    RemoveNode(NodeId),
    /// The wire's input must be free.
    AddWire(Wire<NodeId>),
    RemoveWire(Wire<NodeId>),
    MoveNode {
        id: NodeId,
        to: Pos2,
    },
    /// Replaces what the node is - everything stored in it besides its
    /// position and the values set on its pins, which it keeps: those change
    /// through `SetPinValue` only. One variant covers every payload field,
    /// present and future.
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
    pub fn apply(self, document: &mut Document) -> Result<()> {
        let graph = &document.graph;
        let loro = &document.loro;
        let verify_exists = |id: NodeId, doing: &str| {
            if graph.contains(id) {
                Ok(())
            } else {
                Err(internal_error!(
                    "{doing} node {id}, which is not in the graph"
                ))
            }
        };
        match self {
            Edit::AddNode { id, payload, pos } => {
                if graph.contains(id) {
                    return Err(internal_error!(
                        "adding node {id}, which the graph already holds"
                    ));
                }
                store::insert_node(loro, id, &payload.authored, &payload.pin_values, pos)?;
                document.built.insert(id, payload);
            }
            Edit::RemoveNode(id) => {
                verify_exists(id, "removing")?;
                if graph
                    .wires()
                    .iter()
                    .any(|wire| wire.from.node == id || wire.to.node == id)
                {
                    return Err(internal_error!(
                        "removing node {id} while wires still touch it - the command must remove them first"
                    ));
                }
                for wire in store::wires(loro)? {
                    if wire.from.node == id || wire.to.node == id {
                        store::remove_wire(loro, wire)?;
                    }
                }
                store::remove_node(loro, id)?;
            }
            Edit::AddWire(wire) => {
                verify_exists(wire.from.node, "wiring from")?;
                verify_exists(wire.to.node, "wiring to")?;
                if graph.sources_of(wire.to).next().is_some() {
                    return Err(internal_error!(
                        "wiring into an input of node {} that already holds a wire - the command must remove it first",
                        wire.to.node
                    ));
                }
                store::add_wire(loro, wire)?;
            }
            Edit::RemoveWire(wire) => {
                if !graph.wires().contains(&wire) {
                    return Err(internal_error!(
                        "removing a wire from node {} to node {} that is not there",
                        wire.from.node,
                        wire.to.node
                    ));
                }
                store::remove_wire(loro, wire)?;
            }
            Edit::MoveNode { id, to } => {
                verify_exists(id, "moving")?;
                store::set_pos(loro, id, to)?;
            }
            Edit::SetPayload { id, payload } => {
                verify_exists(id, "editing")?;
                store::set_authored(loro, id, &payload.authored)?;
                document.built.insert(id, payload);
            }
            Edit::SetPinValue { id, input, value } => {
                verify_exists(id, "setting a pin value on")?;
                store::set_pin_value(loro, id, input, value.as_ref())?;
            }
        }
        document.project()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::History;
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

    /// Undoing then redoing lands exactly where the edit did, twice round,
    /// for every primitive.
    #[test]
    fn every_edit_is_undone_and_redone_exactly() {
        let mut minter = NodeIdMinter::new().unwrap();
        let mut document = Document::new();
        let a = place(&mut document, &mut minter, "generator.fs");
        let b = place(&mut document, &mut minter, "post.fs");
        let mut history = History::new(&document);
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
            Edit::RemoveWire(wire(a, b, "inputImage")),
            Edit::RemoveNode(c),
        ];
        for edit in edits {
            let before = shape(&document);
            history.begin_entry(&document);
            edit.clone().apply(&mut document).unwrap();
            history.record();
            history.commit_entry(&document, None, 0.0).unwrap();
            let after = shape(&document);
            assert_ne!(before, after, "{edit:?} changed nothing");
            for _ in 0..2 {
                history.undo(&mut document).unwrap();
                assert_eq!(shape(&document), before, "undoing {edit:?}");
                history.redo(&mut document).unwrap();
                assert_eq!(shape(&document), after, "redoing {edit:?}");
            }
        }
    }

    #[test]
    fn a_removed_node_comes_back_with_its_payload_and_position() {
        let mut minter = NodeIdMinter::new().unwrap();
        let mut document = Document::new();
        let mut history = History::new(&document);
        let id = minter.mint();
        Edit::AddNode {
            id,
            payload: classical("post.fs", id),
            pos: Pos2::new(7.0, 8.0),
        }
        .apply(&mut document)
        .unwrap();
        document.commit(None);

        history.begin_entry(&document);
        Edit::RemoveNode(id).apply(&mut document).unwrap();
        history.record();
        history.commit_entry(&document, None, 0.0).unwrap();
        assert!(!document.graph().contains(id));
        history.undo(&mut document).unwrap();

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
