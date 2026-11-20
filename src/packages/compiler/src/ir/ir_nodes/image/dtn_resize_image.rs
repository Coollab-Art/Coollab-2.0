use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, same_as_pin};
use runtime::operations::prelude::*;
use slots::{
    AcceptedRange, Accepts, AlphaEncoding, AlphaRemoval, ColorAccepts, ColorSpace, NormalizedWidth,
    Part, Produces,
};

/// Resizes an image to `target_size`, placed and filtered as its pins say; an
/// image already at that size passes through. It filters linear,
/// premultiplied light, which the compiler converts its input to
/// (`254-Encodings as Contracts.md`).
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpResizeImage)]
#[data_node(no_default)]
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

impl Default for DtnResizeImage {
    fn default() -> Self {
        let mut node = dtn_resize_image_with_pins!({ label: None });
        node.image = node.image.with_accepts(Accepts::Color(ColorAccepts {
            spaces: Part::List(vec![ColorSpace::LinearSrgb]),
            alphas: Part::List(vec![AlphaEncoding::Premultiplied]),
            widths: Part::List(vec![NormalizedWidth::F16, NormalizedWidth::F32]),
            range: AcceptedRange::Overshoot,
            alpha_removal: AlphaRemoval::default(),
        }));
        node
    }
}

impl DtnResizeImage {
    /// Resized in the encoding it received, once converted to what it
    /// accepts.
    fn produces(&self) -> Produces {
        same_as_pin(&self.image.name)
    }
}

impl_ir_node!(boxed DtnResizeImage => DtyImage, ResizeImage, produces Self::produces);
