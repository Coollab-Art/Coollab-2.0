//! Add columns, built in, placed on two Tables read from CSVs: three words,
//! and as many rows of a `weight` and an `x`. The preview of its UiNode is
//! one Table of the three columns, the words first, each row of the second
//! Table beside the row of the first at its place: the sun weighs 2, the
//! moon 1.25, the star 3.5. Rows paired in another order, or the Tables
//! swapped, would read otherwise.

use crate::Result;
use crate::coollab_tests::Project;
use crate::test_definition::Authored;
use compiler::SharedModuleResolver;
use compiler::ir::UpdateRate;
use coollab_formats::ui_graph::{UiConnection, UiGraph, UiNode, UiNodeIndex};
use coollab_formats::{BuiltInSource, PlacedScene, UiNodeKind};
use coollab_scenes::SceneCopySource;
use runtime::NodeId;
use scene_format::{FileFormat, Scene, SceneHashes, SceneId, Scenes};
use slots::SlotPath;
use std::collections::BTreeSet;
use std::path::Path;

const ROOT: SceneId = SceneId::from_raw(0);
const WORDS: SceneId = SceneId::from_raw(1);
const WEIGHTS: SceneId = SceneId::from_raw(2);
const ADD_COLUMNS: SceneId = SceneId::from_raw(3);

pub fn test() -> Result<Project> {
    Ok(Project {
        graph: UiGraph {
            scene: ROOT,
            nodes: vec![
                ui_node("words", UiNodeKind::Scene(PlacedScene::new(WORDS))),
                ui_node("weights", UiNodeKind::Scene(PlacedScene::new(WEIGHTS))),
                ui_node("merged", UiNodeKind::Scene(PlacedScene::new(ADD_COLUMNS))),
            ],
            connections: vec![wire(0, "table", 2, "table")?, wire(1, "table", 2, "added")?],
        },
        shown: UiNodeIndex(2),
        scenes: scenes()?,
        authored: Authored::default(),
    })
}

/// The CSVs beside the test, as a project copies them when imported, and
/// Add columns.
fn scenes() -> Result<Scenes> {
    let folder =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src/coollab_tests/built_in/add_columns");
    let add_columns = SceneCopySource::BuiltIn(BuiltInSource {
        id: "table.add_columns".to_owned(),
    });
    let mut scenes = Scenes::new();
    for (id, name, source) in [
        (
            WORDS,
            "words",
            SceneCopySource::read(&folder.join("words.csv"))?,
        ),
        (
            WEIGHTS,
            "weights",
            SceneCopySource::read(&folder.join("weights.csv"))?,
        ),
        (ADD_COLUMNS, "Add columns", add_columns),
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
