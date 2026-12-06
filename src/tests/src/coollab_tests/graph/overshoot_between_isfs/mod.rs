//! An ISF rendering into a FLOAT pass a grey ramp four times brighter than
//! white at its right edge, a `Color` past 1, wired into an ISF
//! showing a quarter of what it reads: the ramp from black to white. The
//! overshoot crosses the wire kept, as an ISF's image input reads it in a
//! float width; clamped into [0, 1] on the way, the ramp would stop at a
//! quarter of the way, a flat dark grey beyond.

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
const BRIGHT_RAMP: SceneId = SceneId::from_raw(1);
const QUARTER: SceneId = SceneId::from_raw(2);

pub fn test() -> Result<Project> {
    let ramp = ui_node(
        "bright ramp",
        UiNodeKind::Scene(PlacedScene::new(BRIGHT_RAMP)),
    );
    let quarter = ui_node("quarter", UiNodeKind::Scene(PlacedScene::new(QUARTER)));
    let image = ui_node(
        "image",
        UiNodeKind::Output(image_output(SlotType::RADIANCE_IMAGE)?),
    );
    let graph = UiGraph {
        scene: ROOT,
        nodes: vec![ramp, quarter, image],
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

/// The ISFs beside the test, as a project copies them from the library.
fn scenes() -> Result<Scenes> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/coollab_tests/graph/overshoot_between_isfs");
    let mut scenes = Scenes::new();
    for (id, name) in [(BRIGHT_RAMP, "bright_ramp"), (QUARTER, "quarter")] {
        let source = SceneCopySource::read(&folder.join(format!("{name}.fs")))?;
        scenes.insert_keeping_compiles(Scene::from_source(
            id,
            name,
            SceneHashes::of_whole_source(source.version_hash()),
            source.with_modules(SharedModuleResolver::none()),
        ));
    }
    Ok(scenes)
}
