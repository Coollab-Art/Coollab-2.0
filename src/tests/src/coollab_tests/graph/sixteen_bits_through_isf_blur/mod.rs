//! A 16-bit PNG, a grey ramp from 0.50 to 0.52 across its 128 pixels,
//! blurred by an ISF with no format of its own, then stretched by a second
//! ISF from those greys to black to white: a smooth ramp, in fine steps. The
//! blur reads the file as a function and renders in 16-bit floats, so the
//! subtle ramp crosses it with its precision: were the blur to
//! render in 8 bits, it would hold 6 greys, stretched into wide bands.
//! `gradient.png` is written by numpy and
//! Pillow: `numpy.round((0.50 + 0.02 * x / 127) * 65535)` for each column
//! `x`, saved as `I;16`.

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
const GRADIENT: SceneId = SceneId::from_raw(1);
const BLUR: SceneId = SceneId::from_raw(2);
const STRETCH: SceneId = SceneId::from_raw(3);

pub fn test() -> Result<Project> {
    let gradient = ui_node("gradient", UiNodeKind::Scene(PlacedScene::new(GRADIENT)));
    let blur = ui_node("blur", UiNodeKind::Scene(PlacedScene::new(BLUR)));
    let stretch = ui_node("stretch", UiNodeKind::Scene(PlacedScene::new(STRETCH)));
    let image = ui_node(
        "image",
        UiNodeKind::Output(image_output(SlotType::RADIANCE_IMAGE)?),
    );
    let graph = UiGraph {
        scene: ROOT,
        nodes: vec![gradient, blur, stretch, image],
        connections: vec![
            wire(0, "image", 1, "input_image")?,
            wire(1, "image", 2, "input_image")?,
            wire(2, "image", 3, GRAPH_UI_NODE_PIN)?,
        ],
    };
    Ok(Project {
        graph,
        shown: UiNodeIndex(3),
        scenes: scenes()?,
        authored: Authored::default(),
    })
}

/// The PNG and the ISFs beside the test, as a project copies them from the
/// library.
fn scenes() -> Result<Scenes> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/coollab_tests/graph/sixteen_bits_through_isf_blur");
    let mut scenes = Scenes::new();
    for (id, name, file) in [
        (GRADIENT, "gradient", "gradient.png"),
        (BLUR, "blur", "blur.fs"),
        (STRETCH, "stretch", "stretch.fs"),
    ] {
        let source = SceneCopySource::read(&folder.join(file))?;
        scenes.insert_keeping_compiles(Scene::from_source(
            id,
            name,
            SceneHashes::of_whole_source(source.version_hash()),
            source.with_modules(SharedModuleResolver::none()),
        ));
    }
    Ok(scenes)
}
