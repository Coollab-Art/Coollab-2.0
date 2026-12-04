//! A noise wired into the shipped Disk's radius, which takes one length: the noise, a length of
//! a position, is lifted - the Disk reads it at the position it is computed at, its own, and
//! becomes a shape of a radius varying around it. The picture: a white flower on transparent,
//! centred, six rounded petals, its radius swinging between 0.25 and 0.45 of half the image's
//! height (the noise's `0.35 + 0.1 * cos(6 * angle)`), a petal pointing right.

use super::{image_output, placing, scenes, shipped, wire};
use crate::Result;
use crate::coollab_tests::Project;
use crate::test_definition::Authored;
use coollab_formats::GRAPH_UI_NODE_PIN;
use coollab_formats::ui_graph::{UiGraph, UiNodeIndex};
use scene_format::SceneId;
use std::path::Path;

const ROOT: SceneId = SceneId::from_raw(0);
const NOISE: SceneId = SceneId::from_raw(1);
const DISK: SceneId = SceneId::from_raw(2);

pub fn test() -> Result<Project> {
    let graph = UiGraph {
        scene: ROOT,
        nodes: vec![
            placing("noise", NOISE),
            placing("disk", DISK),
            image_output()?,
        ],
        connections: vec![
            wire(0, "main", 1, "radius")?,
            wire(1, "main", 2, GRAPH_UI_NODE_PIN)?,
        ],
    };
    let noise = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/coollab_tests/bricks/noise_radius_disk/petals.clbbrick");
    Ok(Project {
        graph,
        shown: UiNodeIndex(2),
        scenes: scenes(&[(NOISE, "petals", noise), (DISK, "Disk", shipped("Disk"))])?,
        authored: Authored::default(),
    })
}
