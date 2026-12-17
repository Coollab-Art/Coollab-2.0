//! Every, its period set to half a second on its pin, wired into a Flip
//! Flop, whose A event the preview of its UiNode shows: it fires on the
//! first tick and on every other one after.

use crate::Result;
use crate::coollab_tests::Project;
use crate::coollab_tests::ui_node;
use crate::test_definition::Authored;
use compiler::SharedModuleResolver;
use coollab_formats::ui_graph::{UiConnection, UiGraph, UiNodeIndex};
use coollab_formats::{BuiltInSource, StoredKind};
use coollab_scenes::SceneCopySource;
use runtime::ValueKey;
use scene_format::{Scene, SceneHashes, SceneId, Scenes};
use slots::prelude::{DurationValue, Value};
use slots::{SlotId, SlotPath};
use std::collections::BTreeMap;

const ROOT: SceneId = SceneId::from_raw(0);
const EVERY: SceneId = SceneId::from_raw(1);
const FLIP_FLOP: SceneId = SceneId::from_raw(2);

pub fn test() -> Result<Project> {
    let every = ui_node("every", StoredKind::placing_scene(EVERY));
    let flip_flop = ui_node("flip flop", StoredKind::placing_scene(FLIP_FLOP));
    let period = (
        ValueKey::AuthoredValue {
            scene: ROOT,
            of: every.id().as_authored(),
            slot: SlotPath::of_slot(SlotId::new("period")?),
        },
        Value::Duration(DurationValue::from_seconds_f64(0.5)),
    );
    Ok(Project {
        graph: UiGraph::new(
            ROOT,
            vec![every, flip_flop],
            vec![UiConnection {
                from: UiNodeIndex(0),
                from_output: SlotPath::parse("tick")?,
                to: UiNodeIndex(1),
                to_input: SlotPath::parse("event")?,
                conversion: None,
                bridge: BTreeMap::new(),
            }],
        ),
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
