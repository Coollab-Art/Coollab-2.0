//! A PNG, a `Color` in 8 bits, wired into an ISF blurring it, an Image
//! Output giving what the ISF shows: the test pattern, softened, as bright
//! as the file. A no-regression guard for the 8-bit case: the ISF reads the
//! file as a function and renders in 16-bit floats, and nothing is tonemapped
//! - a `Color` never is, and the output declares one.

use crate::Result;
use crate::coollab_tests::Project;
use crate::coollab_tests::{image_output, ui_node, wire};
use crate::test_definition::Authored;
use compiler::SharedModuleResolver;
use coollab_formats::ui_graph::{UiGraph, UiNodeIndex};
use coollab_formats::{GRAPH_UI_NODE_PIN, PlacedScene, UiNodeKind};
use coollab_scenes::SceneCopySource;
use scene_format::{FileFormat, Scene, SceneHashes, SceneId, Scenes};
use slots::SlotType;
use std::path::Path;

const ROOT: SceneId = SceneId::from_raw(0);
const PATTERN: SceneId = SceneId::from_raw(1);
const BLUR: SceneId = SceneId::from_raw(2);

pub fn test() -> Result<Project> {
    let pattern = ui_node("pattern", UiNodeKind::Scene(PlacedScene::new(PATTERN)));
    let blur = ui_node("blur", UiNodeKind::Scene(PlacedScene::new(BLUR)));
    let image = ui_node(
        "image",
        UiNodeKind::Output(image_output(SlotType::RADIANCE_IMAGE)?),
    );
    let graph = UiGraph {
        scene: ROOT,
        nodes: vec![pattern, blur, image],
        connections: vec![
            wire(0, "image", 1, "input_image")?,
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

/// The test pattern and the ISF, as a project copies them from the library.
fn scenes() -> Result<Scenes> {
    let tests = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut scenes = Scenes::new();
    for (id, name, path) in [
        (
            PATTERN,
            "pattern",
            tests.join("test-images/test_pattern_small.png"),
        ),
        (
            BLUR,
            "blur",
            tests.join("src/coollab_tests/graph/png_through_isf_blur/blur.fs"),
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
    Ok(scenes)
}
