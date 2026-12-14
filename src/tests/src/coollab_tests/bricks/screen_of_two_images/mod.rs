//! The shipped Screen blending two images: a Disk over a Checkerboard. Its colours are single
//! values, each a role input, so each image wired into one is lifted, and both, functions of a
//! position, merge into the one it is computed at: the Screen becomes an image. The picture: the
//! Checkerboard's white squares on black, a quarter of the image's height wide, and over them the
//! Disk drawn white, centred, half the image's height across: screening white over anything gives
//! white, and over black the Disk itself.

use crate::Result;
use crate::coollab_tests::Project;
use crate::coollab_tests::{image_output_node, shipped_brick, ui_node, wire};
use crate::test_definition::Authored;
use coollab_formats::GRAPH_UI_NODE_PIN;
use coollab_formats::ui_graph::UiNode;
use coollab_formats::ui_graph::{UiGraph, UiNodeIndex};
use coollab_formats::{PlacedScene, UiNodeKind};
use scene_format::SceneId;
use scene_format::Scenes;

const ROOT: SceneId = SceneId::from_raw(0);
const DISK: SceneId = SceneId::from_raw(1);
const CHECKERBOARD: SceneId = SceneId::from_raw(2);
const SCREEN: SceneId = SceneId::from_raw(3);

pub fn test() -> Result<Project> {
    let graph = UiGraph::new(
        ROOT,
        vec![
            placing("disk", DISK),
            placing("checkerboard", CHECKERBOARD),
            placing("screen", SCREEN),
            image_output_node()?,
        ],
        vec![
            wire(0, "main", 2, "over")?,
            wire(1, "main", 2, "under")?,
            wire(2, "main", 3, GRAPH_UI_NODE_PIN)?,
        ],
    );
    let mut scenes = Scenes::new();
    for (id, name) in [
        (DISK, "Disk"),
        (CHECKERBOARD, "Checkerboard"),
        (SCREEN, "Screen Blend"),
    ] {
        scenes.insert_keeping_compiles(shipped_brick(id, name)?);
    }
    Ok(Project {
        graph,
        shown: UiNodeIndex(3),
        scenes,
        authored: Authored::default(),
    })
}

/// A UiNode placing the scene `scene`, labelled `label`.
fn placing(label: &str, scene: SceneId) -> UiNode {
    ui_node(label, UiNodeKind::Scene(PlacedScene::new(scene)))
}
