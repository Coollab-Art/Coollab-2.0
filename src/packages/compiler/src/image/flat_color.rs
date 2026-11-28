use crate::data_graph::{DataGraph, GraphBuilder};
use crate::ir::{DtnConstant, DtnFlatColorImage};
use crate::pin::OutputPin;
use runtime::operations::prelude::{DtyColorImage, DtyImageSize};
use slots::prelude::ColorValue;

/// A single-colour image of `size` - the flat producer a pass falls back to
/// when it has no real image to read. A free function rather than a DataNode
/// because most callers need the `DataGraph` form below - see
/// `157-Shared Compiler Helpers.md`.
pub fn flat_color_image(
    graph: &mut impl GraphBuilder,
    size: OutputPin<DtyImageSize>,
    color: ColorValue,
) -> OutputPin<DtyColorImage> {
    let mut flat_color = DtnFlatColorImage::of_constant(color);
    flat_color
        .color
        .connect(graph.add_node(DtnConstant::new(color)));
    flat_color.size.connect(size);
    graph.add_node(flat_color)
}

/// A generator of a flat `color` filling the render size, which its caller
/// passes: no positional parameter, one image out.
pub fn flat_color_initial(color: ColorValue) -> DataGraph {
    let mut graph = DataGraph::new();
    let size = graph.render_size();
    let image = flat_color_image(&mut graph, size, color);
    graph.set_output(image);
    graph
}
