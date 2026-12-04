//! The time wired into the shipped Sine's `x`, the Sine into a Disk's radius: a single value of
//! the time, a constant of each frame, so the Disk stays a disk, its radius swinging with the time
//! (`sin(2 pi t)`, the Sine's default frequency and amplitude 1). The Disk is the test's own, its
//! radius a `Number`: the shipped one's is a `Length`, which no `Number` plugs into. The picture: a
//! white disk on transparent, centred, its radius a quarter of the image's height at frame 5
//! (1/12 s, `sin(pi / 6) = 0.5`), half of it at frame 15 (1/4 s), touching the top and bottom
//! edges.

use super::{image_output, placing, scenes, shipped, ui_node, wire};
use crate::Result;
use crate::coollab_tests::Project;
use crate::test_definition::Authored;
use coollab_formats::ui_graph::{UiGraph, UiNodeIndex};
use coollab_formats::{GRAPH_UI_NODE_PIN, InheritedInputDeclaration, UiNodeKind};
use scene_format::SceneId;
use slots::{ClockRole, InheritedRole};
use std::path::Path;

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
    let disk = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/coollab_tests/bricks/sine_of_time_as_radius/disk.clbbrick");
    Ok(Project {
        graph,
        shown: UiNodeIndex(3),
        scenes: scenes(&[(SINE, "Sine", shipped("Sine")), (DISK, "disk", disk)])?,
        authored: Authored::default(),
    })
}
