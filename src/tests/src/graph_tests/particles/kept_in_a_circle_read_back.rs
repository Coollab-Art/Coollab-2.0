//! `kept_in_a_circle`'s Table, its rows counted on the GPU, read back whole (`DtnReadBack`): its
//! columns with their count, in one readback, so the CPU then knows how many rows it has, the
//! same for every column: the four points within 0.6 of the centre, and none of the slots past
//! the count. The GPU appends them in no fixed order, so the Table is sorted by `element_id` for
//! its CSV to compare. Nothing is read back before the readback lands, which a test, awaiting it,
//! never shows: the match's case without a Table gives an empty one.

use super::kept_in_a_circle::{kept_in_a_circle, points};
use crate::Result;
use compiler::data_graph::*;
use compiler::ir::*;
use compiler::table::DtnSortRows;
use runtime::operations::prelude::DataType;
use slots::Table;
use slots::prelude::*;
use std::sync::Arc;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();
    let (points, table) = points(&mut graph)?;
    let kept = kept_in_a_circle(&mut graph, points, &table)?;
    let table_type = kept.data_type();
    let read_back = {
        let mut read_back = DtnReadBack::new(kept.data_type())?;
        read_back.data.connect(kept)?;
        graph.add_node(read_back)
    };
    let sorted = {
        let mut sorted = DtnMatchOption::new(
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
fn sorted_by_id(table: &Table, table_type: DataType) -> Result<DataGraph> {
    let mut graph = DataGraph::new();
    let read_back = graph.add_parameter_dyn("table", table_type);
    let sorted = {
        let mut sorted = DtnSortRows::new(table.clone());
        sorted.table.connect(read_back)?;
        sorted
            .key
            .connect(graph.add_node(DtnConstant::new(TextValue("element_id".to_owned()))));
        sorted
            .descending
            .connect(graph.add_node(DtnConstant::new(BoolValue(false))));
        graph.add_node(sorted)
    };
    graph.set_output(sorted);
    Ok(graph)
}

/// A `table` of no row.
fn empty(table: &Table) -> Result<DataGraph> {
    let mut graph = DataGraph::new();
    let mut parse = DtnParseCsv::new(table.clone())?;
    parse
        .bytes
        .connect(graph.add_node(DtnEmbeddedFile::new(Arc::new(
            b"position_x,position_y,size_x,size_y,element_id".to_vec(),
        ))));
    let empty = graph.add_node(parse);
    graph.set_output(empty);
    Ok(graph)
}
