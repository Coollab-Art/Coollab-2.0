use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// For deliberate, in-graph resizing to a chosen resolution. NOT how the graph
/// output is fit to the requested render size - the runtime does that at the
/// output boundary. See `81-Render Size at the Output Boundary.md`.
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpResizeImage)]
pub struct DtnResizeImage {
    pub label: Option<String>,
    pub image: InputPin<DtyImage>,
    pub placement: InputPin<DtyResizePlacement>,
    pub filter: InputPin<DtyInterpolationFilter>,
    pub target_size: InputPin<DtyImageSize>,
}

impl DtnResizeImage {
    pub fn new() -> Self {
        Self::default()
    }
}

impl_ir_node!(boxed DtnResizeImage => DtyImage, ResizeImage);
