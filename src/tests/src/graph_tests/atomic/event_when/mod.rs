//! An event made of a Bool: fires on the frames the Bool holds, here those
//! of an even index (frames 0 and 2 fire, 1 does not).

use crate::Result;
use compiler::data_graph::*;
use compiler::ir::*;
use runtime::operations::Comparison;
use slots::prelude::NumberValue;
use slots::{ClockRole, InheritedRole};

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();
    let frame_index = graph.role_parameter(&InheritedRole::Clock(ClockRole::FrameIndex));
    let is_even = {
        let mut is_even = DtnMathExpression::new("1 - ({frame} - 2 * floor({frame} / 2))");
        is_even.input_pin("frame")?.connect(frame_index)?;
        graph.add_node(is_even)
    };
    let mut condition = DtnCompareNumbers::new(Comparison::Greater);
    condition.x.connect(is_even);
    condition
        .y
        .connect(graph.add_node(DtnConstant::new(NumberValue(0.5))));
    let condition = graph.add_node(condition);
    let mut when = DtnEventWhen::new();
    when.condition.connect(condition);
    let event = graph.add_node(when);
    graph.set_output(event);
    Ok(Box::new(graph))
}
