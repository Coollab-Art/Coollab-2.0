use crate::hir_graph::{DynOutputNode, HirNode};
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, PinType};
use runtime::operations::prelude::*;
use slots::{Produces, SlotType};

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
impl DynOutputNode for HirDecodeImage {
    fn pin_type(&self) -> PinType {
        DataType::Slot(SlotType::Leaf(self.pixels.image_type())).into()
    }
}

impl HirDecodeImage {
    /// Known from the file alone.
    fn produces(&self) -> Produces {
        Produces::AtRuntime
    }
}

impl_ir_node!(HirDecodeImage => typed, DecodeImage, produces Self::produces);
