use super::super::horizontal_pattern;
use crate::Result;
use compiler::data_graph::*;
use compiler::image::DtnLoadImage;
use compiler::ir::*;
use values::prelude::PathValue;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();
    let load_image = {
        let mut load_image = DtnLoadImage::new();
        load_image
            .path
            .connect(graph.add_node(DtnConstant::new(PathValue::new(horizontal_pattern()))));
        graph.add_node(load_image)
    };
    graph.set_output(load_image);
    Ok(Box::new(graph))
}
