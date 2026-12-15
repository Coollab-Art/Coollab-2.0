//! A particle scene of disks, its particles the rows of the Table beside the test, drawn by a
//! Sprites whose `sprite` is wired the shipped Checkerboard: an image, evaluated at each pixel of
//! each sprite in its own frame, from -1 to 1 across it - each sprite a square of 8 by 8 cells
//! (the Checkerboard's squares a quarter of a unit), white and black, a cell's corner at its
//! centre; stretched where its sides differ, smaller in the small one, each cell's edge sharp.

use super::{SPRITES, TableParticles};
use crate::Result;
use crate::coollab_tests::Project;
use crate::coollab_tests::shipped_brick;
use compiler::particles::ParticleShape;
use coollab_formats::ui_graph::NodeId;
use coollab_formats::ui_graph::{UiConnection, UiNode, UiNodeIndex};
use coollab_formats::{PlacedScene, StoredKind};
use scene_format::{SceneId, Scenes};

const CHECKERBOARD: SceneId = SceneId::from_raw(10);

pub fn test() -> Result<Project> {
    let mut scenes = Scenes::new();
    scenes.insert_keeping_compiles(shipped_brick(CHECKERBOARD, "Checkerboard")?);
    TableParticles {
        shape: ParticleShape::Disk,
        nodes: vec![
            UiNode::new(
                NodeId::new(0, 3),
                "checkerboard",
                StoredKind::Scene(PlacedScene::new(CHECKERBOARD)),
            ),
            UiNode::new(
                NodeId::new(0, 4),
                "sprites",
                StoredKind::Scene(PlacedScene::new(SPRITES)),
            ),
        ],
        connections: vec![UiConnection::new(
            UiNodeIndex(2),
            "main",
            UiNodeIndex(3),
            "sprite",
        )?],
        scenes,
        values: Vec::new(),
    }
    .project("sprites_drawing_a_checkerboard", "sizes.csv")
}
