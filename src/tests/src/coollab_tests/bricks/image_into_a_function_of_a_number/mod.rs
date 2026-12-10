//! The shipped Checkerboard wired into the `color` of a test Brick, a function of a number it
//! calls at a number of its own in each third of the top half, and at 0 and 1 averaged in the
//! bottom half: an image wired into a function input is read at the point the Brick is evaluated
//! at, whatever numbers its code passes. The picture: one black and white checkerboard, unbroken
//! across the thirds and the halves.

use crate::Result;
use crate::coollab_tests::{
    Project, copied_scene, image_output_node, shipped_brick, ui_node, wire,
};
use crate::test_definition::Authored;
use coollab_formats::ui_graph::{UiGraph, UiNodeIndex};
use coollab_formats::{GRAPH_UI_NODE_PIN, PlacedScene, UiNodeKind};
use scene_format::{SceneId, Scenes};

const ROOT: SceneId = SceneId::from_raw(0);
const CHECKERBOARD: SceneId = SceneId::from_raw(1);
const BANDED: SceneId = SceneId::from_raw(2);

pub fn test() -> Result<Project> {
    let graph = UiGraph::new(
        ROOT,
        vec![
            ui_node(
                "checkerboard",
                UiNodeKind::Scene(PlacedScene::new(CHECKERBOARD)),
            ),
            ui_node("banded", UiNodeKind::Scene(PlacedScene::new(BANDED))),
            image_output_node()?,
        ],
        vec![
            wire(0, "main", 1, "color")?,
            wire(1, "main", 2, GRAPH_UI_NODE_PIN)?,
        ],
    );
    let mut scenes = Scenes::new();
    scenes.insert_keeping_compiles(shipped_brick(CHECKERBOARD, "Checkerboard")?);
    scenes.insert_keeping_compiles(copied_scene(
        BANDED,
        "src/coollab_tests/bricks/image_into_a_function_of_a_number/banded.clbbrick",
    )?);
    Ok(Project {
        graph,
        shown: UiNodeIndex(2),
        scenes,
        authored: Authored {
            values: Vec::new(),
            tables: Default::default(),
        },
    })
}
