use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// Each dimension clamped to at least one pixel:
/// a zero-sized texture is never what the author meant, and the GPU rejects it.
#[derive(Debug, Clone, DataNode)]
pub struct DtnImageSizeFromComponents {
    pub label: Option<String>,
    pub width: InputPin<DtyUint>,
    pub height: InputPin<DtyUint>,
}

impl DtnImageSizeFromComponents {
    pub fn new() -> Self {
        Self::default()
    }
}

impl_ir_node!(DtnImageSizeFromComponents => ImageSize, ImageSizeFromComponents);
