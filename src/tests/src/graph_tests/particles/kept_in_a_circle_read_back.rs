//! `kept_in_a_circle`'s Table, its rows counted on the GPU, read back whole (`HirReadBack`): its
//! columns with their count, in one readback, so the CPU then knows how many rows it has, the
//! same for every column: the four points within 0.6 of the centre, and none of the slots past
//! the count. The GPU appends them in no fixed order, so the Table is sorted by `element_id` for
//! its CSV to compare. Nothing is read back before the readback lands, which a test, awaiting it,
//! never shows: the match's case without a Table gives an empty one.

use super::kept_in_a_circle::{kept_in_a_circle, points};
use crate::Result;
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::table::HirSortRows;
use runtime::operations::prelude::DataType;
use slots::Table;
use slots::prelude::*;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let (points, table) = points(&mut graph)?;
    let kept = kept_in_a_circle(&mut graph, points, &table)?;
    let table_type = kept.pin_type().into_data_type()?;
    let read_back = {
        let mut read_back = HirReadBack::new(kept.pin_type().into_data_type()?)?;
        read_back.data.connect(kept)?;
        graph.add_node(read_back)
    };
    let sorted = {
        let mut sorted = HirMatchOption::new(
            table_type.clone(),
            table_type.clone(),
            Box::new(sorted_by_id(&table, table_type)?),
            Box::new(empty(&table)?),
        );
        sorted.option.connect(read_back)?;
        graph.add_node(sorted)
    };
    graph.set_output(sorted);
    Ok(Box::new(graph))
}

/// The Table it is called with, sorted by `element_id`.
fn sorted_by_id(table: &Table, table_type: DataType) -> Result<HirGraph> {
    let mut graph = HirGraph::new();
    let read_back = graph.add_parameter_dyn("table", table_type);
    let sorted = {
        let mut sorted = HirSortRows::new(table.clone());
        sorted.table.connect(read_back)?;
        sorted
            .key
            .connect(graph.add_node(HirConstant::new(TextValue("element_id".to_owned()))));
        sorted
            .descending
            .connect(graph.add_node(HirConstant::new(BoolValue(false))));
        graph.add_node(sorted)
    };
    graph.set_output(sorted);
    Ok(graph)
}

/// A `table` of no row.
fn empty(table: &Table) -> Result<HirGraph> {
    super::no_rows(table)
}
