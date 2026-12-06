//! A noise wired into the shipped Disk's radius, which takes one length: the noise, a length of
//! a position, is lifted - the Disk reads it at the position it is computed at, its own, and
//! becomes a shape of a radius varying around it. The picture: a white flower on transparent,
//! centred, six rounded petals, its radius swinging between 0.25 and 0.45 of half the image's
//! height (the noise's `0.35 + 0.1 * cos(6 * angle)`), a petal pointing right.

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
use std::path::Path;
use std::path::PathBuf;
use crate::coollab_tests::{ui_node, wire, image_output_node};

const ROOT: SceneId = SceneId::from_raw(0);
const NOISE: SceneId = SceneId::from_raw(1);
const DISK: SceneId = SceneId::from_raw(2);

pub fn test() -> Result<Project> {
    let graph = UiGraph {
        scene: ROOT,
        nodes: vec![
            placing("noise", NOISE),
            placing("disk", DISK),
            image_output_node()?,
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

