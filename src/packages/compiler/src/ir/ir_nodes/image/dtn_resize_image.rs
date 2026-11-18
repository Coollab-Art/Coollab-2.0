use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// Resizes an image to `target_size`: a resize the author places, and the fit
/// of a root's image to its render size (`fitted_to_render_size`).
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
