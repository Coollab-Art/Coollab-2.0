//! `DtnFlatColorImage` alone: the whole render size filled with one colour, which
//! a variant gives as the root's `color` input.

use crate::Result;
use compiler::data_graph::*;
use compiler::ir::*;
use runtime::operations::prelude::*;
use slots::prelude::*;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let color = graph.add_parameter_with_metadata::<DtyColor>(
        "color",
        ValueMetadata::Color(ColorMetadata {
            default: ColorValue::new(1., 0.5, 0., 1.),
            ..ColorMetadata::default()
        }),
    );
    let flat_color = {
        let mut flat_color = DtnFlatColorImage::new();
        flat_color.color.connect(color);
        flat_color.size.connect(graph.render_size());
        graph.add_node(flat_color)
    };
    graph.set_output(flat_color);
    Ok(Box::new(graph))
}
