use super::super::horizontal_pattern;
use crate::Result;
use compiler_backend::ir::*;
use values::prelude::PathValue;

pub fn test() -> Result<Ir> {
    let mut graph = IrnGraph::new();
    let load_image = {
        let mut load_image = IrnLoadImage::new();
        load_image
            .input_pins
            .path
            .connect(graph.add_node(IrnConstant::new(PathValue::new(horizontal_pattern()))));
        graph.add_node(load_image)
    };
    graph.set_output(load_image);
    Ok(Ir::from_node(graph))
}
