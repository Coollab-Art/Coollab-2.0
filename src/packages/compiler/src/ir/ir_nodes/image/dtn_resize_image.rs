use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;
use slots::{Accepts, AlphaEncoding, ColorAccepts, ColorSpace, NormalizedWidth, Part};

/// Resizes an image to `target_size`, placed and filtered as its pins say; an
/// image already at that size passes through. It filters linear,
/// premultiplied light: averaging what pixels emit is linear's job (an Oklab
/// downscale of a fine black and white checkerboard gives its perceived
/// lightness, sRGB about 0.39, instead of the light it emits, about 0.73), and
/// a straight colour would bleed the colour of transparent pixels.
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
        let mut node = Self::default();
        node.image = node.image.with_accepts(Accepts::Color(ColorAccepts {
            spaces: Part::List(vec![ColorSpace::LinearSrgb]),
            alphas: Part::List(vec![AlphaEncoding::Premultiplied]),
            widths: Part::List(vec![NormalizedWidth::F16, NormalizedWidth::F32]),
        }));
        node
    }
}

impl_ir_node!(boxed DtnResizeImage => DtyImage, ResizeImage);
