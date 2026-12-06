//! The shipped Screen blending two images: a Disk over a Checkerboard. Its colours are single
//! values, each a role input, so each image wired into one is lifted, and both, functions of a
//! position, merge into the one it is computed at: the Screen becomes an image. The picture: the
//! Checkerboard's white squares on transparent, a quarter of the image's height wide, and over
//! them the Disk drawn white, centred, half the image's height across: screening white over
//! anything gives white, and over transparent the Disk itself.

use crate::Result;
use crate::coollab_tests::Project;
use crate::test_definition::Authored;
use compiler::SharedModuleResolver;
use coollab_formats::GRAPH_UI_NODE_PIN;
use coollab_formats::ui_graph::UiNode;
use coollab_formats::ui_graph::{UiGraph, UiNodeIndex};
use coollab_formats::{BrickText, PlacedScene, UiNodeKind};
use scene_format::SceneId;
use scene_format::{FileFormat, Scene, SceneHashes, Scenes};
use std::path::{Path, PathBuf};
use crate::coollab_tests::{ui_node, wire, image_output_node};

const ROOT: SceneId = SceneId::from_raw(0);
const DISK: SceneId = SceneId::from_raw(1);
const CHECKERBOARD: SceneId = SceneId::from_raw(2);
const SCREEN: SceneId = SceneId::from_raw(3);

pub fn test() -> Result<Project> {
    let graph = UiGraph {
        scene: ROOT,
        nodes: vec![
            placing("disk", DISK),
            placing("checkerboard", CHECKERBOARD),
            placing("screen", SCREEN),
            image_output_node()?,
        ],
        connections: vec![
            wire(0, "main", 2, "over")?,
            wire(1, "main", 2, "under")?,
            wire(2, "main", 3, GRAPH_UI_NODE_PIN)?,
        ],
    };
    Ok(Project {
        graph,
        shown: UiNodeIndex(3),
        scenes: scenes(&[
            (DISK, "Disk", shipped("Disk")),
            (CHECKERBOARD, "Checkerboard", shipped("Checkerboard")),
            (SCREEN, "Screen", shipped("Screen")),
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
            SceneHashes::of_whole_source(utils::stable_hash(source.text())),
            source.with_modules(SharedModuleResolver::none()),
        ));
    }
    Ok(scenes)
}

/// A UiNode placing the scene `scene`, labelled `label`.
fn placing(label: &str, scene: SceneId) -> UiNode {
    ui_node(label, UiNodeKind::Scene(PlacedScene::new(scene)))
}

