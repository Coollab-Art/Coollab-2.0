//! A function of one number wired into the built-in Plot, which draws a number's as a curve, white
//! over grey axes, from the left edge to the right over the arguments its caller gives, bottom to
//! top over the values (`HirPlot`), or into Color Plot, which draws a colour's as a ramp, each
//! column the colour of its argument (`HirColorPlot`): a Brick, or a graph scene, passed as the
//! function of the input taking the number. Most are the shipped Keyframes, its keys a table its
//! UiNode holds: each segment's interpolation, the degenerate Bezier curves its code solves apart,
//! and each extrapolation past its keys, seen through a view wider than them.

use crate::Result;
use crate::coollab_tests;
use crate::coollab_tests::{Project, add_shipped_brick, wire};
use crate::test_definition::Authored;
use compiler::gpu_helpers::DRAWN_FUNCTION_INPUT;
use coollab_formats::ui_graph::NodeId;
use coollab_formats::ui_graph::{UiGraph, UiNode, UiNodeIndex};
use coollab_formats::{DrawnBy, PlacedScene, StoredKind};
use runtime::AuthoredId;
use runtime::{AuthoredTables, TableId, ValueKey};
use scene_format::{SceneId, Scenes};
use slots::prelude::{EnumOption, EnumValue, Value};
use slots::{NamedTable, SlotId, SlotPath, TableRows, ValueType};
use table::AuthoredTable;

coollab_tests!(
    color_ramp_plotted,
    graph_scene_plotted,
    keyframes_bezier,
    keyframes_bezier_double_root,
    keyframes_bezier_folded,
    keyframes_bezier_quadratic,
    keyframes_clamped,
    keyframes_constant,
    keyframes_linear,
    keyframes_no_key,
    keyframes_one_key,
    keyframes_ping_pong,
    keyframes_repeated,
    sine_plotted,
);

const ROOT: SceneId = SceneId::from_raw(0);
const SHOWN: SceneId = SceneId::from_raw(1);
const DRAWING: SceneId = SceneId::from_raw(2);

/// How the Keyframes extends its keys, by its option's position.
#[derive(Clone, Copy)]
enum Extrapolation {
    Clamp,
    Repeat,
    PingPong,
}

/// The shipped Keyframes plotted, its keys `rows` (a list of rows as a `KeyframeTable`
/// is written), extended past them as `extrapolation` says.
fn keyframes(rows: serde_json::Value, extrapolation: Extrapolation) -> Result<Project> {
    let (as_int, as_string) = match extrapolation {
        Extrapolation::Clamp => (0, "clamp"),
        Extrapolation::Repeat => (1, "repeat"),
        Extrapolation::PingPong => (2, "ping_pong"),
    };
    let extrapolation = Value::Enum(EnumValue::from_option(&EnumOption {
        as_int,
        as_string: as_string.to_owned(),
        shown_as: None,
    }));
    shipped_drawn(
        "Keyframes",
        DrawnBy::Plot,
        Some((NamedTable::KeyframeTable(ValueType::Number), rows)),
        vec![("extrapolation", extrapolation)],
    )
}

/// The Keyframes of the extrapolation tests: a rise then a fall to half, over the arguments 0 to 1.
fn keyframes_past_their_keys(extrapolation: Extrapolation) -> Result<Project> {
    keyframes(
        serde_json::json!([
            {"position": 0, "value": 0, "interpolation": "Linear"},
            {"position": 0.5, "value": 1, "interpolation": "Linear"},
            {"position": 1, "value": 0.5, "interpolation": "Linear"},
        ]),
        extrapolation,
    )
}

/// The shipped Brick `name` wired into what `drawn_by` names, which is previewed, the table of
/// its `keys` input written as `keys` says, its other unwired inputs `values`.
fn shipped_drawn(
    name: &str,
    drawn_by: DrawnBy,
    keys: Option<(NamedTable, serde_json::Value)>,
    values: Vec<(&str, Value)>,
) -> Result<Project> {
    let node = UiNode::new(
        NodeId::new(0, utils::stable_hash(name)),
        name,
        StoredKind::Scene(PlacedScene::new(SHOWN)),
    );
    let at = |input: &str| -> Result<SlotPath> { Ok(SlotPath::of_slot(SlotId::new(input)?)) };
    let mut tables = AuthoredTables::new();
    if let Some((named, written)) = keys {
        let table = AuthoredTable::of_declared(&named, &TableRows::read(&named, &written)?)?;
        tables.set(
            TableId::of_unwired_input(ROOT, AuthoredId::from(node.id()), &at("keys")?),
            table.cells()?,
        );
    }
    let values = (values.into_iter())
        .map(|(input, value)| -> Result<(ValueKey, Value)> {
            let key = ValueKey::AuthoredValue {
                scene: ROOT,
                of: AuthoredId::from(node.id()),
                slot: at(input)?,
            };
            Ok((key, value))
        })
        .collect::<Result<_>>()?;
    let drawing = UiNode::new(
        NodeId::new(0, utils::stable_hash(drawn_by.built_in().id)),
        drawn_by.built_in().id,
        StoredKind::Scene(PlacedScene::new(DRAWING)),
    );
    let mut scenes = Scenes::new();
    add_shipped_brick(&mut scenes, SHOWN, name)?;
    scenes.insert_keeping_compiles(drawn_by.scene(DRAWING));
    Ok(Project {
        graph: UiGraph::new(
            ROOT,
            vec![node, drawing],
            vec![wire(0, "main", 1, DRAWN_FUNCTION_INPUT)?],
        ),
        shown: UiNodeIndex(1),
        scenes,
        authored: Authored { values, tables },
    })
}
