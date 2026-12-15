//! A particle scene of squares, its particles the rows of `rectangles`' Table, drawn by a Sprites
//! placed in it with nothing wired into its `sprite`: the scene feeds it its particles' shape, so
//! each is drawn as the rectangle of sides its size, axis-aligned, its edges crisp - the image
//! `rectangles` draws with no renderer placed.

use super::{SPRITES, TableParticles};
use crate::Result;
use crate::coollab_tests::Project;
use compiler::particles::ParticleShape;
use coollab_formats::ui_graph::NodeId;
use coollab_formats::ui_graph::UiNode;
use coollab_formats::{PlacedScene, StoredKind};
use scene_format::Scenes;

pub fn test() -> Result<Project> {
    TableParticles {
        shape: ParticleShape::Square,
        nodes: vec![UiNode::new(
            NodeId::new(0, 3),
            "sprites",
            StoredKind::Scene(PlacedScene::new(SPRITES)),
        )],
        connections: Vec::new(),
        scenes: Scenes::new(),
        values: Vec::new(),
    }
    .project("rectangles", "sizes.csv")
}
