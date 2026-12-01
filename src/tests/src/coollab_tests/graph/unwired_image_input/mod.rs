//! An ISF showing its image over red, its image input left unwired: an
//! unwired image input reads transparent, so the picture is all red - black,
//! opaque, would hide the red. Whether the input is a placed scene's pin
//! nothing is wired into or an Input UiNode of a graph shown on its own,
//! nothing feeding it.

use crate::Result;
use crate::coollab_tests::Project;
use crate::test_definition::Authored;
use compiler::SharedModuleResolver;
use compiler::ir::UpdateRate;
use coollab_formats::ui_graph::{UiConnection, UiGraph, UiNode, UiNodeIndex};
use coollab_formats::{
    GRAPH_UI_NODE_PIN, InputDeclaration, OutputDeclaration, PlacedScene, UiNodeKind,
};
use coollab_scenes::SceneCopySource;
use runtime::NodeId;
use scene_format::{FileFormat, Scene, SceneHashes, SceneId, Scenes};
use slots::{EditingSpec, SlotId, SlotPath, SlotType};
use std::collections::BTreeSet;
use std::path::Path;

const ROOT: SceneId = SceneId::from_raw(0);
const OVER_RED: SceneId = SceneId::from_raw(1);

/// The ISF's image input wired nothing.
pub fn test_unwired_scene_input() -> Result<Project> {
    let over_red = ui_node("over red", UiNodeKind::Scene(PlacedScene::new(OVER_RED)));
    let image = ui_node("image", UiNodeKind::Output(image_output()?));
    let graph = UiGraph {
        scene: ROOT,
        nodes: vec![over_red, image],
        connections: vec![wire(0, "image", 1, GRAPH_UI_NODE_PIN)?],
    };
    Ok(Project {
        graph,
        shown: UiNodeIndex(1),
        scenes: scenes()?,
        authored: Authored::default(),
    })
}

/// The ISF's image input wired from an Input UiNode, which the graph shown
/// on its own feeds nothing.
pub fn test_input_ui_node() -> Result<Project> {
    let source = ui_node("source", UiNodeKind::Input(image_input()?));
    let over_red = ui_node("over red", UiNodeKind::Scene(PlacedScene::new(OVER_RED)));
    let image = ui_node("image", UiNodeKind::Output(image_output()?));
    let graph = UiGraph {
        scene: ROOT,
        nodes: vec![source, over_red, image],
        connections: vec![
            wire(0, GRAPH_UI_NODE_PIN, 1, "input_image")?,
            wire(1, "image", 2, GRAPH_UI_NODE_PIN)?,
        ],
    };
    Ok(Project {
        graph,
        shown: UiNodeIndex(2),
        scenes: scenes()?,
        authored: Authored::default(),
    })
}

/// The ISF beside the test, as a project copies it from the library.
fn scenes() -> Result<Scenes> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/coollab_tests/graph/unwired_image_input/over_red.fs");
    let source = SceneCopySource::read(&path)?;
    let mut scenes = Scenes::new();
    scenes.insert_keeping_compiles(Scene::from_source(
        OVER_RED,
        "over red",
        SceneHashes::of_whole_source(source.version_hash()),
        source.with_modules(SharedModuleResolver::none()),
    ));
    Ok(scenes)
}

fn image_input() -> Result<InputDeclaration> {
    Ok(InputDeclaration {
        id: SlotId::new("source")?,
        label: "source".to_owned(),
        slot_type: SlotType::RADIANCE_IMAGE,
        editing_spec: EditingSpec::default(),
        archetype_part: None,
    })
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
/// of the one at `to`, converting as the wire does by default.
fn wire(from: usize, output: &str, to: usize, input: &str) -> Result<UiConnection> {
    Ok(UiConnection {
        from: UiNodeIndex(from),
        from_output: SlotPath::parse(output)?,
        to: UiNodeIndex(to),
        to_input: SlotPath::parse(input)?,
        conversion: None,
    })
}
