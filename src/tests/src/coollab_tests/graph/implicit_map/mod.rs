//! A Table wired into an input taking one value applies the UiNode to every
//! row (the implicit map): a CSV's Table of four words and their `x` wired
//! into Double x, which gives a column, `twice`, one value per row; that
//! column wired into the `x` of x greater than y, applied per row in turn,
//! whose `y` is wired a Number Value set to 1, given to every row. The
//! preview of the last UiNode is a column of truth values, one per row:
//! twice 0.25, 0.7, 0.5 and 0.85 is past 1 for the moon and the comet only -
//! the star's, exactly 1, is not. The runner names the one column `output`,
//! after the preview's root.

use crate::Result;
use crate::coollab_tests::Project;
use crate::test_definition::Authored;
use compiler::SharedModuleResolver;
use compiler::ir::UpdateRate;
use coollab_formats::ui_graph::{UiConnection, UiGraph, UiNode, UiNodeIndex};
use coollab_formats::{
    BuiltInSource, GRAPH_UI_NODE_PIN, PlacedScene, UiNodeKind, ValueDeclaration,
    own_ui_node_value_key,
};
use coollab_scenes::SceneCopySource;
use runtime::NodeId;
use scene_format::{FileFormat, Scene, SceneHashes, SceneId, Scenes};
use slots::prelude::{NumberValue, Value};
use slots::{EditingSpec, SlotPath, SlotType, ValueType};
use std::collections::BTreeSet;
use std::path::Path;

const ROOT: SceneId = SceneId::from_raw(0);
const ROWS: SceneId = SceneId::from_raw(1);
const DOUBLE_X: SceneId = SceneId::from_raw(2);
const X_GREATER_THAN_Y: SceneId = SceneId::from_raw(3);

pub fn test() -> Result<Project> {
    let one = ui_node("one", UiNodeKind::Value(number_value("one")));
    let one_value = (
        own_ui_node_value_key(ROOT, one.id),
        Value::Number(NumberValue(1.0)),
    );
    Ok(Project {
        graph: UiGraph {
            scene: ROOT,
            nodes: vec![
                ui_node("rows", UiNodeKind::Scene(PlacedScene::new(ROWS))),
                ui_node("double x", UiNodeKind::Scene(PlacedScene::new(DOUBLE_X))),
                one,
                ui_node(
                    "past one",
                    UiNodeKind::Scene(PlacedScene::new(X_GREATER_THAN_Y)),
                ),
            ],
            connections: vec![
                wire(0, "table", 1, "x")?,
                wire(1, "twice", 3, "x")?,
                wire(2, GRAPH_UI_NODE_PIN, 3, "y")?,
            ],
        },
        shown: UiNodeIndex(3),
        scenes: scenes()?,
        authored: Authored {
            values: vec![one_value],
            tables: Default::default(),
        },
    })
}

/// The CSV beside the test, as a project copies it when imported, and two
/// built-in scenes only tests place: Double x, and x greater than y.
fn scenes() -> Result<Scenes> {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src/coollab_tests/graph/implicit_map/rows.csv");
    let built_in = |id: &str| SceneCopySource::BuiltIn(BuiltInSource { id: id.to_owned() });
    let mut scenes = Scenes::new();
    for (id, name, source) in [
        (ROWS, "rows", SceneCopySource::read(&path)?),
        (DOUBLE_X, "Double x", built_in("test.double_x")),
        (
            X_GREATER_THAN_Y,
            "x greater than y",
            built_in("test.x_greater_than_y"),
        ),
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

fn number_value(label: &str) -> ValueDeclaration {
    ValueDeclaration {
        label: label.to_owned(),
        slot_type: SlotType::single(ValueType::Number),
        editing_spec: EditingSpec::default(),
    }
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
