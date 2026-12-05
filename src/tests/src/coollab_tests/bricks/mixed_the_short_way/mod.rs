//! The shipped Mix of two angles, 350 and 10 degrees from two test Bricks, a quarter of the way,
//! wired into the `angle` of the shipped Rotate turning a test Brick, white on the right half, into
//! an image Output. Around the circle the shortest way, they mix to 355 degrees: the white half on
//! the right, its edge tilted 5 degrees off the vertical. Mixed as numbers they would give 265
//! degrees, the white half turned to the top or the bottom.

use crate::Result;
use crate::coollab_tests::Project;
use crate::test_definition::Authored;
use coollab_formats::ui_graph::{UiConnection, UiGraph, UiNode, UiNodeIndex};
use coollab_formats::{
    BrickText, GRAPH_UI_NODE_PIN, OutputDeclaration, PlacedScene, UiNodeKind, shipped_modules,
};
use runtime::{NodeId, ValueKey};
use scene_format::{FileFormat, Scene, SceneHashes, SceneId, Scenes};
use slots::prelude::{NumberValue, PercentageValue, Value};
use slots::{LeafType, SlotId, SlotPath, SlotType};
use std::path::{Path, PathBuf};

const ROOT: SceneId = SceneId::from_raw(0);
const MIX: SceneId = SceneId::from_raw(1);
const ROTATE: SceneId = SceneId::from_raw(2);
const RIGHT_HALF: SceneId = SceneId::from_raw(3);
const ANGLE: SceneId = SceneId::from_raw(4);

pub fn test() -> Result<Project> {
    let a = placing("a", ANGLE);
    let b = placing("b", ANGLE);
    let mix = placing("mix", MIX);
    let values = vec![
        (
            input_of(a.id, "degrees")?,
            Value::Number(NumberValue(350.0)),
        ),
        (input_of(b.id, "degrees")?, Value::Number(NumberValue(10.0))),
        (
            input_of(mix.id, "t")?,
            Value::Percentage(PercentageValue(0.25)),
        ),
    ];
    let graph = UiGraph {
        scene: ROOT,
        nodes: vec![
            a,
            b,
            mix,
            placing("right half", RIGHT_HALF),
            placing("rotate", ROTATE),
            image_output()?,
        ],
        connections: vec![
            wire(0, "main", 2, "a")?,
            wire(1, "main", 2, "b")?,
            wire(3, "main", 4, "point")?,
            wire(2, "main", 4, "angle")?,
            wire(4, "main", 5, GRAPH_UI_NODE_PIN)?,
        ],
    };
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

/// The shipped Bricks and the ones beside the test, read as a project copies them.
fn scenes() -> Result<Scenes> {
    let modules = shipped_modules();
    let mut scenes = Scenes::new();
    for (id, name, path) in [
        (MIX, "Mix", shipped("Mix")),
        (ROTATE, "Rotate", shipped("Rotate")),
        (RIGHT_HALF, "right half", beside_the_test("right_half")),
        (ANGLE, "angle", beside_the_test("angle")),
    ] {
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

/// The test's Brick named `name`.
fn beside_the_test(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/coollab_tests/bricks/mixed_the_short_way")
        .join(format!("{name}.clbbrick"))
}

/// The shipped Brick named `name`.
fn shipped(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../apps/editor/res/Library/Bricks")
        .join(format!("{name}.clbbrick"))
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
