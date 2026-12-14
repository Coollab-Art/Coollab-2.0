//! Composites over Tables: loading one from a CSV, counting its rows,
//! running work on each of a Table's columns, calling a picked function on
//! each row, and the table
//! operations - keeping a Table's first rows, sorting, filtering, adding
//! another's columns - each built against whatever Table it is placed on. A
//! Table's schema is static per compilation, so what runs per column is
//! unrolled when expanding: one copy of the work per column, each its own
//! HirNodes. An operation choosing rows chooses them once, as indices,
//! then gathers each column at them.

mod hir_add_columns;
mod hir_audio_window;
mod hir_call_on_each_row;
mod hir_downmix;
mod hir_filter_rows;
mod hir_for_each_column;
mod hir_keep_first_rows;
mod hir_load_csv;
mod hir_pack_table;
mod hir_row_count;
mod hir_sort_rows;
#[cfg(test)]
mod test_helpers;

pub use hir_add_columns::*;
pub use hir_audio_window::*;
pub use hir_call_on_each_row::*;
pub use hir_downmix::*;
pub use hir_filter_rows::*;
pub use hir_for_each_column::*;
pub use hir_keep_first_rows::*;
pub use hir_load_csv::*;
pub use hir_pack_table::*;
pub use hir_row_count::*;
pub use hir_sort_rows::*;

use crate::ir::{HirBundle, HirBundleMember, HirGatherElements, IrGraph};
use crate::pin::{InputPinGroup, OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::operations::prelude::{DataType, DtyBuffer, DtyInteger};
use slots::{Bundle, Member, SlotId, Table, same_as_produces};
use utils::Result;

/// The input pin of each table operation taking the Table it works on.
const TABLE: &str = "table";

/// An output `name` of `table`, received by the input pin `input`, each of
/// its parts produced as it received it.
fn same_table_spec(name: &str, table: &Table, input: &str) -> OutputPinSpec {
    let slot_type = table.slot_type();
    let produces = match SlotId::new(input) {
        Ok(input) => same_as_produces(&slot_type, &input),
        // Known at runtime only, for a pin no slot id names.
        Err(_) => Vec::new(),
    };
    OutputPinSpec::new(name, DataType::Slot(slot_type)).with_produces(produces)
}

/// A Table of `table`, each of its members made by `member` (`HirBundle`).
fn table_of(
    graph: &mut IrGraph,
    label: Option<&str>,
    table: &Table,
    mut member: impl FnMut(&mut IrGraph, &Member) -> Result<OutputPin<TypedAtConstruction>>,
) -> Result<OutputPin<TypedAtConstruction>> {
    let mut rebuilt = HirBundle::new(Bundle::clone(table));
    rebuilt.label = label.map(str::to_owned);
    for each in table.members() {
        let made = member(graph, each)?;
        rebuilt.input_pin(each.id.as_str())?.connect(made)?;
    }
    Ok(graph.add_node(rebuilt))
}

/// The member `member` of `table`, a Bundle (a Table) of `table_type`.
pub(crate) fn member_of(
    graph: &mut IrGraph,
    table_type: &Bundle,
    table: &OutputPin<TypedAtConstruction>,
    member: &Member,
) -> Result<OutputPin<TypedAtConstruction>> {
    let mut value = HirBundleMember::new(table_type.clone(), &member.id)?;
    value.bundle.connect(table.clone())?;
    Ok(graph.add_node(value))
}

/// `value`, the member `member` of a Table, at the rows `rows` picks when it
/// is a column (`HirGatherElements`).
fn rows_picked(
    graph: &mut IrGraph,
    label: Option<&str>,
    member: &Member,
    value: OutputPin<TypedAtConstruction>,
    rows: OutputPin<DtyBuffer<DtyInteger>>,
) -> Result<OutputPin<TypedAtConstruction>> {
    column_made(member, value, |column| {
        let mut gathered = HirGatherElements::of(column)?;
        gathered.label = member_label(label, member);
        gathered.indices.connect(rows);
        Ok(graph.add_node(gathered))
    })
}

/// What `make` makes of `value`, the member `member` of a Table, when it is
/// a column; a table-wide value as it is.
fn column_made(
    member: &Member,
    value: OutputPin<TypedAtConstruction>,
    make: impl FnOnce(OutputPin<TypedAtConstruction>) -> Result<OutputPin<TypedAtConstruction>>,
) -> Result<OutputPin<TypedAtConstruction>> {
    match member.slot_type.column_type() {
        Some(_) => make(value),
        None => Ok(value),
    }
}

/// What the HirNodes a composite labeled `label` makes per member are
/// labeled: its label and the member's id.
fn member_label(label: Option<&str>, member: &Member) -> Option<String> {
    label.map(|label| format!("{label} ({})", member.id))
}
