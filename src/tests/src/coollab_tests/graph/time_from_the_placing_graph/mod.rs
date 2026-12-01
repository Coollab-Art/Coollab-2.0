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
use crate::test_definition::Authored;
use compiler::SharedModuleResolver;
use compiler::ir::UpdateRate;
use coollab_formats::ui_graph::{UiConnection, UiGraph, UiNode, UiNodeIndex};
use coollab_formats::{
    GRAPH_UI_NODE_PIN, GraphScene, InheritedInputDeclaration, OutputDeclaration, PlacedScene,
    UiNodeKind,
};
use coollab_scenes::SceneCopySource;
use runtime::NodeId;
use scene_format::{FileFormat, Scene, SceneHashes, SceneId, Scenes};
use slots::{ClockRole, InheritedRole, SlotId, SlotPath, SlotType};
use std::collections::BTreeSet;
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
            ui_node("child image", UiNodeKind::Output(image_output()?)),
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
            ui_node("image", UiNodeKind::Output(image_output()?)),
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

fn image_output() -> Result<OutputDeclaration> {
    Ok(OutputDeclaration {
        id: SlotId::new("image")?,
        label: "image".to_owned(),
        slot_type: SlotType::RADIANCE_IMAGE,
        archetype_part: None,
    })
}

fn ui_node(label: &str, kind: UiNodeKind) -> UiNode {
    UiNode {
        input_default: None,
        instance_label: label.to_owned(),
        id: NodeId::new(0, utils::stable_hash(label)),
        kind,
        update_rate: UpdateRate::EveryFrame,
        split_inputs: BTreeSet::new(),
        enabled: true,
        compile_time_values: Default::default(),
        filter: Default::default(),
    }
}

/// From the output `output` of the UiNode at `from` into the input `input`
/// of the one at `to`.
fn wire(from: usize, output: &str, to: usize, input: &str) -> Result<UiConnection> {
    Ok(UiConnection {
        from: UiNodeIndex(from),
        from_output: SlotPath::parse(output)?,
        to: UiNodeIndex(to),
        to_input: SlotPath::parse(input)?,
        conversion: None,
    })
}
