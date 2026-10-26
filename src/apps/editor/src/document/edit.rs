//! The one way the document changes. An `Edit` is atomic - it does one thing
//! to the graph - and writes it to the Loro document, which records it for
//! undo and for peers. Commands decompose what the user asked for into edits;
//! see `command` and `177-Command and Edit.md`.

use super::{Document, GraphNode, NodeId, SceneId, store};
use egui::Pos2;
use egui_noodle::{InputId, Wire};
use utils::{OptionExt, Result, internal_error};
use values::prelude::Value;

/// An atomic change to the document. Kept few: anything a command wants to
/// do to the model is a sequence of these.
///
/// The preconditions are the command's to meet, and breaking one is a bug in
/// the command, reported as an internal error rather than silently fixed up:
/// a wire is added into an input only once the input is free - every input
/// holds one wire in Coollab, and a second would replace the first - and only
/// between two nodes of one scene.
#[derive(Clone, Debug)]
pub enum Edit {
    /// Empty, after every other scene.
    AddScene {
        id: SceneId,
        name: String,
    },
    /// With everything in it.
    RemoveScene(SceneId),
    RenameScene {
        id: SceneId,
        name: String,
    },
    /// The node arrives isolated: its wires are separate edits.
    AddNode {
        id: NodeId,
        scene: SceneId,
        payload: GraphNode,
        pos: Pos2,
    },
    /// With every wire touching it, those the graph hides included - into an
    /// input the node lost.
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
        let loro = &document.loro;
        let scene_of = |id: NodeId, doing: &str| {
            document
                .scene_of(id)
                .with_internal_context(|| format!("{doing} node {id}, which is in no scene"))
        };
        let verify_scene = |id: SceneId, doing: &str| {
            document
                .scene(id)
                .with_internal_context(|| format!("{doing} scene {id}, which is not there"))
        };
        match self {
            Edit::AddScene { id, name } => {
                if document.scene(id).is_some() {
                    return Err(internal_error!("adding scene {id}, which is already there"));
                }
                store::insert_scene(loro, id, &name, document.next_scene_order())?;
            }
            Edit::RemoveScene(id) => {
                verify_scene(id, "removing")?;
                store::remove_scene(loro, id)?;
            }
            Edit::RenameScene { id, name } => {
                verify_scene(id, "renaming")?;
                store::rename_scene(loro, id, &name)?;
            }
            Edit::AddNode {
                id,
                scene,
                payload,
                pos,
            } => {
                verify_scene(scene, "adding a node to")?;
                if document.contains(id) {
                    return Err(internal_error!(
                        "adding node {id}, which the document already holds"
                    ));
                }
                store::insert_node(loro, scene, id, &payload.authored, &payload.pin_values, pos)?;
                document.built.insert(id, payload);
            }
            Edit::RemoveNode(id) => {
                let scene = scene_of(id, "removing")?;
                let stored_wires = &verify_scene(scene, "removing a node from")?.stored_wires;
                for wire in stored_wires {
                    if wire.from.node == id || wire.to.node == id {
                        store::remove_wire(loro, scene, *wire)?;
                    }
                }
                store::remove_node(loro, scene, id)?;
            }
            Edit::AddWire(wire) => {
                let scene = scene_of(wire.to.node, "wiring to")?;
                if scene_of(wire.from.node, "wiring from")? != scene {
                    return Err(internal_error!(
                        "wiring node {} to node {}, which are in different scenes",
                        wire.from.node,
                        wire.to.node
                    ));
                }
                let stored_wires = &verify_scene(scene, "wiring in")?.stored_wires;
                if stored_wires.iter().any(|stored| stored.to == wire.to) {
                    return Err(internal_error!(
                        "wiring into an input of node {} that already holds a wire - the command must remove it first",
                        wire.to.node
                    ));
                }
                store::add_wire(loro, scene, wire)?;
            }
            Edit::RemoveWire(wire) => {
                let scene = scene_of(wire.to.node, "unwiring")?;
                if !verify_scene(scene, "unwiring in")?
                    .stored_wires
                    .contains(&wire)
                {
                    return Err(internal_error!(
                        "removing a wire from node {} to node {} that is not there",
                        wire.from.node,
                        wire.to.node
                    ));
                }
                store::remove_wire(loro, scene, wire)?;
            }
            Edit::MoveNode { id, to } => {
                store::set_pos(loro, scene_of(id, "moving")?, id, to)?;
            }
            Edit::SetPayload { id, payload } => {
                store::set_authored(loro, scene_of(id, "editing")?, id, &payload.authored)?;
                document.built.insert(id, payload);
            }
            Edit::SetPinValue { id, input, value } => {
                let scene = scene_of(id, "setting a pin value on")?;
                store::set_pin_value(loro, scene, id, input, value.as_ref())?;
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
        let scene = scene(&mut document);
        let edits = [
            Edit::AddNode {
                id: c,
                scene,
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
            scene: scene(&mut document),
            payload: classical("post.fs", id),
            pos: Pos2::new(7.0, 8.0),
        }
        .apply(&mut document)
        .unwrap();
        document.commit(None);

        history.begin_entry(&document);
        Edit::RemoveNode(id).apply(&mut document).unwrap();
        history.commit_entry(&document, None, 0.0).unwrap();
        assert!(!document.graph().contains(id));
        history.undo(&mut document).unwrap();

        let node = document.node(id).unwrap();
        assert_eq!(node.pos, Pos2::new(7.0, 8.0));
        assert!(matches!(
            node.payload.authored(),
            AuthoredNode::Classical(classical) if classical.definition == def_id("post.fs")
        ));
    }

    /// The wires go with the node: an edit leaves no wire to a node that is
    /// gone, hidden ones included.
    #[test]
    fn removing_a_node_removes_its_wires() {
        let mut minter = NodeIdMinter::new().unwrap();
        let mut document = Document::new();
        let a = place(&mut document, &mut minter, "generator.fs");
        let b = place(&mut document, &mut minter, "post.fs");
        add_wire(&mut document, wire(a, b, "inputImage"));

        Edit::RemoveNode(a).apply(&mut document).unwrap();
        let scene = document.scene(document.scene_of(b).unwrap()).unwrap();
        assert!(scene.graph().wires().is_empty());
        assert!(scene.stored_wires.is_empty());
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

        let other_scene = SceneId::new().unwrap();
        Edit::AddScene {
            id: other_scene,
            name: "Other".to_owned(),
        }
        .apply(&mut document)
        .unwrap();
        let d = minter.mint();
        Edit::AddNode {
            id: d,
            scene: other_scene,
            payload: classical("post.fs", d),
            pos: Pos2::ZERO,
        }
        .apply(&mut document)
        .unwrap();
        let across = Edit::AddWire(wire(a, d, "inputImage")).apply(&mut document);
        assert_eq!(across.unwrap_err().kind(), utils::ErrorKind::Internal);

        let missing = Edit::MoveNode {
            id: minter.mint(),
            to: Pos2::ZERO,
        }
        .apply(&mut document);
        assert_eq!(missing.unwrap_err().kind(), utils::ErrorKind::Internal);
    }
}
