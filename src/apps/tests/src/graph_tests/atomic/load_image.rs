//! `DtnLoadImage` fed by a constant path, output straight to the graph - the
//! 1:1 decode check. The picture is the test pattern itself, so any difference
//! here is a decoding or color-space problem rather than a rendering one.

use crate::Result;
use crate::graph_tests::horizontal_pattern;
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
