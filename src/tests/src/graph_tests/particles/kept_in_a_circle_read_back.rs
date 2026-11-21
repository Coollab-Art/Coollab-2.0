//! `kept_in_a_circle`'s Table, its rows counted on the GPU, read back whole (`DtnReadBack`): its
//! columns with their count, in one readback, so the CPU then knows how many rows it has, the
//! same for every column: the four points within 0.6 of the centre, and none of the slots past
//! the count. The GPU appends them in no fixed order, so the Table is sorted by `element_id` for
//! its CSV to compare.

use super::kept_in_a_circle::{kept_in_a_circle, points};
use crate::Result;
use compiler::data_graph::*;
use compiler::ir::*;
use compiler::table::DtnSortRows;
use slots::prelude::*;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();
    let (points, table) = points(&mut graph)?;
    let kept = kept_in_a_circle(&mut graph, points, &table)?;
    let read_back = {
        let mut read_back = DtnReadBack::new(kept.data_type())?;
        read_back.data.connect(kept)?;
        graph.add_node(read_back)
    };
    let sorted = {
        let mut sorted = DtnSortRows::new(table);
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
    Ok(Box::new(graph))
}
