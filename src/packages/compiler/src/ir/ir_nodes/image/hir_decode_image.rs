use crate::hir_graph::{DataOutputNode, HirNode};
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;
use slots::{Format, ProducedEncoding, SlotType};

/// Decodes an encoded image (PNG, JPEG, ...) from raw bytes. Pair it with
/// `HirLoadFile` to read from disk, or `HirEmbeddedFile` for bytes baked into
/// the graph; `HirLoadImage` is the from-disk composite over the two.
#[derive(Debug, Clone, HirNode)]
#[hir_node(op = OpDecodeImage)]
pub struct HirDecodeImage {
    pub label: Option<String>,
    pub data: InputPin<DtyBytes>,
    /// What the file's pixels are, which they are decoded as whatever its
    /// depth: a `Color` unless its reader knows better.
    pub pixels: FilePixels,
}

impl HirDecodeImage {
    pub fn new() -> Self {
        Self::default()
    }
}

/// An image of its pixels.
impl DataOutputNode for HirDecodeImage {
    fn data_type(&self) -> DataType {
        DataType::Slot(SlotType::Leaf(self.pixels.image_type()))
    }
}

impl HirDecodeImage {
    /// Known from the file alone.
    fn produces(&self) -> (ProducedEncoding, Option<Format>) {
        (ProducedEncoding::AtRuntime, None)
    }
}

impl_ir_node!(HirDecodeImage => typed, DecodeImage, produces Self::produces);
