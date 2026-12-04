//! The shipped Checkerboard wired into the point of a shipped Rotate, itself wired into another's,
//! and a test Brick, an angle growing from left to right (`0.75 x` radians), wired into both
//! Rotates' `angle`. A Rotate turns a point, so by the domain rule each is the image wired into it
//! read at the point it turns, an image itself; the angle, a function of a position, is lifted
//! into each, read at the point that Rotate is evaluated at: the second at the pixel, the first
//! at the pixel already turned by the second. The angle differs between the two points, as it
//! would not for an angle of the distance to the centre, which a turn keeps: read at the pixel by
//! both, about two pixels in five would change. The picture: the Checkerboard's white squares on
//! transparent, unturned along the vertical middle line, turned counterclockwise to its right and
//! clockwise to its left, more and more towards the sides, so its rows bend into arcs opening
//! upwards - squares squeezed small near the top, stretched into long curved bands near the
//! bottom.

use crate::Result;
use crate::coollab_tests::Project;
use crate::test_definition::Authored;
use compiler::SharedModuleResolver;
use coollab_formats::GRAPH_UI_NODE_PIN;
use coollab_formats::ui_graph::{UiConnection, UiNode};
use coollab_formats::ui_graph::{UiGraph, UiNodeIndex};
use coollab_formats::{BrickText, OutputDeclaration, PlacedScene, UiNodeKind};
use runtime::NodeId;
use scene_format::SceneId;
use scene_format::{FileFormat, Scene, SceneHashes, Scenes};
use slots::{LeafType, SlotId, SlotType};
use std::path::Path;
use std::path::PathBuf;

const ROOT: SceneId = SceneId::from_raw(0);
const CHECKERBOARD: SceneId = SceneId::from_raw(1);
const ROTATE: SceneId = SceneId::from_raw(2);
const ANGLE: SceneId = SceneId::from_raw(3);

pub fn test() -> Result<Project> {
    let graph = UiGraph {
        scene: ROOT,
        nodes: vec![
            placing("checkerboard", CHECKERBOARD),
            placing("first", ROTATE),
            placing("second", ROTATE),
            image_output()?,
            placing("angle", ANGLE),
        ],
        connections: vec![
            wire(0, "main", 1, "point")?,
            wire(1, "main", 2, "point")?,
            wire(2, "main", 3, GRAPH_UI_NODE_PIN)?,
            wire(4, "main", 1, "angle")?,
            wire(4, "main", 2, "angle")?,
        ],
    };
    let angle = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/coollab_tests/bricks/rotated_twice/rightward_angle.clbbrick");
    Ok(Project {
        graph,
        shown: UiNodeIndex(3),
        scenes: scenes(&[
            (CHECKERBOARD, "Checkerboard", shipped("Checkerboard")),
            (ROTATE, "Rotate", shipped("Rotate")),
            (ANGLE, "rightward angle", angle),
        ])?,
        authored: Authored::default(),
    })
}

/// The shipped Brick named `name`.
fn shipped(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../apps/editor/res/Library/Bricks")
        .join(format!("{name}.clbbrick"))
}

/// The Brick files `bricks`, each by its id, its name and its path, read as a project copies
/// them.
fn scenes(bricks: &[(SceneId, &str, PathBuf)]) -> Result<Scenes> {
    let mut scenes = Scenes::new();
    for (id, name, path) in bricks {
        let source = BrickText::read(path)?;
        scenes.insert_keeping_compiles(Scene::from_source(
            *id,
            *name,
            SceneHashes::of_whole_source(utils::stable_hash(&source.text())),
            source.with_modules(SharedModuleResolver::none()),
        ));
    }
    Ok(scenes)
}

/// A UiNode placing the scene `scene`, labelled `label`.
fn placing(label: &str, scene: SceneId) -> UiNode {
    ui_node(label, UiNodeKind::Scene(PlacedScene::new(scene)))
}

/// The image Output, of colours.
fn image_output() -> Result<UiNode> {
    let output = OutputDeclaration {
        id: SlotId::new("image")?,
        label: "image".to_owned(),
        slot_type: SlotType::Leaf(LeafType::COLOR_IMAGE),
        archetype_part: None,
    };
    Ok(ui_node("image", UiNodeKind::Output(output)))
}

fn ui_node(label: &str, kind: UiNodeKind) -> UiNode {
    UiNode::new(NodeId::new(0, utils::stable_hash(label)), label, kind)
}

/// From the output `output` of the UiNode at `from` into the input `input`
/// of the one at `to`.
fn wire(from: usize, output: &str, to: usize, input: &str) -> Result<UiConnection> {
    UiConnection::new(UiNodeIndex(from), output, UiNodeIndex(to), input)
}
