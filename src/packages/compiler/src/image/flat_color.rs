use crate::data_graph::{DataGraph, GraphBuilder};
use crate::ir::{DtnConstant, DtnFlatColorImage, DtnRenderSize};
use crate::pin::OutputPin;
use runtime::operations::prelude::DtyImage;
use values::prelude::ColorValue;

/// A single-colour image filling the render size - the flat producer a pass
/// falls back to when it has no real image to read. A free function rather than
/// a node because most callers need the `DataGraph` form below - see
/// `157-Shared Compiler Helpers.md`.
pub fn flat_color_image(graph: &mut impl GraphBuilder, color: ColorValue) -> OutputPin<DtyImage> {
    let mut flat_color = DtnFlatColorImage::new();
    flat_color
        .color
        .connect(graph.add_node(DtnConstant::new(color)));
    flat_color.size.connect(graph.add_node(DtnRenderSize));
    graph.add_node(flat_color)
}

/// [`flat_color_image`] as a gated container's body - what a `DtnStateRead`
/// evaluates on a miss, as an image state's initial value. Transparent is the
/// everyday correct start for a cleared buffer; a garish colour instead marks a
/// state that should not happen.
pub fn flat_color_fallback(color: ColorValue) -> DataGraph {
    let mut graph = DataGraph::new();
    let image = flat_color_image(&mut graph, color);
    graph.set_output(image);
    graph
}
