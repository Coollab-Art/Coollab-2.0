//! An ISF drawing vertical stripes 8 of its pixels wide, placed by a UiNode at a resolution scale
//! of 50%, into an image Output. What the UiNode places inherits its render size - the graph's
//! halved - so the ISF's pixels are twice the image's: the picture holds stripes 16 pixels wide,
//! black first, their edges softened by the half-size image sampled at full size. At the graph's
//! own resolution they would be 8 pixels wide, sharp.

use crate::Result;
use crate::coollab_tests::{Project, copied_scene, image_output_node, ui_node, wire};
use crate::test_definition::Authored;
use coollab_formats::ui_graph::{UiGraph, UiNodeIndex};
use coollab_formats::{GRAPH_UI_NODE_PIN, PlacedScene, UiNodeKind};
use scene_format::{SceneId, Scenes};

const STRIPES: SceneId = SceneId::from_raw(1);

pub fn test() -> Result<Project> {
    let mut stripes = ui_node("stripes", UiNodeKind::Scene(PlacedScene::new(STRIPES)));
    stripes.resolution_scale = 0.5;
    let graph = UiGraph {
        scene: SceneId::from_raw(0),
        nodes: vec![stripes, image_output_node()?],
        connections: vec![wire(0, "image", 1, GRAPH_UI_NODE_PIN)?],
    };
    let mut scenes = Scenes::new();
    scenes.insert_keeping_compiles(copied_scene(
        STRIPES,
        "src/coollab_tests/graph/stripes_at_half_resolution/stripes.fs",
    )?);
    Ok(Project {
        graph,
        shown: UiNodeIndex(1),
        scenes,
        authored: Authored::default(),
    })
}
