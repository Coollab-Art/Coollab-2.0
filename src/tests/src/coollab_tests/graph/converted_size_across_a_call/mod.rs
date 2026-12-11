//! An HDR photo, `Radiance`, wired into a graph scene whose image input
//! reads `Color`s, so the wire converts it, as code, before the call. Inside,
//! an ISF shows `IMG_SIZE` of what it reads as red and green, in units of
//! 2048 pixels. The converted function crosses the call with the photo as
//! its capture, and the ISF still reads the photo's own 1024x512 texels -
//! (0.5, 0.25) - never the frame it renders at.

use crate::Result;
use crate::coollab_tests::Project;
use crate::coollab_tests::{image_output, ui_node, wire};
use crate::test_definition::Authored;
use compiler::SharedModuleResolver;
use coollab_formats::ui_graph::{UiGraph, UiNodeIndex};
use coollab_formats::{GRAPH_UI_NODE_PIN, GraphScene, InputDeclaration, PlacedScene, UiNodeKind};
use coollab_scenes::SceneCopySource;
use scene_format::{FileFormat, Scene, SceneHashes, SceneId, Scenes};
use slots::{EditingSpec, LeafType, SlotId, SlotType};
use std::path::Path;

const ROOT: SceneId = SceneId::from_raw(0);
const PHOTO: SceneId = SceneId::from_raw(1);
const CHILD: SceneId = SceneId::from_raw(2);
const IMAGE_SIZE: SceneId = SceneId::from_raw(3);

pub fn test() -> Result<Project> {
    let child = UiGraph::new(
        CHILD,
        vec![
            ui_node("source", UiNodeKind::Input(image_input()?)),
            ui_node(
                "image size",
                UiNodeKind::Scene(PlacedScene::new(IMAGE_SIZE)),
            ),
            ui_node(
                "child image",
                UiNodeKind::Output(image_output(SlotType::Leaf(LeafType::IMAGE))?),
            ),
        ],
        vec![
            wire(0, GRAPH_UI_NODE_PIN, 1, "input_image")?,
            wire(1, "image", 2, GRAPH_UI_NODE_PIN)?,
        ],
    );
    let root = UiGraph::new(
        ROOT,
        vec![
            ui_node("photo", UiNodeKind::Scene(PlacedScene::new(PHOTO))),
            ui_node("child", UiNodeKind::Scene(PlacedScene::new(CHILD))),
            ui_node(
                "image",
                UiNodeKind::Output(image_output(SlotType::RADIANCE_IMAGE)?),
            ),
        ],
        vec![
            wire(0, "image", 1, "source")?,
            wire(1, "image", 2, GRAPH_UI_NODE_PIN)?,
        ],
    );
    Ok(Project {
        graph: root,
        shown: UiNodeIndex(2),
        scenes: scenes(child)?,
        authored: Authored::default(),
    })
}

/// The photo - the model tests' own - and the ISF, as a project copies them
/// from the library, and the child graph placing the ISF.
fn scenes(child: UiGraph) -> Result<Scenes> {
    let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut scenes = Scenes::new();
    for (id, name, path) in [
        (
            PHOTO,
            "photo",
            tests.join("model_tests/spruit_sunrise_1k_HDR.hdr"),
        ),
        (
            IMAGE_SIZE,
            "image size",
            tests.join("coollab_tests/graph/converted_size_across_a_call/image_size.fs"),
        ),
    ] {
        let source = SceneCopySource::read(&path)?;
        scenes.insert_keeping_compiles(Scene::from_source(
            id,
            name,
            SceneHashes::of_whole_source(source.version_hash()),
            source.with_modules(SharedModuleResolver::none()),
        ));
    }
    let child = GraphScene::new(child, scenes.clone());
    scenes.insert_keeping_compiles(Scene::from_source(
        CHILD,
        "child",
        SceneHashes::of_whole_source(0),
        child,
    ));
    Ok(scenes)
}

/// Reads `Color`s, so what is wired into it converts before the call.
fn image_input() -> Result<InputDeclaration> {
    Ok(InputDeclaration {
        id: SlotId::new("source")?,
        label: "source".to_owned(),
        slot_type: SlotType::Leaf(LeafType::IMAGE),
        editing_spec: EditingSpec::default(),
        archetype_part: None,
    })
}
