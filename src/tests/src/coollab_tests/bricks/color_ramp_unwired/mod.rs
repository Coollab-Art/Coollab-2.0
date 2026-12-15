//! The shipped Color Ramp placed alone, nothing wired into its `t`: it places the Linear Gradient,
//! so the picture is the ramp itself across the image - opaque red on the left blending through
//! Oklab into opaque blue on the right, a band the image's height wide, held flat past it - not
//! its first key's colour everywhere.

use crate::Result;
use crate::coollab_tests::{Project, add_shipped_brick, image_output_node, ui_node, wire};
use crate::test_definition::Authored;
use coollab_formats::ui_graph::{UiGraph, UiNodeIndex};
use coollab_formats::{GRAPH_UI_NODE_PIN, PlacedScene, StoredKind};
use runtime::AuthoredId;
use runtime::ValueKey;
use runtime::{AuthoredTables, TableId};
use scene_format::{SceneId, Scenes};
use slots::prelude::{EnumOption, EnumValue, Value};
use slots::{NamedTable, SlotId, SlotPath, TableRows, ValueType};
use table::AuthoredTable;

const ROOT: SceneId = SceneId::from_raw(0);
const COLOR_RAMP: SceneId = SceneId::from_raw(1);

pub fn test() -> Result<Project> {
    red_to_blue_alone((0.0, 1.0), (0, "clamp"))
}

/// The Color Ramp alone into the image Output, from opaque red at the position `from` to opaque
/// blue at `to`, extended beyond them as the option `extrapolation` (its number, its id) says.
pub(super) fn red_to_blue_alone(
    (from, to): (f64, f64),
    (as_int, extrapolation): (i64, &str),
) -> Result<Project> {
    let ramp = ui_node("ramp", StoredKind::Scene(PlacedScene::new(COLOR_RAMP)));
    let named = NamedTable::KeyframeTable(ValueType::Color);
    let keys = serde_json::json!([
        {"position": from, "value": {"r": 1, "g": 0, "b": 0, "a": 1}, "interpolation": "Linear"},
        {"position": to, "value": {"r": 0, "g": 0, "b": 1, "a": 1}, "interpolation": "Linear"},
    ]);
    let extrapolation = EnumValue::from_option(&EnumOption {
        as_int,
        as_string: extrapolation.to_owned(),
        shown_as: None,
    });
    let extrapolation_key = ValueKey::AuthoredValue {
        scene: ROOT,
        of: AuthoredId::from(ramp.id()),
        slot: SlotPath::of_slot(SlotId::new("extrapolation")?),
    };
    let mut tables = AuthoredTables::new();
    tables.set(
        TableId::of_unwired_input(
            ROOT,
            AuthoredId::from(ramp.id()),
            &SlotPath::of_slot(SlotId::new("keys")?),
        ),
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
            values: vec![(extrapolation_key, Value::Enum(extrapolation))],
            tables,
        },
    })
}
