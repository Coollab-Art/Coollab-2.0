//! An ISF showing its image over red, its image input left unwired: an
//! unwired image input reads transparent, so the picture is all red - black,
//! opaque, would hide the red. Whether the input is a placed scene's pin
//! nothing is wired into or an Input UiNode of a graph shown on its own,
//! nothing feeding it.

use crate::Result;
use crate::coollab_tests::Project;
use crate::coollab_tests::{image_output, ui_node, wire};
use crate::test_definition::Authored;
use compiler::SharedModuleResolver;
use coollab_formats::ui_graph::{UiGraph, UiNodeIndex};
use coollab_formats::{GRAPH_UI_NODE_PIN, InputDeclaration, PlacedScene, UiNodeKind};
use coollab_scenes::SceneCopySource;
use scene_format::{FileFormat, Scene, SceneHashes, SceneId, Scenes};
use slots::{EditingSpec, SlotId, SlotType};
use std::path::Path;

const ROOT: SceneId = SceneId::from_raw(0);
const OVER_RED: SceneId = SceneId::from_raw(1);

/// The ISF's image input wired nothing.
pub fn test_unwired_scene_input() -> Result<Project> {
    let over_red = ui_node("over red", UiNodeKind::Scene(PlacedScene::new(OVER_RED)));
    let image = ui_node(
        "image",
        UiNodeKind::Output(image_output(SlotType::RADIANCE_IMAGE)?),
    );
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
    let image = ui_node(
        "image",
        UiNodeKind::Output(image_output(SlotType::RADIANCE_IMAGE)?),
    );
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
