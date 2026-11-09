//! `DtnLoadImage` with no file picked (an empty path): nothing is read, and
//! the node outputs a transparent image of the render size.

use crate::Result;
use compiler::data_graph::*;
use compiler::image::DtnLoadImage;
use compiler::ir::*;
use values::prelude::*;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let load_image = {
        let mut load_image = DtnLoadImage::new();
        load_image
            .path
            .connect(graph.add_node(DtnConstant::new(PathValue::new(""))));
        graph.add_node(load_image)
    };

    graph.set_output(load_image);
    Ok(Box::new(graph))
}
