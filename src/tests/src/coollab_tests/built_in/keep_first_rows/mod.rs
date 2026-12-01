//! Keep the first rows, built in, placed on a Table read from a CSV of four
//! words and their weights, its `count` set to 2 on its pin: the preview of
//! its UiNode is the star and the moon, the first two rows, every column
//! kept. Its count's default, 10, would keep all four.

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
use slots::prelude::{IntegerValue, Value};
use slots::{SlotId, SlotPath};
use std::collections::BTreeSet;
use std::path::Path;

const ROOT: SceneId = SceneId::from_raw(0);
const WORDS: SceneId = SceneId::from_raw(1);
const KEEP_FIRST_ROWS: SceneId = SceneId::from_raw(2);

pub fn test() -> Result<Project> {
    let words = ui_node("words", UiNodeKind::Scene(PlacedScene::new(WORDS)));
    let first_rows = ui_node(
        "first rows",
        UiNodeKind::Scene(PlacedScene::new(KEEP_FIRST_ROWS)),
    );
    let count = (
        pin_key(&first_rows, "count")?,
        Value::Integer(IntegerValue(2)),
    );
    Ok(Project {
        graph: UiGraph {
            scene: ROOT,
            nodes: vec![words, first_rows],
            connections: vec![wire(0, "table", 1, "table")?],
        },
        shown: UiNodeIndex(1),
        scenes: scenes()?,
        authored: Authored {
            values: vec![count],
            tables: Default::default(),
        },
    })
}

/// The CSV beside the test, as a project copies it when imported, and Keep
/// the first rows.
fn scenes() -> Result<Scenes> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/coollab_tests/built_in/keep_first_rows/words.csv");
    let words = SceneCopySource::read(&path)?;
    let keep_first_rows = SceneCopySource::BuiltIn(BuiltInSource {
        id: "table.keep_first_rows".to_owned(),
    });
    let mut scenes = Scenes::new();
    for (id, name, source) in [
        (WORDS, "words", words),
        (KEEP_FIRST_ROWS, "Keep the first rows", keep_first_rows),
    ] {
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
