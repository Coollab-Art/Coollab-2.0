//! A particle scene of disks, its particles the rows of the Table beside the test, drawn by a
//! Sprites whose `sprite` is wired the Star beside the test, of radius 1: each particle drawn as
//! a white five-pointed star filling its sprite, one point up, stretched where its sides differ
//! (the wide one on the right) - the drawing changed, not the shape the scene collides as.

use super::{SPRITES, TableParticles};
use crate::Result;
use crate::coollab_tests::Project;
use compiler::SharedModuleResolver;
use compiler::particles::ParticleShape;
use coollab_formats::ui_graph::NodeId;
use coollab_formats::ui_graph::{UiConnection, UiNode, UiNodeIndex};
use coollab_formats::{BrickText, PlacedScene, StoredKind};
use scene_format::{FileFormat, Scene, SceneHashes, SceneId, Scenes};
use std::path::Path;

const STAR: SceneId = SceneId::from_raw(10);

pub fn test() -> Result<Project> {
    let star = BrickText::read(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/coollab_tests/particles/sprites_drawing_a_star/Star.clbbrick"),
    )?;
    let mut scenes = Scenes::new();
    scenes.insert_keeping_compiles(Scene::from_source(
        STAR,
        "Star",
        SceneHashes::of_whole_source(utils::stable_hash(star.text())),
        star.with_modules(SharedModuleResolver::none()),
    ));
    TableParticles {
        shape: ParticleShape::Disk,
        nodes: vec![
            UiNode::new(
                NodeId::new(0, 3),
                "star",
                StoredKind::Scene(PlacedScene::new(STAR)),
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
    .project("sprites_drawing_a_star", "sizes.csv")
}
