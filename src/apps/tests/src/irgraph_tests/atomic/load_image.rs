use super::super::{horizontal_pattern, new_graph};
use crate::Result;
use compiler_backend::ir::*;
use values::prelude::PathValue;

pub fn test() -> Result<IrGraph> {
    let mut graph = new_graph();
    let mut node = IrnLoadImage::new(false);
    node.path
        .connect_raw(graph.add_node(IrnConstant::new(PathValue::new(horizontal_pattern()))));
    let node = graph.add_node(node);
    graph.set_output(node);
    Ok(graph)
}
