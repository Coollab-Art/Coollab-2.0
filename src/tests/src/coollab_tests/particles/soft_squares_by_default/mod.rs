//! A particle scene of squares, its particles the rows of the Table beside the test, each sprite
//! of equal sides: white squares filling their sprites, their edges softened inward at a hardness
//! of 90%, crisp but for a thin soft rim, from a large one down to one a few pixels wide.
//!
//! Its sources: a Sprites drawing the particles' shape by default, and one wired the shipped
//! Square, of radius 1, into the shipped Soft Shape, `align: inside`, at its default hardness. The
//! default drawing is the compiler's copy of that Soft Shape (`particle_shape_drawing`), measured
//! per axis of a pixel where Soft Shape takes the widest: on a sprite of equal sides the two agree,
//! which keeps the copy honest.

use super::{SPRITES, TableParticles};
use crate::coollab_tests::shipped_brick;
use crate::Result;
use crate::coollab_tests::Project;
use compiler::particles::ParticleShape;
use coollab_formats::ui_graph::{UiConnection, UiNode, UiNodeIndex};
use coollab_formats::{PlacedScene, UiNodeKind};
use runtime::{NodeId, ValueKey};
use scene_format::{SceneId, Scenes};
use slots::prelude::{EnumOption, EnumValue, LengthValue, Value};
use slots::{SlotId, SlotPath};

const SQUARE: SceneId = SceneId::from_raw(10);
const SOFT_SHAPE: SceneId = SceneId::from_raw(11);

pub fn test_default() -> Result<Project> {
    TableParticles {
        shape: ParticleShape::Square,
        nodes: vec![sprites(5)],
        connections: Vec::new(),
        scenes: Scenes::new(),
        values: Vec::new(),
    }
    .project("soft_squares_by_default", "sizes.csv")
}

pub fn test_soft_shape() -> Result<Project> {
    let square = NodeId::new(0, 3);
    let soft_shape = NodeId::new(0, 4);
    let mut scenes = Scenes::new();
    scenes.insert_keeping_compiles(shipped_brick(SQUARE, "Square")?);
    scenes.insert_keeping_compiles(shipped_brick(SOFT_SHAPE, "Soft Shape")?);
    let inside = EnumValue::from_option(&EnumOption {
        as_int: 1,
        as_string: "inside".to_owned(),
    });
    TableParticles {
        shape: ParticleShape::Square,
        nodes: vec![
            UiNode::new(
                square,
                "square",
                UiNodeKind::Scene(PlacedScene::new(SQUARE)),
            ),
            UiNode::new(
                soft_shape,
                "soft shape",
                UiNodeKind::Scene(PlacedScene::new(SOFT_SHAPE)),
            ),
            sprites(5),
        ],
        connections: vec![
            UiConnection::new(UiNodeIndex(2), "main", UiNodeIndex(3), "shape")?,
            UiConnection::new(UiNodeIndex(3), "main", UiNodeIndex(4), "sprite")?,
        ],
        scenes,
        values: vec![
            (key(square, "radius")?, Value::Length(LengthValue(1.0))),
            (key(soft_shape, "align")?, Value::Enum(inside)),
        ],
    }
    .project("soft_squares_by_default", "sizes.csv")
}

fn sprites(counter: u64) -> UiNode {
    UiNode::new(
        NodeId::new(0, counter),
        "sprites",
        UiNodeKind::Scene(PlacedScene::new(SPRITES)),
    )
}

/// What holds the value of the input `input` of the UiNode `node`, unwired, in the particle scene.
fn key(node: NodeId, input: &str) -> Result<ValueKey> {
    Ok(ValueKey::UnwiredNodeInput {
        scene: super::PARTICLES,
        node,
        slot: SlotPath::of_slot(SlotId::new(input)?),
    })
}
