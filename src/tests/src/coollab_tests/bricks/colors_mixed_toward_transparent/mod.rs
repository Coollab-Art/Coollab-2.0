//! The shipped Mix Colors of two colours, opaque orange and transparent from two Value UiNodes,
//! halfway, wired into the `b` of a second Mix Colors from transparent, the shipped Checkerboard
//! its `t`, into an image Output. Premultiplied, toward transparent the colour fades without
//! darkening: orange squares half transparent, of the opaque orange's very colour.

use crate::Result;
use crate::coollab_tests::Project;
use crate::coollab_tests::{image_output_node, ui_node, wire};
use crate::test_definition::Authored;
use coollab_formats::ui_graph::{UiGraph, UiNode, UiNodeIndex};
use coollab_formats::{
    BrickText, GRAPH_UI_NODE_PIN, PlacedScene, UiNodeKind, ValueDeclaration, own_ui_node_value_key,
    shipped_modules,
};
use runtime::{NodeId, ValueKey};
use scene_format::{FileFormat, Scene, SceneHashes, SceneId, Scenes};
use slots::prelude::{ColorValue, PercentageValue, Value};
use slots::{EditingSpec, LeafType, SlotId, SlotPath, SlotType, ValueType};
use std::path::Path;

const ROOT: SceneId = SceneId::from_raw(0);
const MIX: SceneId = SceneId::from_raw(1);
const CHECKERBOARD: SceneId = SceneId::from_raw(2);

pub fn test() -> Result<Project> {
    let color = ValueDeclaration {
        label: "color".to_owned(),
        slot_type: SlotType::Leaf(LeafType::single(ValueType::Color).with_alpha()),
        editing_spec: EditingSpec::default(),
    };
    let a = ui_node("a", UiNodeKind::Value(color.clone()));
    let b = ui_node("b", UiNodeKind::Value(color));
    let mix = placing("mix", MIX);
    let squares = placing("squares", MIX);
    let values = vec![
        (
            own_ui_node_value_key(ROOT, a.id),
            Value::Color(ColorValue::new(1.0, 0.45, 0.0, 1.0)),
        ),
        (
            own_ui_node_value_key(ROOT, b.id),
            Value::Color(ColorValue::TRANSPARENT),
        ),
        (
            input_of(mix.id, "t")?,
            Value::Percentage(PercentageValue(0.5)),
        ),
        (
            input_of(squares.id, "a")?,
            Value::Color(ColorValue::TRANSPARENT),
        ),
    ];
    let graph = UiGraph::new(
        ROOT,
        vec![
            a,
            b,
            mix,
            placing("checkerboard", CHECKERBOARD),
            squares,
            image_output_node()?,
        ],
        vec![
            wire(0, GRAPH_UI_NODE_PIN, 2, "a")?,
            wire(1, GRAPH_UI_NODE_PIN, 2, "b")?,
            wire(2, "main", 4, "b")?,
            wire(3, "main", 4, "t")?,
            wire(4, "main", 5, GRAPH_UI_NODE_PIN)?,
        ],
    );
    Ok(Project {
        graph,
        shown: UiNodeIndex(5),
        scenes: scenes()?,
        authored: Authored {
            values,
            tables: Default::default(),
        },
    })
}

/// What the value set on the unwired input `input` of the UiNode `node` is kept under.
fn input_of(node: NodeId, input: &str) -> Result<ValueKey> {
    Ok(ValueKey::UnwiredNodeInput {
        scene: ROOT,
        node,
        slot: SlotPath::of_slot(SlotId::new(input)?),
    })
}

/// The shipped Bricks, read as a project copies them.
fn scenes() -> Result<Scenes> {
    let modules = shipped_modules();
    let mut scenes = Scenes::new();
    for (id, name) in [(MIX, "Mix Colors"), (CHECKERBOARD, "Checkerboard")] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../apps/editor/res/Library/Bricks")
            .join(format!("{name}.clbbrick"));
        let source = BrickText::read(&path)?;
        scenes.insert_keeping_compiles(Scene::from_source(
            id,
            name,
            SceneHashes::of_whole_source(utils::stable_hash(source.text())),
            source.with_modules(modules.clone()),
        ));
    }
    Ok(scenes)
}

/// A UiNode placing the scene `scene`, labelled `label`.
fn placing(label: &str, scene: SceneId) -> UiNode {
    ui_node(label, UiNodeKind::Scene(PlacedScene::new(scene)))
}
