//! The time wired into the shipped Sine's `x`, the Sine into the shipped Disk's radius: a single
//! value of the time, a constant of each frame, so the Disk stays a disk, its radius swinging with
//! the time (`sin(2 pi t)`, the Sine's default frequency and amplitude 1). The Sine computes a
//! bare `Number`, read as the radius's `Length` in the provisional scene units
//! (`ValueTypeStep::NumberAsLength`). The picture: a white disk on transparent, centred, its
//! radius a quarter of the image's height at frame 5 (1/12 s, `sin(pi / 6) = 0.5`), half of it at
//! frame 15 (1/4 s), touching the top and bottom edges.

use crate::Result;
use crate::coollab_tests::Project;
use crate::test_definition::Authored;
use compiler::SharedModuleResolver;
use coollab_formats::ui_graph::{UiConnection, UiNode};
use coollab_formats::ui_graph::{UiGraph, UiNodeIndex};
use coollab_formats::{BrickText, OutputDeclaration, PlacedScene};
use coollab_formats::{GRAPH_UI_NODE_PIN, InheritedInputDeclaration, UiNodeKind};
use runtime::NodeId;
use scene_format::SceneId;
use scene_format::{FileFormat, Scene, SceneHashes, Scenes};
use slots::{ClockRole, InheritedRole};
use slots::{LeafType, SlotId, SlotType};
use std::path::{Path, PathBuf};

const ROOT: SceneId = SceneId::from_raw(0);
const SINE: SceneId = SceneId::from_raw(1);
const DISK: SceneId = SceneId::from_raw(2);

pub fn test() -> Result<Project> {
    let time = InheritedInputDeclaration {
        role: InheritedRole::Clock(ClockRole::CurrentTime),
    };
    let graph = UiGraph {
        scene: ROOT,
        nodes: vec![
            ui_node("time", UiNodeKind::InheritedInput(time)),
            placing("sine", SINE),
            placing("disk", DISK),
            image_output()?,
        ],
        connections: vec![
            wire(0, GRAPH_UI_NODE_PIN, 1, "x")?,
            wire(1, "main", 2, "radius")?,
            wire(2, "main", 3, GRAPH_UI_NODE_PIN)?,
        ],
    };
    Ok(Project {
        graph,
        shown: UiNodeIndex(3),
        scenes: scenes(&[
            (SINE, "Sine", shipped("Sine")),
            (DISK, "Disk", shipped("Disk")),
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
