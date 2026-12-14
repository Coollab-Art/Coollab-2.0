//! The shipped Screen placed alone, nothing wired into its two images: each places the function
//! standing in for its role, the `over` a Radial Gradient and the `under` a Checkerboard, so the
//! picture shows what a screen does - the gradient, black at the centre and white past a circle the
//! image's height across, lightening the Checkerboard's black squares, white where either is white.

use crate::Result;
use crate::coollab_tests::{Project, add_shipped_brick, image_output_node, ui_node, wire};
use crate::test_definition::Authored;
use coollab_formats::ui_graph::{UiGraph, UiNodeIndex};
use coollab_formats::{GRAPH_UI_NODE_PIN, PlacedScene, UiNodeKind};
use scene_format::{SceneId, Scenes};

const ROOT: SceneId = SceneId::from_raw(0);
const SCREEN: SceneId = SceneId::from_raw(1);

pub fn test() -> Result<Project> {
    let graph = UiGraph::new(
        ROOT,
        vec![
            ui_node("screen", UiNodeKind::Scene(PlacedScene::new(SCREEN))),
            image_output_node()?,
        ],
        vec![wire(0, "main", 1, GRAPH_UI_NODE_PIN)?],
    );
    Ok(Project {
        graph,
        shown: UiNodeIndex(1),
        scenes: scenes()?,
        authored: Authored::default(),
    })
}

/// The shipped Screen, and the copies of the shipped Checkerboard and Radial Gradient its
/// defaults resolve to, as a project copies them along with it.
fn scenes() -> Result<Scenes> {
    let mut scenes = Scenes::new();
    add_shipped_brick(&mut scenes, SCREEN, "Screen Blend")?;
    Ok(scenes)
}
