//! A graph scene wired into the Plot - its Number Input `x` into the shipped Sine, eased by the
//! shipped Smoothstep, into its Number Output - passed as the function of its Input, whose
//! identity the Sine and the Smoothstep lift: one period of the sine's upper half eased from 0 to
//! 1 and back, flat at 0 over its lower half.

use super::{DRAWING, ROOT, SHOWN};
use crate::Result;
use crate::coollab_tests::{Project, shipped_brick, ui_node, wire};
use crate::test_definition::Authored;
use coollab_formats::ui_graph::{UiGraph, UiNodeIndex};
use coollab_formats::{
    BuiltInSource, GRAPH_UI_NODE_PIN, GraphScene, InputDeclaration, OutputDeclaration, PlacedScene,
    UiNodeKind,
};
use scene_format::{Scene, SceneHashes, SceneId, Scenes};
use slots::{EditingSpec, SlotId, SlotType, ValueType};

const SINE: SceneId = SceneId::from_raw(3);
const SMOOTHSTEP: SceneId = SceneId::from_raw(4);

pub fn test() -> Result<Project> {
    let mut scenes = Scenes::new();
    scenes.insert_keeping_compiles(shipped_brick(SINE, "Sine")?);
    scenes.insert_keeping_compiles(shipped_brick(SMOOTHSTEP, "Smoothstep")?);
    let eased_wave = UiGraph::new(
        SHOWN,
        vec![
            ui_node("x", UiNodeKind::Input(number_input()?)),
            ui_node("sine", UiNodeKind::Scene(PlacedScene::new(SINE))),
            ui_node(
                "smoothstep",
                UiNodeKind::Scene(PlacedScene::new(SMOOTHSTEP)),
            ),
            ui_node("y", UiNodeKind::Output(number_output()?)),
        ],
        vec![
            wire(0, GRAPH_UI_NODE_PIN, 1, "x")?,
            wire(1, "main", 2, "t")?,
            wire(2, "main", 3, GRAPH_UI_NODE_PIN)?,
        ],
    );
    scenes.insert_keeping_compiles(Scene::from_source(
        SHOWN,
        "eased wave",
        SceneHashes::of_whole_source(0),
        GraphScene::new(eased_wave, scenes.clone()),
    ));
    scenes.insert_keeping_compiles(Scene::from_source(
        DRAWING,
        "view.plot",
        SceneHashes::of_whole_source(0),
        BuiltInSource {
            id: "view.plot".to_owned(),
        },
    ));
    let graph = UiGraph::new(
        ROOT,
        vec![
            ui_node("eased wave", UiNodeKind::Scene(PlacedScene::new(SHOWN))),
            ui_node("plot", UiNodeKind::Scene(PlacedScene::new(DRAWING))),
        ],
        vec![wire(0, "y", 1, "function")?],
    );
    Ok(Project {
        graph,
        shown: UiNodeIndex(1),
        scenes,
        authored: Authored::default(),
    })
}

fn number_input() -> Result<InputDeclaration> {
    Ok(InputDeclaration {
        id: SlotId::new("x")?,
        label: "x".to_owned(),
        slot_type: SlotType::single(ValueType::Number),
        editing_spec: EditingSpec::default(),
        archetype_part: None,
    })
}

fn number_output() -> Result<OutputDeclaration> {
    Ok(OutputDeclaration {
        id: SlotId::new("y")?,
        label: "y".to_owned(),
        slot_type: SlotType::single(ValueType::Number),
        archetype_part: None,
    })
}
