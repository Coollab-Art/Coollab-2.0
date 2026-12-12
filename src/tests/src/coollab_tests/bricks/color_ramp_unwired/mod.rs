//! The shipped Color Ramp placed alone, nothing wired into its `t`: it places the Linear Gradient,
//! so the picture is the ramp itself across the image - opaque red on the left blending through
//! Oklab into opaque blue on the right, a band the image's height wide, held flat past it - not
//! its first key's colour everywhere.

use crate::Result;
use crate::coollab_tests::{Project, add_shipped_brick, image_output_node, ui_node, wire};
use crate::test_definition::Authored;
use coollab_formats::ui_graph::{UiGraph, UiNodeIndex};
use coollab_formats::{GRAPH_UI_NODE_PIN, PlacedScene, UiNodeKind};
use runtime::{AuthoredTables, TableId};
use scene_format::{SceneId, Scenes};
use slots::{NamedTable, SlotId, SlotPath, TableRows, ValueType};
use table::AuthoredTable;

const ROOT: SceneId = SceneId::from_raw(0);
const COLOR_RAMP: SceneId = SceneId::from_raw(1);

pub fn test() -> Result<Project> {
    let ramp = ui_node("ramp", UiNodeKind::Scene(PlacedScene::new(COLOR_RAMP)));
    let named = NamedTable::KeyframeTable(ValueType::Color);
    let keys = serde_json::json!([
        {"position": 0, "value": {"r": 1, "g": 0, "b": 0, "a": 1}, "interpolation": "Linear"},
        {"position": 1, "value": {"r": 0, "g": 0, "b": 1, "a": 1}, "interpolation": "Linear"},
    ]);
    let mut tables = AuthoredTables::new();
    tables.set(
        TableId::of_unwired_input(ROOT, ramp.id, &SlotPath::of_slot(SlotId::new("keys")?)),
        AuthoredTable::of_declared(&named, &TableRows::read(&named, &keys)?)?.cells()?,
    );
    let mut scenes = Scenes::new();
    add_shipped_brick(&mut scenes, COLOR_RAMP, "Color Ramp")?;
    Ok(Project {
        graph: UiGraph::new(
            ROOT,
            vec![ramp, image_output_node()?],
            vec![wire(0, "main", 1, GRAPH_UI_NODE_PIN)?],
        ),
        shown: UiNodeIndex(1),
        scenes,
        authored: Authored {
            values: Default::default(),
            tables,
        },
    })
}
