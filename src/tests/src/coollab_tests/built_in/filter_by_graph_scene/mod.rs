//! Filter, built in, placed on a Table read from a CSV of four words and
//! their `x`, its predicate a graph scene picked for it: a Number Input `x`,
//! which finds the Table's column `x` by its id, compared to a Number Value
//! set to 0.5 inside the predicate, a Bool Output `keep` giving whether `x`
//! is the greater. The preview of the Filter's UiNode is the moon and the
//! comet, the rows whose `x` is past a half, in their order, every column
//! kept. The star's `x` is exactly 0.5: kept, the comparison would not be
//! strict; a predicate reading the Value at its default, 0, would keep all
//! four.

use crate::Result;
use crate::coollab_tests::Project;
use crate::test_definition::Authored;
use compiler::SharedModuleResolver;
use compiler::ir::UpdateRate;
use coollab_formats::ui_graph::{UiConnection, UiGraph, UiNode, UiNodeIndex};
use coollab_formats::{
    BuiltInSource, GRAPH_UI_NODE_PIN, GraphScene, InputDeclaration, OutputDeclaration, PlacedScene,
    UiNodeKind, ValueDeclaration, own_ui_node_value_key,
};
use coollab_scenes::SceneCopySource;
use runtime::NodeId;
use scene_format::{FileFormat, Scene, SceneHashes, SceneId, Scenes};
use slots::prelude::{NumberValue, Value};
use slots::{EditingSpec, SlotId, SlotPath, SlotType, ValueType};
use std::collections::BTreeSet;
use std::path::Path;

const ROOT: SceneId = SceneId::from_raw(0);
const ROWS: SceneId = SceneId::from_raw(1);
const FILTER: SceneId = SceneId::from_raw(2);
const X_GREATER_THAN_Y: SceneId = SceneId::from_raw(3);
const PAST_A_HALF: SceneId = SceneId::from_raw(4);

pub fn test() -> Result<Project> {
    let half = ui_node("half", UiNodeKind::Value(number_value("half")));
    let half_value = (
        own_ui_node_value_key(PAST_A_HALF, half.id),
        Value::Number(NumberValue(0.5)),
    );
    let past_a_half = UiGraph {
        scene: PAST_A_HALF,
        nodes: vec![
            ui_node("x", UiNodeKind::Input(number_input("x")?)),
            half,
            ui_node(
                "x greater than y",
                UiNodeKind::Scene(PlacedScene::new(X_GREATER_THAN_Y)),
            ),
            ui_node("keep", UiNodeKind::Output(bool_output("keep")?)),
        ],
        connections: vec![
            wire(0, GRAPH_UI_NODE_PIN, 2, "x")?,
            wire(1, GRAPH_UI_NODE_PIN, 2, "y")?,
            wire(2, "passes", 3, GRAPH_UI_NODE_PIN)?,
        ],
    };

    let mut filter = PlacedScene::new(FILTER);
    filter.picks.insert(SlotId::new("predicate")?, PAST_A_HALF);
    Ok(Project {
        graph: UiGraph {
            scene: ROOT,
            nodes: vec![
                ui_node("rows", UiNodeKind::Scene(PlacedScene::new(ROWS))),
                ui_node("filtered", UiNodeKind::Scene(filter)),
            ],
            connections: vec![wire(0, "table", 1, "table")?],
        },
        shown: UiNodeIndex(1),
        scenes: scenes(past_a_half)?,
        authored: Authored {
            values: vec![half_value],
            tables: Default::default(),
        },
    })
}

/// The CSV beside the test, as a project copies it when imported, Filter,
/// the comparison the predicate runs, a built-in scene only tests place, and
/// the predicate.
fn scenes(predicate: UiGraph) -> Result<Scenes> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/coollab_tests/built_in/filter_by_graph_scene/rows.csv");
    let rows = SceneCopySource::read(&path)?;
    let built_in = |id: &str| SceneCopySource::BuiltIn(BuiltInSource { id: id.to_owned() });
    let mut scenes = Scenes::new();
    for (id, name, source) in [
        (ROWS, "rows", rows),
        (FILTER, "Filter", built_in("table.filter")),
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
    let predicate = GraphScene::new(predicate, scenes.clone());
    scenes.insert_keeping_compiles(Scene::from_source(
        PAST_A_HALF,
        "past a half",
        SceneHashes::of_whole_source(0),
        predicate,
    ));
    Ok(scenes)
}

fn number_input(label: &str) -> Result<InputDeclaration> {
    Ok(InputDeclaration {
        id: SlotId::new(label)?,
        label: label.to_owned(),
        slot_type: SlotType::single(ValueType::Number),
        editing_spec: EditingSpec::default(),
        archetype_part: None,
    })
}

fn number_value(label: &str) -> ValueDeclaration {
    ValueDeclaration {
        label: label.to_owned(),
        slot_type: SlotType::single(ValueType::Number),
        editing_spec: EditingSpec::default(),
    }
}

fn bool_output(label: &str) -> Result<OutputDeclaration> {
    Ok(OutputDeclaration {
        id: SlotId::new(label)?,
        label: label.to_owned(),
        slot_type: SlotType::single(ValueType::Bool),
        archetype_part: None,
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
