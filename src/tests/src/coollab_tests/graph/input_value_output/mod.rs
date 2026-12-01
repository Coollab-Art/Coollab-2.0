//! A graph scene's own UiNodes: a Number Input `radius` and a Color Value
//! wired into an ISF drawing a disc, whose image an Image Output gives - the
//! UiNode the preview shows. The Input gives the default set on it, 0.3, and
//! the Value its orange, both read through the value store as the editor
//! writes them from its document: a disc 0.3 of the height in radius, orange,
//! centered on black. Read at their types' defaults instead, the radius would
//! be 0 and the picture black.

use crate::Result;
use crate::coollab_tests::Project;
use crate::test_definition::Authored;
use compiler::SharedModuleResolver;
use compiler::ir::UpdateRate;
use coollab_formats::ui_graph::{UiConnection, UiGraph, UiNode, UiNodeIndex};
use coollab_formats::{
    GRAPH_UI_NODE_PIN, InputDeclaration, OutputDeclaration, PlacedScene, UiNodeKind,
    ValueDeclaration, own_ui_node_value_key,
};
use coollab_scenes::SceneCopySource;
use runtime::NodeId;
use scene_format::{FileFormat, Scene, SceneHashes, SceneId, Scenes};
use slots::prelude::{ColorValue, NumberValue, Value};
use slots::{EditingSpec, LeafType, SlotId, SlotPath, SlotType, ValueType};
use std::collections::BTreeSet;
use std::path::Path;

const ROOT: SceneId = SceneId::from_raw(0);
const DISC: SceneId = SceneId::from_raw(1);

pub fn test() -> Result<Project> {
    let radius = ui_node("radius", UiNodeKind::Input(number_input("radius")?));
    let color = ui_node("color", UiNodeKind::Value(color_value()));
    let disc = ui_node("disc", UiNodeKind::Scene(PlacedScene::new(DISC)));
    let image = ui_node("image", UiNodeKind::Output(image_output()?));
    let authored = Authored {
        values: vec![
            (
                own_ui_node_value_key(ROOT, radius.id),
                Value::Number(NumberValue(0.3)),
            ),
            (
                own_ui_node_value_key(ROOT, color.id),
                Value::Color(ColorValue::new(1.0, 0.45, 0.0, 1.0)),
            ),
        ],
        tables: Default::default(),
    };
    let graph = UiGraph {
        scene: ROOT,
        nodes: vec![radius, color, disc, image],
        connections: vec![
            wire(0, GRAPH_UI_NODE_PIN, 2, "radius")?,
            wire(1, GRAPH_UI_NODE_PIN, 2, "color")?,
            wire(2, "image", 3, GRAPH_UI_NODE_PIN)?,
        ],
    };
    Ok(Project {
        graph,
        shown: UiNodeIndex(3),
        scenes: scenes()?,
        authored,
    })
}

/// The ISF beside the test, as a project copies it from the library.
fn scenes() -> Result<Scenes> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/coollab_tests/graph/input_value_output/disc.fs");
    let source = SceneCopySource::read(&path)?;
    let mut scenes = Scenes::new();
    scenes.insert_keeping_compiles(Scene::from_source(
        DISC,
        "disc",
        SceneHashes::of_whole_source(source.version_hash()),
        source.with_modules(SharedModuleResolver::none()),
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

/// A colour with its alpha, the Color the nodes menu offers.
fn color_value() -> ValueDeclaration {
    ValueDeclaration {
        label: "color".to_owned(),
        slot_type: SlotType::Leaf(LeafType::single(ValueType::Color).with_alpha()),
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
