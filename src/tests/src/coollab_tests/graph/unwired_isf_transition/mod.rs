//! An ISF transition fading halfway from its start image to its end image, both left unwired: each
//! places the function standing in for its role, the start a Checkerboard and the end a Radial
//! Gradient, as a Brick transition's do - so the picture is the two, half each: the Checkerboard's
//! squares under a gradient black at the centre and white past a circle the image's height across.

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
const FADE: SceneId = SceneId::from_raw(1);
const CHECKERBOARD: SceneId = SceneId::from_raw(2);
const RADIAL_GRADIENT: SceneId = SceneId::from_raw(3);

pub fn test() -> Result<Project> {
    let fade = ui_node("fade", UiNodeKind::Scene(PlacedScene::new(FADE)));
    let image = ui_node(
        "image",
        UiNodeKind::Output(image_output(SlotType::RADIANCE_IMAGE)?),
    );
    let graph = UiGraph::new(
        ROOT,
        vec![fade, image],
        vec![wire(0, "image", 1, GRAPH_UI_NODE_PIN)?],
    );
    Ok(Project {
        graph,
        shown: UiNodeIndex(1),
        scenes: scenes()?,
        authored: Authored::default(),
    })
}

/// The ISF beside the test, and the shipped Checkerboard and Radial Gradient its defaults resolve
/// to, as a project copies them from the library.
fn scenes() -> Result<Scenes> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/coollab_tests/graph/unwired_isf_transition/fade.fs");
    let source = SceneCopySource::read(&path)?;
    let fade = Scene::from_source(
        FADE,
        "fade",
        SceneHashes::of_whole_source(source.version_hash()),
        source.with_modules(SharedModuleResolver::none()),
    );
    let defaults = BTreeMap::from([
        ("coollab::Checkerboard".parse()?, CHECKERBOARD),
        ("coollab::Radial Gradient".parse()?, RADIAL_GRADIENT),
    ]);
    let mut scenes = Scenes::new();
    scenes.insert_keeping_compiles(fade.with_default_function_copies(defaults));
    scenes.insert_keeping_compiles(shipped_brick(CHECKERBOARD, "Checkerboard")?);
    scenes.insert_keeping_compiles(shipped_brick(RADIAL_GRADIENT, "Radial Gradient")?);
    Ok(scenes)
}
