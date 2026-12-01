//! Sort, built in, placed on a Table read from a CSV of four words and their
//! weights, its `key` set to `weight` and `descending` to true on its pins:
//! the preview of its UiNode is the star, the sun, the moon and the comet,
//! from the heaviest to the lightest. Neither the CSV's order nor the
//! alphabetical one, nor the ascending one, is that order.

use crate::Result;
use crate::coollab_tests::Project;
use crate::test_definition::Authored;
use compiler::SharedModuleResolver;
use compiler::ir::UpdateRate;
use coollab_formats::ui_graph::{UiConnection, UiGraph, UiNode, UiNodeIndex};
use coollab_formats::{BuiltInSource, PlacedScene, UiNodeKind};
use coollab_scenes::SceneCopySource;
use runtime::{NodeId, ValueKey};
use scene_format::{FileFormat, Scene, SceneHashes, SceneId, Scenes};
use slots::prelude::{BoolValue, TextValue, Value};
use slots::{SlotId, SlotPath};
use std::collections::BTreeSet;
use std::path::Path;

const ROOT: SceneId = SceneId::from_raw(0);
const WORDS: SceneId = SceneId::from_raw(1);
const SORT: SceneId = SceneId::from_raw(2);

pub fn test() -> Result<Project> {
    let words = ui_node("words", UiNodeKind::Scene(PlacedScene::new(WORDS)));
    let sorted = ui_node("sorted", UiNodeKind::Scene(PlacedScene::new(SORT)));
    let values = vec![
        (
            pin_key(&sorted, "key")?,
            Value::Text(TextValue("weight".to_owned())),
        ),
        (
            pin_key(&sorted, "descending")?,
            Value::Bool(BoolValue(true)),
        ),
    ];
    Ok(Project {
        graph: UiGraph {
            scene: ROOT,
            nodes: vec![words, sorted],
            connections: vec![wire(0, "table", 1, "table")?],
        },
        shown: UiNodeIndex(1),
        scenes: scenes()?,
        authored: Authored {
            values,
            tables: Default::default(),
        },
    })
}

/// The CSV beside the test, as a project copies it when imported, and Sort.
fn scenes() -> Result<Scenes> {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src/coollab_tests/built_in/sort/words.csv");
    let words = SceneCopySource::read(&path)?;
    let sort = SceneCopySource::BuiltIn(BuiltInSource {
        id: "table.sort".to_owned(),
    });
    let mut scenes = Scenes::new();
    for (id, name, source) in [(WORDS, "words", words), (SORT, "Sort", sort)] {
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

/// What the value set on the pin `input` of `node`, left unwired, is kept
/// under.
fn pin_key(node: &UiNode, input: &str) -> Result<ValueKey> {
    Ok(ValueKey::UnwiredNodeInput {
        scene: ROOT,
        node: node.id,
        slot: SlotPath::of_slot(SlotId::new(input)?),
    })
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

/// From the output `output` of the UiNode at `from` into the input `input`
/// of the one at `to`.
fn wire(from: usize, output: &str, to: usize, input: &str) -> Result<UiConnection> {
    Ok(UiConnection {
        from: UiNodeIndex(from),
        from_output: SlotPath::parse(output)?,
        to: UiNodeIndex(to),
        to_input: SlotPath::parse(input)?,
        conversion: None,
    })
}
