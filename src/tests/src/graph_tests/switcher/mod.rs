//! Graph tests for `HirSwitcher` - one layer of a Switcher, which shows one
//! of several clips and optionally crossfades between them.
//!
//! `selects_scene` covers the selection itself, an empty cell included.
//! `transition` covers the crossfade, and `clip_time_under_restart` a clip's
//! own clock, restarted on its return: both depend on *time*, so they drive
//! the selection from the clock rather than from an input the harness gives
//! once.
//! `radiance_and_color_scenes` covers what it shows: a `Color`, a scene giving
//! `Radiance` tonemapped.

use crate::Result;
use crate::graph_tests;
use compiler::hir_graph::HirGraph;
use compiler::ir::{HirConvertTo, HirSwitcher};
use compiler::pin::OutputPin;
use runtime::AuthoredId;
use runtime::operations::prelude::{DataType, DtyEnum, DtyInteger};
use slots::prelude::{EnumOption, EnumValue, Value};
use slots::{EditingSpec, EnumLabels, ResolvedConversion, ValueTypeStep};

graph_tests!(
    clip_time_under_restart,
    radiance_and_color_scenes,
    selects_scene,
    transition,
);

/// The id of the column `place` of a test's switcher.
fn column(place: u64) -> AuthoredId {
    AuthoredId::new(0, place)
}

/// The label of the selection's option naming the column `place`, its position among the
/// options.
fn column_label(place: u64) -> String {
    format!("column {place}")
}

/// Adds the empty columns `places` to `switcher`, each named by [`column_label`].
fn add_columns(switcher: &mut HirSwitcher, places: std::ops::Range<u64>) -> Result<()> {
    for place in places {
        switcher.add_column(column(place), column_label(place))?;
    }
    Ok(())
}

/// A selection of a switcher of `columns` columns, the root's input `selection`, starting on
/// the column 0: a config selects the column `n` by the option's int, `n`.
fn selection_input(graph: &mut HirGraph, columns: u64) -> OutputPin<DtyEnum> {
    let options: Vec<EnumOption> = (0..columns)
        .map(|place| EnumOption {
            as_int: i64::try_from(place).unwrap(),
            as_string: column_label(place),
            shown_as: None,
        })
        .collect();
    let first = Value::Enum(EnumValue::label_only(column_label(0)));
    graph.add_parameter_with_default::<DtyEnum>(
        "selection",
        first,
        EditingSpec::of_options(options),
    )
}

/// The selection naming the column at `place` among a switcher's `columns` columns, a number a
/// graph computes.
fn selection_at(
    graph: &mut HirGraph,
    place: OutputPin<DtyInteger>,
    columns: u64,
) -> Result<OutputPin<DtyEnum>> {
    let mut selection = HirConvertTo::<DtyEnum>::new_from(DataType::INTEGER);
    selection.conversion =
        ResolvedConversion::of_value_type_step(ValueTypeStep::EnumOption(EnumLabels {
            labels: (0..columns).map(column_label).collect(),
        }));
    selection.input.connect(place)?;
    Ok(graph.add_node(selection))
}
