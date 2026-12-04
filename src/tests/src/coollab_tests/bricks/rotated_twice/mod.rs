//! The shipped Checkerboard wired into the point of a shipped Rotate, itself wired into another's:
//! a Rotate turns a point, so by the domain rule each is the image wired into it read at the point
//! it turns, an image itself. The picture: the Checkerboard's white squares on transparent, a
//! quarter of the image's height wide (its default size, 0.25, in a frame 2 high), turned by 60
//! degrees about the middle of the image (each Rotate's default angle, 30 degrees).

use super::{image_output, placing, scenes, shipped, wire};
use crate::Result;
use crate::coollab_tests::Project;
use crate::test_definition::Authored;
use coollab_formats::GRAPH_UI_NODE_PIN;
use coollab_formats::ui_graph::{UiGraph, UiNodeIndex};
use scene_format::SceneId;

const ROOT: SceneId = SceneId::from_raw(0);
const CHECKERBOARD: SceneId = SceneId::from_raw(1);
const ROTATE: SceneId = SceneId::from_raw(2);

pub fn test() -> Result<Project> {
    let graph = UiGraph {
        scene: ROOT,
        nodes: vec![
            placing("checkerboard", CHECKERBOARD),
            placing("first", ROTATE),
            placing("second", ROTATE),
            image_output()?,
        ],
        connections: vec![
            wire(0, "main", 1, "point")?,
            wire(1, "main", 2, "point")?,
            wire(2, "main", 3, GRAPH_UI_NODE_PIN)?,
        ],
    };
    Ok(Project {
        graph,
        shown: UiNodeIndex(3),
        scenes: scenes(&[
            (CHECKERBOARD, "Checkerboard", shipped("Checkerboard")),
            (ROTATE, "Rotate", shipped("Rotate")),
        ])?,
        authored: Authored::default(),
    })
}
