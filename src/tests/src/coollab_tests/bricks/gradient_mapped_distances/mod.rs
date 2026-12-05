//! A test Brick, the distance to the centre, wired into the `t` of the shipped Color Gradient, into
//! an image Output: by the domain rule the Color Gradient is a function of the position too, the
//! colour of the distance at each pixel - a gradient map. Its keys, a table its UiNode holds, are
//! written out of order (1, 0, then 0.5), as a user may leave them: they are packed sorted by
//! position, which its code binary-searches. The picture: a blue centre blending into yellow at
//! half the image's height across, a yellow ring held as is out to the top and bottom edges (the
//! key at 0.5 is constant), and red beyond, in the corners.

use crate::Result;
use crate::coollab_tests::Project;
use crate::test_definition::Authored;
use coollab_formats::ui_graph::{UiConnection, UiGraph, UiNode, UiNodeIndex};
use coollab_formats::{
    BrickText, GRAPH_UI_NODE_PIN, OutputDeclaration, PlacedScene, UiNodeKind, shipped_modules,
};
use runtime::{AuthoredTables, NodeId, TableId};
use scene_format::{FileFormat, Scene, SceneHashes, SceneId, Scenes};
use slots::{LeafType, NamedTable, SlotId, SlotPath, SlotType, TableRows, ValueType};
use std::path::{Path, PathBuf};
use table::{AuthoredTable, RowId};

const ROOT: SceneId = SceneId::from_raw(0);
const DISTANCE: SceneId = SceneId::from_raw(1);
const GRADIENT: SceneId = SceneId::from_raw(2);

pub fn test() -> Result<Project> {
    let gradient = ui_node("gradient", UiNodeKind::Scene(PlacedScene::new(GRADIENT)));
    let keys =
        TableId::of_unwired_input(ROOT, gradient.id, &SlotPath::of_slot(SlotId::new("keys")?));
    let graph = UiGraph {
        scene: ROOT,
        nodes: vec![
            ui_node("distance", UiNodeKind::Scene(PlacedScene::new(DISTANCE))),
            gradient,
            ui_node("image", UiNodeKind::Output(image_output()?)),
        ],
        connections: vec![
            wire(0, "main", 1, "t")?,
            wire(1, "main", 2, GRAPH_UI_NODE_PIN)?,
        ],
    };
    let mut tables = AuthoredTables::new();
    tables.set(keys, out_of_order_keys()?.cells()?);
    Ok(Project {
        graph,
        shown: UiNodeIndex(2),
        scenes: scenes()?,
        authored: Authored {
            values: Vec::new(),
            tables,
        },
    })
}

/// Red at 1, blue at 0, yellow held from 0.5: in the order a user may leave them, not sorted.
fn out_of_order_keys() -> Result<AuthoredTable> {
    let named = NamedTable::KeyframeTable(ValueType::Color);
    let rows = TableRows::read(
        &named,
        &serde_json::json!([
            {"position": 1, "value": {"r": 1, "g": 0, "b": 0, "a": 1}, "interpolation": "Linear"},
            {"position": 0, "value": {"r": 0, "g": 0.1, "b": 1, "a": 1}, "interpolation": "Linear"},
            {"position": 0.5, "value": {"r": 1, "g": 0.8, "b": 0, "a": 1}, "interpolation": "Constant"},
        ]),
    )?;
    let mut next_row = 0;
    AuthoredTable::of_named(&named, &rows, || {
        next_row += 1;
        Ok(RowId::from_raw(next_row))
    })
}

/// The distance beside the test and the shipped Color Gradient, read as a project copies them.
fn scenes() -> Result<Scenes> {
    let modules = shipped_modules();
    let mut scenes = Scenes::new();
    for (id, name, path) in [
        (DISTANCE, "distance", beside_the_test("distance.clbbrick")),
        (
            GRADIENT,
            "Color Gradient",
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../apps/editor/res/Library/Bricks/Color Gradient.clbbrick"),
        ),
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

fn beside_the_test(file: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/coollab_tests/bricks/gradient_mapped_distances")
        .join(file)
}

fn image_output() -> Result<OutputDeclaration> {
    Ok(OutputDeclaration {
        id: SlotId::new("image")?,
        label: "image".to_owned(),
        slot_type: SlotType::Leaf(LeafType::COLOR_IMAGE),
        archetype_part: None,
    })
}

fn ui_node(label: &str, kind: UiNodeKind) -> UiNode {
    UiNode::new(NodeId::new(0, utils::stable_hash(label)), label, kind)
}

/// From the output `output` of the UiNode at `from` into the input `input`
/// of the one at `to`.
fn wire(from: usize, output: &str, to: usize, input: &str) -> Result<UiConnection> {
    UiConnection::new(UiNodeIndex(from), output, UiNodeIndex(to), input)
}
