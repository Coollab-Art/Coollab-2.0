//! The one way the document changes. An `Edit` is atomic - it does one thing
//! to the graph - and writes it to the Loro document, which records it for
//! undo and for peers. Commands decompose what the user asked for into edits;
//! see `command` and `177-Command and Edit.md`.

use super::{Asset, AssetId, AuthoredNode, Document, ImageScene, IsfScene, NodeId, SceneId, store};
use egui::Pos2;
use egui_noodle::{InputId, Wire};
use std::collections::BTreeSet;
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
    /// An ISF, as a new scene: a library entry's copy, or a file imported.
    /// Its images must be there: what it runs is parsed against them - with
    /// no file read, so it is cheap.
    AddIsf {
        id: SceneId,
        copy: IsfScene,
    },
    /// The ISF's content replaced: the newer version of what it came from.
    UpdateIsf {
        id: SceneId,
        copy: IsfScene,
    },
    /// A scene showing the image file `scene.asset`, which must be there.
    AddImage {
        id: SceneId,
        scene: ImageScene,
    },
    /// The image's file or origin replaced: the library's newer version.
    UpdateImage {
        id: SceneId,
        scene: ImageScene,
    },
    /// Its file must already be where `asset` says: an edit never touches a
    /// file, so undoing one leaves the files as they are.
    AddAsset {
        id: AssetId,
        asset: Asset,
    },
    UpdateAsset {
        id: AssetId,
        asset: Asset,
    },
    RemoveAsset(AssetId),
    /// Files the scene, of any kind, under exactly `tags`: what folders are
    /// for the user - `"Clips/Day 1"`.
    SetTags {
        scene: SceneId,
        tags: BTreeSet<String>,
    },
    /// Whether the scene takes the newer version of what it came from as
    /// soon as there is one, rather than offering it.
    SetFollowsOrigin {
        scene: SceneId,
        follows: bool,
    },
    /// The node arrives isolated, at its pins' defaults: its wires and its
    /// pin values are separate edits.
    AddNode {
        id: NodeId,
        scene: SceneId,
        authored: AuthoredNode,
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
    /// Replaces what the node is - everything authored on it besides its
    /// position and the values set on its pins, which it keeps: those change
    /// through `SetPinValue` only. One variant covers every authored field,
    /// present and future.
    SetAuthored {
        id: NodeId,
        authored: AuthoredNode,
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
                // Of any kind: an unused copy or import goes as a graph does.
                if !document.tags.contains_key(&id) {
                    return Err(internal_error!("removing scene {id}, which is not there"));
                }
                store::remove_scene(loro, id)?;
            }
            Edit::RenameScene { id, name } => {
                verify_scene(id, "renaming")?;
                store::rename_scene(loro, id, &name)?;
            }
            Edit::AddIsf { id, copy } => {
                if document.scene(id).is_some() || document.isfs.contains_key(&id) {
                    return Err(internal_error!("adding scene {id}, which is already there"));
                }
                store::insert_isf(loro, id, &copy)?;
                document.parse_definition(&copy);
            }
            Edit::UpdateIsf { id, copy } => {
                if !document.isfs.contains_key(&id) {
                    return Err(internal_error!("updating copy {id}, which is not there"));
                }
                store::update_isf(loro, id, &copy)?;
                document.parse_definition(&copy);
            }
            Edit::AddImage { id, scene } => {
                if document.scene(id).is_some()
                    || document.isfs.contains_key(&id)
                    || document.images.contains_key(&id)
                {
                    return Err(internal_error!("adding scene {id}, which is already there"));
                }
                if !document.assets.contains_key(&scene.asset) {
                    return Err(internal_error!(
                        "adding an image of asset {}, which is not there",
                        scene.asset
                    ));
                }
                store::insert_image(loro, id, &scene)?;
            }
            Edit::UpdateImage { id, scene } => {
                if !document.images.contains_key(&id) {
                    return Err(internal_error!("updating image {id}, which is not there"));
                }
                if !document.assets.contains_key(&scene.asset) {
                    return Err(internal_error!(
                        "updating an image to asset {}, which is not there",
                        scene.asset
                    ));
                }
                store::update_image(loro, id, &scene)?;
            }
            Edit::AddAsset { id, asset } => {
                if document.assets.contains_key(&id) {
                    return Err(internal_error!("adding asset {id}, which is already there"));
                }
                store::insert_asset(loro, id, &asset)?;
            }
            Edit::UpdateAsset { id, asset } => {
                if !document.assets.contains_key(&id) {
                    return Err(internal_error!("updating asset {id}, which is not there"));
                }
                store::update_asset(loro, id, &asset)?;
            }
            Edit::RemoveAsset(id) => {
                if !document.assets.contains_key(&id) {
                    return Err(internal_error!("removing asset {id}, which is not there"));
                }
                store::remove_asset(loro, id)?;
            }
            Edit::SetTags { scene, tags } => {
                if !document.tags.contains_key(&scene) {
                    return Err(internal_error!("tagging scene {scene}, which is not there"));
                }
                store::set_tags(loro, scene, &tags)?;
            }
            Edit::SetFollowsOrigin { scene, follows } => {
                if !document.tags.contains_key(&scene) {
                    return Err(internal_error!(
                        "setting whether scene {scene} follows its origin, which is not there"
                    ));
                }
                store::set_follows_origin(loro, scene, follows)?;
            }
            Edit::AddNode {
                id,
                scene,
                authored,
                pos,
            } => {
                verify_scene(scene, "adding a node to")?;
                if document.contains(id) {
                    return Err(internal_error!(
                        "adding node {id}, which the document already holds"
                    ));
                }
                store::insert_node(loro, scene, id, &authored, pos)?;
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
            Edit::SetAuthored { id, authored } => {
                store::set_authored(loro, scene_of(id, "editing")?, id, &authored)?;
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
    use crate::document::{AssetFile, NodeIdMinter, input_id};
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
                    let what = node.payload.name(&document.catalog());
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
                authored: scene_authored(&mut document, "generator.fs"),
                pos: Pos2::new(50.0, 60.0),
            },
            Edit::AddWire(wire(a, b, "inputImage")),
            Edit::MoveNode {
                id: a,
                to: Pos2::new(1.0, 2.0),
            },
            Edit::SetAuthored {
                id: a,
                authored: scene_authored(&mut document, "post.fs"),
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
            authored: scene_authored(&mut document, "post.fs"),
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
        assert_eq!(node.payload.name(&document.catalog()), "post.fs");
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
            authored: scene_authored(&mut document, "post.fs"),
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

    /// An asset comes and goes with undo like a scene does.
    #[test]
    fn asset_edits_are_undone_and_redone() {
        let mut document = Document::new();
        let mut history = History::new(&document);
        let id = AssetId::new().unwrap();
        let asset = Asset {
            file: AssetFile::Stored {
                extension: "png".to_owned(),
            },
            origin: None,
            content_hash: None,
            revision: 0,
        };
        let updated = Asset {
            revision: 1,
            ..asset.clone()
        };
        for edit in [
            Edit::AddAsset { id, asset },
            Edit::UpdateAsset { id, asset: updated },
            Edit::RemoveAsset(id),
        ] {
            let before = document.asset(id).cloned();
            history.begin_entry(&document);
            edit.clone().apply(&mut document).unwrap();
            history.commit_entry(&document, None, 0.0).unwrap();
            let after = document.asset(id).cloned();
            assert_ne!(before, after, "{edit:?} changed nothing");
            history.undo(&mut document).unwrap();
            assert_eq!(document.asset(id).cloned(), before, "undoing {edit:?}");
            history.redo(&mut document).unwrap();
            assert_eq!(document.asset(id).cloned(), after, "redoing {edit:?}");
        }
    }

    /// Tags change as a set: a tag dropped is gone, and undo brings it back.
    #[test]
    fn tags_are_set_and_undone() {
        let mut document = Document::new();
        let scene = scene(&mut document);
        document.commit(None);
        let mut history = History::new(&document);
        let tags = |names: &[&str]| -> BTreeSet<String> {
            names.iter().map(|name| (*name).to_owned()).collect()
        };
        for set in [tags(&["Clips", "Clips/Day 1"]), tags(&["Clips"])] {
            let before = document.tags(scene).cloned();
            history.begin_entry(&document);
            Edit::SetTags {
                scene,
                tags: set.clone(),
            }
            .apply(&mut document)
            .unwrap();
            history.commit_entry(&document, None, 0.0).unwrap();
            assert_eq!(document.tags(scene), Some(&set));
            history.undo(&mut document).unwrap();
            assert_eq!(document.tags(scene).cloned(), before);
            history.redo(&mut document).unwrap();
        }
    }
}
