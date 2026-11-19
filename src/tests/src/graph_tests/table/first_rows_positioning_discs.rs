//! `columns_positioning_discs`'s Table cut to its first two rows by a
//! DataNode built against whatever Table it is given (`DtnKeepFirstRows`):
//! only the sun and the moon are drawn, from columns of the same type, the
//! text column cut along with the others.

use super::columns_positioning_discs::{DRAW_WGSL, table};
use crate::Result;
use crate::graph_tests::one_invocation_per_pixel;
use compiler::data_graph::*;
use compiler::gpu_helpers::{DtnAllInOneComputePass, TextureReads};
use compiler::ir::*;
use compiler::table::DtnKeepFirstRows;
use slots::SlotId;
use slots::prelude::IntegerValue;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();
    let (table, bundle) = table(&mut graph)?;
    let first_rows = {
        let mut first_rows = DtnKeepFirstRows::new(bundle.clone())?;
        first_rows.table.connect(table)?;
        first_rows
            .count
            .connect(graph.add_node(DtnConstant::new(IntegerValue(2))));
        graph.add_node(first_rows)
    };
    let render_size = graph.render_size();
    let discs = {
        let mut pass = DtnAllInOneComputePass::new(DRAW_WGSL, TextureReads::NONE)?;
        pass.output_size()?.connect(render_size);
        one_invocation_per_pixel(&mut graph, &mut pass, render_size);
        for (binding, column) in [("xs", "x"), ("ys", "y"), ("radii", "radius")] {
            let mut member = DtnBundleMember::new(bundle.clone(), &SlotId::new(column)?)?;
            member.bundle.connect(first_rows.clone())?;
            pass.input_pin(binding)?.connect(graph.add_node(member))?;
        }
        graph.add_node(pass)
    };
    graph.set_output(discs.output_pin_named("image")?);
    Ok(Box::new(graph))
}
