//! The time wired into the shipped Sine's `x`, the Sine into the shipped Disk's radius: a single
//! value of the time, a constant of each frame, so the Disk stays a disk, its radius swinging with
//! the time (the Sine's defaults: a period of 2 s, from 0 up to 1 and back). The Sine computes a
//! bare `Number`, read as the radius's `Length`, the same number, 1 half the image's height
//! (`slots::Route`). The picture: a white disk on transparent, centred, the wave just leaving its
//! minimum, so its radius is about 0.017 of half the image's height at frame 5 (1/12 s) and about
//! 0.146 of it at frame 15 (1/4 s).

use crate::Result;
use crate::coollab_tests::{Project, shipped_brick_path};
use crate::coollab_tests::{image_output_node, ui_node, wire};
use crate::test_definition::Authored;
use coollab_formats::ui_graph::UiNode;
use coollab_formats::ui_graph::{UiGraph, UiNodeIndex};
use coollab_formats::{BrickText, PlacedScene, shipped_modules};
use coollab_formats::{GRAPH_UI_NODE_PIN, InheritedInputDeclaration, StoredKind};
use scene_format::SceneId;
use scene_format::{FileFormat, Scene, SceneHashes, Scenes};
use slots::{ClockRole, InheritedRole};
use std::path::PathBuf;

const ROOT: SceneId = SceneId::from_raw(0);
const SINE: SceneId = SceneId::from_raw(1);
const DISK: SceneId = SceneId::from_raw(2);

pub fn test() -> Result<Project> {
    let time = InheritedInputDeclaration {
        role: InheritedRole::Clock(ClockRole::CurrentTime),
    };
    let graph = UiGraph::new(
        ROOT,
        vec![
            ui_node("time", StoredKind::InheritedInput(time)),
            placing("sine", SINE),
            placing("disk", DISK),
            image_output_node()?,
        ],
        vec![
            wire(0, GRAPH_UI_NODE_PIN, 1, "x")?,
            wire(1, "main", 2, "radius")?,
            wire(2, "main", 3, GRAPH_UI_NODE_PIN)?,
        ],
    );
    Ok(Project {
        graph,
        shown: UiNodeIndex(3),
        scenes: scenes(&[
            (SINE, "Sine", shipped_brick_path("Sine")),
            (DISK, "Disk", shipped_brick_path("Disk")),
        ])?,
        authored: Authored::default(),
    })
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
            source.with_modules(shipped_modules()),
        ));
    }
    Ok(scenes)
}

/// A UiNode placing the scene `scene`, labelled `label`.
fn placing(label: &str, scene: SceneId) -> UiNode {
    ui_node(label, StoredKind::Scene(PlacedScene::new(scene)))
}
