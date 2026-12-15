//! An Outline alone, a graph scene picked for its shape - a UiNode it owns, a Disk wired from the
//! graph's Input `radius` into its Output of a signed distance - whose radius is set to 0.25 in the
//! Outline's Inspector, nested under the pick, as `outlined_disk`'s Bricks draw it. The picture:
//! `outlined_disk`'s white ring on transparent, half as wide - a quarter of the image's height
//! across -, as thick.

use super::outlined_disk::{DISK, DISK_GRAPH, OUTLINE, ROOT, scenes, shape_output};
use crate::Result;
use crate::coollab_tests::Project;
use crate::coollab_tests::{image_output, ui_node, wire};
use crate::test_definition::Authored;
use coollab_formats::ui_graph::{Owner, UiGraph, UiNode, UiNodeIndex, owned_id};
use coollab_formats::{GRAPH_UI_NODE_PIN, GraphScene, InputDeclaration, PlacedScene, StoredKind};
use runtime::AuthoredId;
use runtime::ValueKey;
use scene_format::{Scene, SceneHashes};
use slots::prelude::{NumberValue, Value};
use slots::{EditingSpec, LeafType, SlotId, SlotPath, SlotType, ValueType};

pub fn test() -> Result<Project> {
    let mut scenes = scenes()?;
    let disk_of_a_radius = UiGraph::new(
        DISK_GRAPH,
        vec![
            ui_node("radius", StoredKind::Input(radius_input()?)),
            ui_node("disk", StoredKind::Scene(PlacedScene::new(DISK))),
            ui_node("shape", StoredKind::Output(shape_output()?)),
        ],
        vec![
            wire(0, GRAPH_UI_NODE_PIN, 1, "radius")?,
            wire(1, "main", 2, GRAPH_UI_NODE_PIN)?,
        ],
    );
    scenes.insert_keeping_compiles(Scene::from_source(
        DISK_GRAPH,
        "disk graph",
        SceneHashes::of_whole_source(0),
        GraphScene::new(disk_of_a_radius, scenes.clone()),
    ));
    let outline = ui_node("outline", StoredKind::Scene(PlacedScene::new(OUTLINE)));
    let shape = SlotId::new("shape")?;
    let mut picked = UiNode::new(
        owned_id(outline.id(), &shape, DISK_GRAPH),
        "disk graph",
        StoredKind::Scene(PlacedScene::new(DISK_GRAPH)),
    );
    picked.owner = Some(Owner::Input {
        node: outline.id(),
        input: shape,
    });
    let radius = (
        ValueKey::AuthoredValue {
            scene: ROOT,
            of: AuthoredId::from(picked.id()),
            slot: SlotPath::of_slot(SlotId::new("radius")?),
        },
        Value::Number(NumberValue(0.25)),
    );
    let image = ui_node(
        "image",
        StoredKind::Output(image_output(SlotType::Leaf(LeafType::IMAGE))?),
    );
    let graph = UiGraph::new(
        ROOT,
        vec![outline, picked, image],
        vec![
            wire(1, "shape", 0, "shape")?,
            wire(0, "main", 2, GRAPH_UI_NODE_PIN)?,
        ],
    );
    Ok(Project {
        graph,
        shown: UiNodeIndex(2),
        scenes,
        authored: Authored {
            values: vec![radius],
            tables: Default::default(),
        },
    })
}

/// A Number, which the Disk reads as its radius, a Length: a graph scene placed as a function
/// takes no Input of a Length yet ("a single value of Length", not supported).
fn radius_input() -> Result<InputDeclaration> {
    Ok(InputDeclaration {
        id: SlotId::new("radius")?,
        label: "radius".to_owned(),
        slot_type: SlotType::Leaf(LeafType::single(ValueType::Number)),
        editing_spec: EditingSpec::default(),
        archetype_part: None,
    })
}
