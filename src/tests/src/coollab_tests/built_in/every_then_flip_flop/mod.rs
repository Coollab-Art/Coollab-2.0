//! Every, its period set to half a second on its pin, wired into a Flip
//! Flop, whose A event the preview of its UiNode shows: it fires on the
//! first tick and on every other one after.

use crate::Result;
use crate::coollab_tests::Project;
use crate::test_definition::Authored;
use compiler::SharedModuleResolver;
use compiler::ir::UpdateRate;
use coollab_formats::ui_graph::{UiConnection, UiGraph, UiNode, UiNodeIndex};
use coollab_formats::{BuiltInSource, PlacedScene, UiNodeKind};
use coollab_scenes::SceneCopySource;
use runtime::{NodeId, ValueKey};
use scene_format::{Scene, SceneHashes, SceneId, Scenes};
use slots::prelude::{DurationValue, Value};
use slots::{SlotId, SlotPath};
use std::collections::BTreeSet;

const ROOT: SceneId = SceneId::from_raw(0);
const EVERY: SceneId = SceneId::from_raw(1);
const FLIP_FLOP: SceneId = SceneId::from_raw(2);

pub fn test() -> Result<Project> {
    let every = ui_node("every", UiNodeKind::Scene(PlacedScene::new(EVERY)));
    let flip_flop = ui_node("flip flop", UiNodeKind::Scene(PlacedScene::new(FLIP_FLOP)));
    let period = (
        ValueKey::UnwiredNodeInput {
            scene: ROOT,
            node: every.id,
            slot: SlotPath::of_slot(SlotId::new("period")?),
        },
        Value::Duration(DurationValue::from_seconds_f64(0.5)),
    );
    Ok(Project {
        graph: UiGraph {
            scene: ROOT,
            nodes: vec![every, flip_flop],
            connections: vec![UiConnection {
                from: UiNodeIndex(0),
                from_output: SlotPath::parse("tick")?,
                to: UiNodeIndex(1),
                to_input: SlotPath::parse("event")?,
                conversion: None,
            }],
        },
        shown: UiNodeIndex(1),
        scenes: scenes()?,
        authored: Authored {
            values: vec![period],
            tables: Default::default(),
        },
    })
}

/// Every and Flip Flop, built in.
fn scenes() -> Result<Scenes> {
    let mut scenes = Scenes::new();
    for (id, name, built_in) in [
        (EVERY, "Every", "events.every"),
        (FLIP_FLOP, "Flip Flop", "events.flip_flop"),
    ] {
        let source = SceneCopySource::BuiltIn(BuiltInSource {
            id: built_in.to_owned(),
        });
        let hashes = SceneHashes::of_whole_source(source.version_hash());
        scenes.insert_keeping_compiles(Scene::from_source(
            id,
            name,
            hashes,
            source.with_modules(SharedModuleResolver::none()),
        ));
    }
    Ok(scenes)
}

fn ui_node(label: &str, kind: UiNodeKind) -> UiNode {
    UiNode {
        input_default: None,
        instance_label: label.to_owned(),
        id: NodeId::new(0, utils::stable_hash(label)),
        kind,
        update_rate: UpdateRate::EveryFrame,
        split_inputs: BTreeSet::new(),
        enabled: true,
        compile_time_values: Default::default(),
        filter: Default::default(),
    }
}
