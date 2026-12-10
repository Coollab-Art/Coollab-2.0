//! The time wired into the shipped Sine's `x`, the Sine into the Inset of an ISF whose vertex
//! shader shrinks its quad toward the image's centre by it: an ISF with a vertex shader of its own
//! reads code in a number as a function ISF does, the Sine called by its vertex stage, a single
//! value of each frame. The picture: on transparent, a centred rectangle of the image's aspect, a
//! gradient from dark blue at its bottom-left corner to pale yellow at its top-right one, red
//! growing to the right (pink at the bottom-right) and green upward (green at the top-left); at
//! frame 2 (1/30 s, an Inset of `sin(2 pi / 30)`, about 0.21)
//! about four fifths of the image's width and height across, at frame 5 (1/12 s, an Inset of
//! 0.5) half of them.

use super::placing;
use crate::Result;
use crate::coollab_tests::{
    Project, copied_scene, image_output_node, shipped_brick, ui_node, wire,
};
use crate::test_definition::Authored;
use coollab_formats::ui_graph::{UiGraph, UiNodeIndex};
use coollab_formats::{GRAPH_UI_NODE_PIN, InheritedInputDeclaration, UiNodeKind};
use scene_format::{SceneId, Scenes};
use slots::{ClockRole, InheritedRole};

pub fn test() -> Result<Project> {
    const SINE: SceneId = SceneId::from_raw(1);
    const SHRINK: SceneId = SceneId::from_raw(2);
    let mut scenes = Scenes::new();
    scenes.insert_keeping_compiles(shipped_brick(SINE, "Sine")?);
    scenes.insert_keeping_compiles(copied_scene(
        SHRINK,
        "src/coollab_tests/bricks/sine_into_a_vertex_shader/shrink.fs",
    )?);
    let time = InheritedInputDeclaration {
        role: InheritedRole::Clock(ClockRole::CurrentTime),
    };
    let (time_node, sine, shrink, image) = (0, 1, 2, 3);
    let nodes = vec![
        ui_node("time", UiNodeKind::InheritedInput(time)),
        placing("sine", SINE),
        placing("shrink", SHRINK),
        image_output_node()?,
    ];
    let connections = vec![
        wire(time_node, GRAPH_UI_NODE_PIN, sine, "x")?,
        wire(sine, "main", shrink, "inset")?,
        wire(shrink, "image", image, GRAPH_UI_NODE_PIN)?,
    ];
    Ok(Project {
        graph: UiGraph::new(super::ROOT, nodes, connections),
        shown: UiNodeIndex(image),
        scenes,
        authored: Authored::default(),
    })
}
