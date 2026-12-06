//! A graph scene reading the time through its Time Input, placed in another
//! graph: the child wires the time, in seconds, into an ISF drawing a white
//! disc that moves right as it grows, and gives its image from its Image
//! Output; the root places the child, wiring nothing into its time, and
//! shows its own Image Output. The child inherits the root's time, which the
//! clock drives: at 0, 0.5 and 1 second the disc is 0.2, 0.5 and 0.8 across.
//! A child reading no time, or a time of its own, would draw the three
//! frames alike.

use crate::Result;
use crate::coollab_tests::Project;
use crate::coollab_tests::{image_output, ui_node, wire};
use crate::test_definition::Authored;
use compiler::SharedModuleResolver;
use coollab_formats::ui_graph::{UiGraph, UiNodeIndex};
use coollab_formats::{
    GRAPH_UI_NODE_PIN, GraphScene, InheritedInputDeclaration, PlacedScene, UiNodeKind,
};
use coollab_scenes::SceneCopySource;
use scene_format::{FileFormat, Scene, SceneHashes, SceneId, Scenes};
use slots::{ClockRole, InheritedRole, SlotType};
use std::path::Path;

const ROOT: SceneId = SceneId::from_raw(0);
const MOVING_DISC: SceneId = SceneId::from_raw(1);
const CHILD: SceneId = SceneId::from_raw(2);

pub fn test() -> Result<Project> {
    let time = InheritedInputDeclaration {
        role: InheritedRole::Clock(ClockRole::CurrentTime),
    };
    let child = UiGraph {
        scene: CHILD,
        nodes: vec![
            ui_node("time", UiNodeKind::InheritedInput(time)),
            ui_node(
                "moving disc",
                UiNodeKind::Scene(PlacedScene::new(MOVING_DISC)),
            ),
            ui_node(
                "child image",
                UiNodeKind::Output(image_output(SlotType::RADIANCE_IMAGE)?),
            ),
        ],
        connections: vec![
            wire(0, GRAPH_UI_NODE_PIN, 1, "t")?,
            wire(1, "image", 2, GRAPH_UI_NODE_PIN)?,
        ],
    };
    let root = UiGraph {
        scene: ROOT,
        nodes: vec![
            ui_node("child", UiNodeKind::Scene(PlacedScene::new(CHILD))),
            ui_node(
                "image",
                UiNodeKind::Output(image_output(SlotType::RADIANCE_IMAGE)?),
            ),
        ],
        connections: vec![wire(0, "image", 1, GRAPH_UI_NODE_PIN)?],
    };
    Ok(Project {
        graph: root,
        shown: UiNodeIndex(1),
        scenes: scenes(child)?,
        authored: Authored::default(),
    })
}

/// The ISF beside the test, as a project copies it from the library, and the
/// child graph, running it.
fn scenes(child: UiGraph) -> Result<Scenes> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/coollab_tests/graph/time_from_the_placing_graph/moving_disc.fs");
    let source = SceneCopySource::read(&path)?;
    let mut scenes = Scenes::new();
    scenes.insert_keeping_compiles(Scene::from_source(
        MOVING_DISC,
        "moving disc",
        SceneHashes::of_whole_source(source.version_hash()),
        source.with_modules(SharedModuleResolver::none()),
    ));
    let child = GraphScene::new(child, scenes.clone());
    scenes.insert_keeping_compiles(Scene::from_source(
        CHILD,
        "child",
        SceneHashes::of_whole_source(0),
        child,
    ));
    Ok(scenes)
}
