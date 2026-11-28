use crate::data_graph::{DataNode, DynOutputNode};
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;
use slots::{Produces, SlotType};

/// Decodes an encoded image (PNG, JPEG, ...) from raw bytes. Pair it with
/// `DtnLoadFile` to read from disk, or `DtnEmbeddedFile` for bytes baked into
/// the graph; `DtnLoadImage` is the from-disk composite over the two.
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpDecodeImage)]
pub struct DtnDecodeImage {
    pub label: Option<String>,
    pub data: InputPin<DtyBytes>,
    /// What the file's pixels are, which they are decoded as whatever its
    /// depth: a `Color` unless its reader knows better.
    pub pixels: FilePixels,
}

impl DtnDecodeImage {
    pub fn new() -> Self {
        Self::default()
    }
}

/// An image of its pixels.
impl DynOutputNode for DtnDecodeImage {
    fn data_type(&self) -> DataType {
        DataType::Slot(SlotType::Simple(self.pixels.image_type()))
    }
}

impl DtnDecodeImage {
    /// Known from the file alone.
    fn produces(&self) -> Produces {
        Produces::AtRuntime
    }
}

impl_ir_node!(DtnDecodeImage => typed, DecodeImage, produces Self::produces);
