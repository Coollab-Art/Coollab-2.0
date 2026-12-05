//! A function of one number previewed alone: a number's drawn as a plot, its curve white over grey
//! axes, from the left edge to the right over the arguments its caller gives, bottom to top over
//! the values (`HirPlot`); a colour's as a ramp, each column the colour of its argument
//! (`HirRamp`). Most are the shipped Keyframes, its keys a table its UiNode holds: each segment's
//! interpolation, the degenerate Bezier curves its code solves apart, and each extrapolation past
//! its keys, seen through a view wider than them.

use crate::Result;
use crate::coollab_tests;
use crate::coollab_tests::Project;
use crate::test_definition::Authored;
use coollab_formats::ui_graph::{UiGraph, UiNode, UiNodeIndex};
use coollab_formats::{BrickText, PlacedScene, UiNodeKind, shipped_modules};
use runtime::{AuthoredTables, NodeId, TableId, ValueKey};
use scene_format::{FileFormat, Scene, SceneHashes, SceneId, Scenes};
use slots::prelude::{EnumOption, EnumValue, Value};
use slots::{NamedTable, SlotId, SlotPath, TableRows, ValueType};
use std::path::Path;
use table::{AuthoredTable, RowId};

coollab_tests!(
    color_gradient_ramp,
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

/// How the Keyframes extends its keys, by its option's position.
#[derive(Clone, Copy)]
enum Extrapolation {
    Clamp,
    Repeat,
    PingPong,
}

/// The shipped Keyframes alone, previewed, its keys `rows` (a list of rows as a `KeyframeTable`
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
    }));
    shipped_alone(
        "Keyframes",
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

/// The shipped Brick `name` placed alone in the root and previewed, the table of its `keys` input
/// written as `keys` says, its other unwired inputs `values`.
fn shipped_alone(
    name: &str,
    keys: Option<(NamedTable, serde_json::Value)>,
    values: Vec<(&str, Value)>,
) -> Result<Project> {
    let node = UiNode::new(
        NodeId::new(0, utils::stable_hash(name)),
        name,
        UiNodeKind::Scene(PlacedScene::new(SHOWN)),
    );
    let at = |input: &str| -> Result<SlotPath> { Ok(SlotPath::of_slot(SlotId::new(input)?)) };
    let mut tables = AuthoredTables::new();
    if let Some((named, written)) = keys {
        let mut next_row = 0;
        let table = AuthoredTable::of_named(&named, &TableRows::read(&named, &written)?, || {
            next_row += 1;
            Ok(RowId::from_raw(next_row))
        })?;
        tables.set(
            TableId::of_unwired_input(ROOT, node.id, &at("keys")?),
            table.cells()?,
        );
    }
    let values = (values.into_iter())
        .map(|(input, value)| -> Result<(ValueKey, Value)> {
            let key = ValueKey::UnwiredNodeInput {
                scene: ROOT,
                node: node.id,
                slot: at(input)?,
            };
            Ok((key, value))
        })
        .collect::<Result<_>>()?;
    Ok(Project {
        graph: UiGraph {
            scene: ROOT,
            nodes: vec![node],
            connections: Vec::new(),
        },
        shown: UiNodeIndex(0),
        scenes: shipped_brick(name)?,
        authored: Authored { values, tables },
    })
}

/// The shipped Brick `name`, read as a project copies it.
fn shipped_brick(name: &str) -> Result<Scenes> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../apps/editor/res/Library/Bricks")
        .join(format!("{name}.clbbrick"));
    let source = BrickText::read(&path)?;
    let mut scenes = Scenes::new();
    scenes.insert_keeping_compiles(Scene::from_source(
        SHOWN,
        name,
        SceneHashes::of_whole_source(utils::stable_hash(source.text())),
        source.with_modules(shipped_modules()),
    ));
    Ok(scenes)
}
