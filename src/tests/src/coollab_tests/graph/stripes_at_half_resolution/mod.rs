//! An ISF drawing vertical stripes 8 of its pixels wide into an image Output, at a resolution
//! scale of 50%: the UiNode placing it, or the whole scene. What the UiNode places inherits its
//! render size - the graph's halved - so the ISF's pixels are twice the image's: the picture holds
//! stripes 16 pixels wide, black first, their edges softened by the half-size image sampled at
//! full size. At the graph's own resolution they would be 8 pixels wide, sharp.

use crate::Result;
use crate::coollab_tests::{Project, copied_scene, image_output_node, ui_node, wire};
use crate::test_definition::Authored;
use coollab_formats::ui_graph::{UiGraph, UiNodeIndex};
use coollab_formats::{GRAPH_UI_NODE_PIN, PlacedScene, StoredKind};
use scene_format::{SceneId, Scenes};
use slots::ResolutionScale;
use utils::OptionExt;

const STRIPES: SceneId = SceneId::from_raw(1);

/// The UiNode placing the ISF at 50%.
pub fn test_ui_node_at_half() -> Result<Project> {
    stripes(0.5, 1.)
}

/// The scene at 50%, its UiNodes at their own scale: its output stored at half its render size.
pub fn test_scene_at_half() -> Result<Project> {
    stripes(1., 0.5)
}

/// The stripes placed by a UiNode at `node_scale`, in a scene at `scene_scale`.
fn stripes(node_scale: f64, scene_scale: f64) -> Result<Project> {
    let mut stripes = ui_node("stripes", StoredKind::Scene(PlacedScene::new(STRIPES)));
    (stripes
        .placement_mut()
        .internal_context("Stripes places no scene")?
        .quality)
        .resolution_scale = ResolutionScale::new(node_scale)?;
    let graph = UiGraph {
        resolution_scale: ResolutionScale::new(scene_scale)?,
        ..UiGraph::new(
            SceneId::from_raw(0),
            vec![stripes, image_output_node()?],
            vec![wire(0, "image", 1, GRAPH_UI_NODE_PIN)?],
        )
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
