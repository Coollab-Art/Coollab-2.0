//! `kept_in_a_circle`'s Table, its rows counted on the GPU, read back whole (`read_back_sorted`): the
//! CPU then knows how many rows it has, the same for every column: the four points within 0.6
//! of the centre, and none of the slots past the count. The GPU appends them in no fixed order,
//! so the Table is sorted by `element_id` for its CSV to compare.

use super::kept_in_a_circle::{kept_in_a_circle, points};
use super::read_back_sorted;
use crate::Result;
use compiler::hir_graph::*;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let (points, table) = points(&mut graph)?;
    let kept = kept_in_a_circle(&mut graph, points, &table)?;
    let sorted = read_back_sorted(&mut graph, kept, &table, "element_id")?;
    graph.set_output(sorted);
    Ok(Box::new(graph))
}
