use super::super::horizontal_pattern;
use crate::Result;
use compiler_backend::ir::*;
use values::prelude::PathValue;

pub fn test() -> Result<Ir> {
    let mut graph = IrnGraph::default();
    let mut node = IrnLoadImage::new(false);
    node.input_pins
        .path
        .connect_raw(graph.add_node(IrnConstant::new(PathValue::new(horizontal_pattern()))));
    let node = graph.add_node(node);
    graph.set_output(node);
    Ok(Ir::from_node(graph))
}
