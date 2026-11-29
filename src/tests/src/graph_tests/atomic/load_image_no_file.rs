//! `HirLoadImage` with no file picked (an empty path): nothing is read, and
//! the node outputs a transparent image of the render size.

use crate::Result;
use compiler::hir_graph::*;
use compiler::image::HirLoadImage;
use compiler::ir::*;
use slots::prelude::*;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();

    let load_image = {
        let mut load_image = HirLoadImage::new();
        load_image
            .path
            .connect(graph.add_node(HirConstant::new(PathValue::new(""))));
        graph.add_node(load_image)
    };

    graph.set_output(load_image);
    Ok(Box::new(graph))
}
