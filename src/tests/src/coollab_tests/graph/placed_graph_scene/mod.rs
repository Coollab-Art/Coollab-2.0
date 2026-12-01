//! A graph scene placed in another, with its Input wired: the child draws a
//! white disc of the radius its Number Input `radius` gives, through an ISF,
//! and gives it from its Image Output; the root wires a Number Value, 0.4,
//! into the UiNode placing the child, and shows its own Image Output. The
//! disc is 0.4 of the height in radius: what the wire carries. The pin of the
//! UiNode placing the child reads 0 with no wire, which would draw nothing.

use crate::Result;
use crate::coollab_tests::Project;
use crate::test_definition::Authored;
use compiler::SharedModuleResolver;
use compiler::ir::UpdateRate;
use coollab_formats::ui_graph::{UiConnection, UiGraph, UiNode, UiNodeIndex};
use coollab_formats::{
    GRAPH_UI_NODE_PIN, GraphScene, InputDeclaration, OutputDeclaration, PlacedScene, UiNodeKind,
    ValueDeclaration, own_ui_node_value_key,
};
use coollab_scenes::SceneCopySource;
use runtime::NodeId;
use scene_format::{FileFormat, Scene, SceneHashes, SceneId, Scenes};
use slots::prelude::{NumberValue, Value};
use slots::{EditingSpec, SlotId, SlotPath, SlotType, ValueType};
use std::collections::BTreeSet;
use std::path::Path;

const ROOT: SceneId = SceneId::from_raw(0);
const DISC: SceneId = SceneId::from_raw(1);
const CHILD: SceneId = SceneId::from_raw(2);

pub fn test() -> Result<Project> {
    let child = UiGraph {
        scene: CHILD,
        nodes: vec![
            ui_node("radius", UiNodeKind::Input(number_input("radius")?)),
            ui_node("disc", UiNodeKind::Scene(PlacedScene::new(DISC))),
            ui_node("child image", UiNodeKind::Output(image_output()?)),
        ],
        connections: vec![
            wire(0, GRAPH_UI_NODE_PIN, 1, "radius")?,
            wire(1, "image", 2, GRAPH_UI_NODE_PIN)?,
        ],
    };

    let size = ui_node("size", UiNodeKind::Value(number_value("size")));
    let size_value = (
        own_ui_node_value_key(ROOT, size.id),
        Value::Number(NumberValue(0.4)),
    );
    let root = UiGraph {
        scene: ROOT,
        nodes: vec![
            size,
            ui_node("child", UiNodeKind::Scene(PlacedScene::new(CHILD))),
            ui_node("image", UiNodeKind::Output(image_output()?)),
        ],
        connections: vec![
            wire(0, GRAPH_UI_NODE_PIN, 1, "radius")?,
            wire(1, "image", 2, GRAPH_UI_NODE_PIN)?,
        ],
    };
    Ok(Project {
        graph: root,
        shown: UiNodeIndex(2),
        scenes: scenes(child)?,
        authored: Authored {
            values: vec![size_value],
            tables: Default::default(),
        },
    })
}

/// The ISF beside the test, as a project copies it from the library, and the
/// child graph, running it.
fn scenes(child: UiGraph) -> Result<Scenes> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/coollab_tests/graph/placed_graph_scene/disc.fs");
    let source = SceneCopySource::read(&path)?;
    let mut scenes = Scenes::new();
    scenes.insert_keeping_compiles(Scene::from_source(
        DISC,
        "disc",
        SceneHashes::of_whole_source(source.version_hash()),
        source.with_modules(SharedModuleResolver::none()),
    ));
    let child = GraphScene::new(child, scenes.clone());
    scenes.insert_keeping_compiles(Scene::from_source(
        CHILD,
        "child",
        SceneHashes::of_whole_source(0),
        child,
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

fn image_output() -> Result<OutputDeclaration> {
    Ok(OutputDeclaration {
        id: SlotId::new("image")?,
        label: "image".to_owned(),
        slot_type: SlotType::RADIANCE_IMAGE,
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
