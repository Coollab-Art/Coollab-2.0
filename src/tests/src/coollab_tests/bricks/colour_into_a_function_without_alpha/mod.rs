//! A half-transparent orange from a Value UiNode wired into the `color` of the test Brick of
//! `ramp_into_a_colour_without_alpha`, a function of a number computing an sRGB colour without
//! alpha: a single value into a function is a constant function of it, converted as a value - its
//! alpha removed, composited over black, the wire's default. The picture: one opaque dark orange,
//! the orange at half its light, filling the image.

use crate::Result;
use crate::coollab_tests::{Project, copied_scene, image_output_node, ui_node, wire};
use crate::test_definition::Authored;
use coollab_formats::ui_graph::{UiGraph, UiNodeIndex};
use coollab_formats::{
    GRAPH_UI_NODE_PIN, PlacedScene, StoredKind, ValueDeclaration, own_ui_node_value_key,
};
use scene_format::{SceneId, Scenes};
use slots::prelude::{ColorValue, Value};
use slots::{EditingSpec, LeafType, SlotType, ValueType};

const ROOT: SceneId = SceneId::from_raw(0);
const GLOW: SceneId = SceneId::from_raw(1);

pub fn test() -> Result<Project> {
    let color = ValueDeclaration {
        label: "color".to_owned(),
        slot_type: SlotType::Leaf(LeafType::single(ValueType::Color).with_alpha()),
        editing_spec: EditingSpec::default(),
    };
    let orange = ui_node("orange", StoredKind::Value(color));
    let values = vec![(
        own_ui_node_value_key(ROOT, orange.id()),
        Value::Color(ColorValue::new(1.0, 0.45, 0.0, 0.5)),
    )];
    let graph = UiGraph::new(
        ROOT,
        vec![
            orange,
            ui_node("glow", StoredKind::Scene(PlacedScene::new(GLOW))),
            image_output_node()?,
        ],
        vec![
            wire(0, GRAPH_UI_NODE_PIN, 1, "color")?,
            wire(1, "main", 2, GRAPH_UI_NODE_PIN)?,
        ],
    );
    let mut scenes = Scenes::new();
    scenes.insert_keeping_compiles(copied_scene(
        GLOW,
        "src/coollab_tests/bricks/ramp_into_a_colour_without_alpha/glow.clbbrick",
    )?);
    Ok(Project {
        graph,
        shown: UiNodeIndex(2),
        scenes,
        authored: Authored {
            values,
            tables: Default::default(),
        },
    })
}
