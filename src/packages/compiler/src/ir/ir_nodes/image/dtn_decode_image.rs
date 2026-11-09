use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// Decodes an encoded image (PNG, JPEG, ...) from raw bytes. Pair it with
/// `DtnLoadFile` to read from disk, or `DtnEmbeddedFile` for bytes baked into
/// the graph; `DtnLoadImage` is the from-disk composite over the two.
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpDecodeImage)]
pub struct DtnDecodeImage {
    pub label: Option<String>,
    pub data: InputPin<DtyBytes>,
}

impl DtnDecodeImage {
    pub fn new() -> Self {
        Self::default()
    }
}

impl_ir_node!(DtnDecodeImage => DtyImage, DecodeImage);
