//! The shipped Mix of two colours, opaque orange and transparent from two Value UiNodes, halfway,
//! wired into the `color` of the shipped Checkerboard, into an image Output. Premultiplied, toward
//! transparent the colour fades without darkening: orange squares half transparent, of the opaque
//! orange's very colour.

use crate::Result;
use crate::coollab_tests::Project;
use crate::test_definition::Authored;
use coollab_formats::ui_graph::{UiConnection, UiGraph, UiNode, UiNodeIndex};
use coollab_formats::{
    BrickText, GRAPH_UI_NODE_PIN, OutputDeclaration, PlacedScene, UiNodeKind, ValueDeclaration,
    own_ui_node_value_key, shipped_modules,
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
    ];
    let graph = UiGraph {
        scene: ROOT,
        nodes: vec![
            a,
            b,
            mix,
            placing("checkerboard", CHECKERBOARD),
            image_output()?,
        ],
        connections: vec![
            wire(0, GRAPH_UI_NODE_PIN, 2, "a")?,
            wire(1, GRAPH_UI_NODE_PIN, 2, "b")?,
            wire(2, "main", 3, "color")?,
            wire(3, "main", 4, GRAPH_UI_NODE_PIN)?,
        ],
    };
    Ok(Project {
        graph,
        shown: UiNodeIndex(4),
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
    for (id, name) in [(MIX, "Mix"), (CHECKERBOARD, "Checkerboard")] {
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

/// The image Output, of colours.
fn image_output() -> Result<UiNode> {
    let output = OutputDeclaration {
        id: SlotId::new("image")?,
        label: "image".to_owned(),
        slot_type: SlotType::Leaf(LeafType::COLOR_IMAGE),
        archetype_part: None,
    };
    Ok(ui_node("image", UiNodeKind::Output(output)))
}

fn ui_node(label: &str, kind: UiNodeKind) -> UiNode {
    UiNode::new(NodeId::new(0, utils::stable_hash(label)), label, kind)
}

/// From the output `output` of the UiNode at `from` into the input `input`
/// of the one at `to`.
fn wire(from: usize, output: &str, to: usize, input: &str) -> Result<UiConnection> {
    UiConnection::new(UiNodeIndex(from), output, UiNodeIndex(to), input)
}
