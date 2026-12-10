//! An ISF showing its image over red, its image input left unwired: it places the Checkerboard, an
//! image's default function, as a Brick's image input does - so the picture is the Checkerboard,
//! the red showing only where it is transparent.

use crate::Result;
use crate::coollab_tests::{Project, image_output, shipped_brick, ui_node, wire};
use crate::test_definition::Authored;
use compiler::SharedModuleResolver;
use coollab_formats::ui_graph::{UiGraph, UiNodeIndex};
use coollab_formats::{GRAPH_UI_NODE_PIN, PlacedScene, UiNodeKind};
use coollab_scenes::SceneCopySource;
use scene_format::{FileFormat, Scene, SceneHashes, SceneId, Scenes};
use slots::SlotType;
use std::collections::BTreeMap;
use std::path::Path;

const ROOT: SceneId = SceneId::from_raw(0);
const OVER_RED: SceneId = SceneId::from_raw(1);
const CHECKERBOARD: SceneId = SceneId::from_raw(2);

pub fn test() -> Result<Project> {
    let over_red = ui_node("over red", UiNodeKind::Scene(PlacedScene::new(OVER_RED)));
    let image = ui_node(
        "image",
        UiNodeKind::Output(image_output(SlotType::RADIANCE_IMAGE)?),
    );
    let graph = UiGraph::new(
        ROOT,
        vec![over_red, image],
        vec![wire(0, "image", 1, GRAPH_UI_NODE_PIN)?],
    );
    Ok(Project {
        graph,
        shown: UiNodeIndex(1),
        scenes: scenes()?,
        authored: Authored::default(),
    })
}

/// The ISF of `unwired_image_input`, and the shipped Checkerboard its default resolves to, as a
/// project copies them from the library.
fn scenes() -> Result<Scenes> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/coollab_tests/graph/unwired_image_input/over_red.fs");
    let source = SceneCopySource::read(&path)?;
    let over_red = Scene::from_source(
        OVER_RED,
        "over red",
        SceneHashes::of_whole_source(source.version_hash()),
        source.with_modules(SharedModuleResolver::none()),
    );
    let defaults = BTreeMap::from([("coollab::Checkerboard".parse()?, CHECKERBOARD)]);
    let mut scenes = Scenes::new();
    scenes.insert_keeping_compiles(over_red.with_default_function_copies(defaults));
    scenes.insert_keeping_compiles(shipped_brick(CHECKERBOARD, "Checkerboard")?);
    Ok(scenes)
}
