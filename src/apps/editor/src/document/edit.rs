//! The one way the document changes. An `Edit` is atomic - it does one thing
//! to the graph - and writes it to the Loro document, which records it for
//! undo and for peers. Commands decompose what the user asked for into edits;
//! see `command` and `177-Command and Edit.md`.

use super::{
    Asset, AssetId, AuthoredNode, Document, NodeId, Origin, Person, PinAddress, PortableScene,
    SceneId, store,
};
use coollab_scenes::FileSource;
use egui::Pos2;
use egui_noodle::{InputId, Wire};
use slots::prelude::Value;
use std::collections::BTreeSet;
use utils::{OptionExt, Result, internal_error};

/// An atomic change to the document. Kept few: anything a command wants to
/// do to the model is a sequence of these.
///
/// The preconditions are the command's to meet, and breaking one is a bug in
/// the command, reported as an internal error rather than silently fixed up:
/// a wire is added into an input only once the input is free - every input
/// holds one wire in Coollab, and a second would replace the first - and only
/// between two UiNodes of one scene.
#[derive(Clone, Debug)]
pub enum Edit {
    /// An empty node graph, after every other.
    AddScene {
        id: SceneId,
        name: String,
    },
    /// A scene of any kind, with everything in it.
    RemoveScene(SceneId),
    RenameScene {
        id: SceneId,
        name: String,
    },
    /// A scene read from a file: a library entry's copy, a file imported. The
    /// assets it reads must be there: what it runs is derived from them - with
    /// no file read, so it is cheap.
    AddFileScene {
        id: SceneId,
        scene: PortableScene,
    },
    /// What the scene holds and where it came from replaced, its name and
    /// tags kept: the newer version of its origin.
    UpdateFileScene {
        id: SceneId,
        origin: Option<Origin>,
        source: FileSource<AssetId>,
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
    /// Who the session `session` is: what its first commit says.
    RecordSession {
        session: String,
        person: Person,
    },
    /// The person on `machine_id`, named `person`, misses the linked file of
    /// `asset`; `None` when they found it again.
    SetMissing {
        asset: AssetId,
        machine_id: String,
        person: Option<String>,
    },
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
    /// The UiNode arrives isolated, at its pins' defaults: its wires and its
    /// pin values are separate edits.
    AddNode {
        id: NodeId,
        scene: SceneId,
        authored: AuthoredNode,
        pos: Pos2,
    },
    /// With every wire touching it, those the graph hides included - into an
    /// input the UiNode lost.
    RemoveNode(NodeId),
    /// The wire's input must be free.
    AddWire(Wire<NodeId>),
    RemoveWire(Wire<NodeId>),
    MoveNode {
        id: NodeId,
        to: Pos2,
    },
    /// Replaces what the UiNode is - everything authored on it besides its
    /// position and the values set on its pins, which it keeps: those change
    /// through `SetPinValue` only. One variant covers every authored field,
    /// present and future.
    SetAuthored {
        id: NodeId,
        authored: AuthoredNode,
    },
    /// The value of one of the UiNode's pins; `None` puts it back to its
    /// default. Recompiles nothing: a pin value is not part of what the UiNode
    /// compiles to. Whether the value fits the pin is the command's to
    /// check - after a reload the pin may be gone while the value stays.
    SetPinValue {
        id: NodeId,
        input: InputId,
        value: Option<Value>,
    },
    /// Whether one of the UiNode's Bundle pins is split into its members'
    /// pins. The wires into or out of its members are separate edits.
    SetSplit {
        id: NodeId,
        pin: PinAddress,
        split: bool,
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
        let verify_graph = |id: SceneId, doing: &str| {
            verify_scene(id, doing)?
                .graph_source()
                .with_internal_context(|| format!("{doing} scene {id}, which is not a graph"))
        };
        let verify_assets = |source: &FileSource<AssetId>, doing: &str| match source
            .files_by_name()
            .map(|(_, asset)| asset)
            .find(|asset| !document.assets.contains_key(asset))
        {
            Some(missing) => Err(internal_error!(
                "{doing} a scene reading asset {missing}, which is not there"
            )),
            None => Ok(()),
        };
        match self {
            Edit::AddScene { id, name } => {
                if document.contains_scene(id) {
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
            Edit::AddFileScene { id, scene } => {
                if document.contains_scene(id) {
                    return Err(internal_error!("adding scene {id}, which is already there"));
                }
                verify_assets(&scene.source, "adding")?;
                store::insert_file_scene(
                    loro,
                    id,
                    &scene.name,
                    scene.origin.as_ref(),
                    &scene.source,
                )?;
            }
            Edit::UpdateFileScene { id, origin, source } => {
                if verify_scene(id, "updating")?.graph_source().is_some() {
                    return Err(internal_error!(
                        "updating scene {id}, which was not read from a file"
                    ));
                }
                verify_assets(&source, "updating")?;
                store::update_file_scene(loro, id, origin.as_ref(), &source)?;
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
            Edit::RecordSession { session, person } => {
                store::insert_session(loro, &session, &person)?;
            }
            Edit::SetMissing {
                asset,
                machine_id,
                person,
            } => {
                store::set_missing(loro, asset, &machine_id, person.as_deref())?;
            }
            Edit::SetTags { scene, tags } => {
                verify_scene(scene, "tagging")?;
                store::set_tags(loro, scene, &tags)?;
            }
            Edit::SetFollowsOrigin { scene, follows } => {
                verify_scene(scene, "setting whether it follows its origin")?;
                store::set_follows_origin(loro, scene, follows)?;
            }
            Edit::AddNode {
                id,
                scene,
                authored,
                pos,
            } => {
                verify_graph(scene, "adding a node to")?;
                if document.contains(id) {
                    return Err(internal_error!(
                        "adding node {id}, which the document already holds"
                    ));
                }
                store::insert_node(loro, scene, id, &authored, pos)?;
            }
            Edit::RemoveNode(id) => {
                let scene = scene_of(id, "removing")?;
                let stored_wires = &verify_graph(scene, "removing a node from")?.stored_wires;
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
                let stored_wires = &verify_graph(scene, "wiring in")?.stored_wires;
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
                if !verify_graph(scene, "unwiring in")?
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
            Edit::SetSplit { id, pin, split } => {
                store::set_split(loro, scene_of(id, "splitting a pin of")?, id, &pin, split)?;
            }
        }
        document.commit_edit()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::History;
    use crate::document::new_scene_id;
    use crate::document::test_support::*;
    use crate::document::{AssetFile, NodeIdMinter, input_id};
    use slots::prelude::NumberValue;
    use std::collections::{BTreeMap, BTreeSet};

    /// What the round-trip tests compare: the wires, and where every UiNode is,
    /// what it is and the values set on its pins.
    type Shape = (
        BTreeSet<Wire<NodeId>>,
        Vec<(NodeId, Pos2, String, BTreeMap<InputId, Value>)>,
    );

    fn shape(document: &Document) -> Shape {
        (
            document.graph().wires().iter().copied().collect(),
            document
                .graph()
                .nodes()
                .map(|(id, node)| {
                    let what = node.payload.name(document.callable_scenes());
                    (id, node.pos, what, node.payload.pin_values().clone())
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
            Edit::AddWire(wire(a, b, "input_image")),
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
                value: Some(Value::Number(NumberValue(0.25))),
            },
            Edit::SetPinValue {
                id: b,
                input: input_id("amount"),
                value: Some(Value::Number(NumberValue(0.75))),
            },
            // And back to the default.
            Edit::SetPinValue {
                id: b,
                input: input_id("amount"),
                value: None,
            },
            Edit::RemoveWire(wire(a, b, "input_image")),
            Edit::RemoveNode(c),
        ];
        for edit in edits {
            let before = shape(&document);
            history.begin_entry(&mut document, None, 0.0).unwrap();
            edit.clone().apply(&mut document).unwrap();
            history.commit_entry(&mut document).unwrap();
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

        history.begin_entry(&mut document, None, 0.0).unwrap();
        Edit::RemoveNode(id).apply(&mut document).unwrap();
        history.commit_entry(&mut document).unwrap();
        assert!(!document.graph().contains(id));
        history.undo(&mut document).unwrap();

        let node = document.node(id).unwrap();
        assert_eq!(node.pos, Pos2::new(7.0, 8.0));
        assert_eq!(node.payload.name(document.callable_scenes()), "post.fs");
    }

    /// The wires go with the UiNode: an edit leaves no wire to a UiNode that is
    /// gone, hidden ones included.
    #[test]
    fn removing_a_node_removes_its_wires() {
        let mut minter = NodeIdMinter::new().unwrap();
        let mut document = Document::new();
        let a = place(&mut document, &mut minter, "generator.fs");
        let b = place(&mut document, &mut minter, "post.fs");
        add_wire(&mut document, wire(a, b, "input_image"));

        Edit::RemoveNode(a).apply(&mut document).unwrap();
        let scene = document.scene(document.scene_of(b).unwrap()).unwrap();
        let scene = scene.graph_source().unwrap();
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
        add_wire(&mut document, wire(a, c, "input_image"));

        let occupied = Edit::AddWire(wire(b, c, "input_image")).apply(&mut document);
        assert_eq!(occupied.unwrap_err().kind(), utils::ErrorKind::Internal);
        assert_eq!(document.graph().wires().len(), 1, "nothing was fixed up");

        let other_scene = new_scene_id().unwrap();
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
        let across = Edit::AddWire(wire(a, d, "input_image")).apply(&mut document);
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
            copy_from: None,
            content_hash: None,
            revision: 0,
            refreshed_by: None,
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
            history.begin_entry(&mut document, None, 0.0).unwrap();
            edit.clone().apply(&mut document).unwrap();
            history.commit_entry(&mut document).unwrap();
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
        let mut history = History::new(&document);
        let tags = |names: &[&str]| -> BTreeSet<String> {
            names.iter().map(|name| (*name).to_owned()).collect()
        };
        for set in [tags(&["Clips", "Clips/Day 1"]), tags(&["Clips"])] {
            let tags_of = |document: &Document| document.scene(scene).unwrap().tags().clone();
            let before = tags_of(&document);
            history.begin_entry(&mut document, None, 0.0).unwrap();
            Edit::SetTags {
                scene,
                tags: set.clone(),
            }
            .apply(&mut document)
            .unwrap();
            history.commit_entry(&mut document).unwrap();
            assert_eq!(tags_of(&document), set);
            history.undo(&mut document).unwrap();
            assert_eq!(tags_of(&document), before);
            history.redo(&mut document).unwrap();
        }
    }
}
