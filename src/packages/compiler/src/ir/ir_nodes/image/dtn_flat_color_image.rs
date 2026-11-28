use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;
use slots::{Encoding, Produces};

/// Produces a flat single-color image (also the magenta unwired-pin fallback).
/// The color is a `Pin<Color>` so it can be driven by a stored value or another
/// DataNode; see `88-FlatColor Color Pin.md`. The `size` pin (normally fed by
/// the render size) sizes the image so it fills its target rather than being
/// letterboxed when the root is fitted; see `103-FlatColor Output Size Pin.md`.
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpFlatColorImage)]
pub struct DtnFlatColorImage {
    pub label: Option<String>,
    #[data_node(accepts = ::slots::Accepts::held_by_value(::slots::TypeKind::Color))]
    pub color: InputPin<DtyColor>,
    pub size: InputPin<DtyImageSize>,
}

impl DtnFlatColorImage {
    pub fn new() -> Self {
        Self::default()
    }

    /// A `ColorValue`, sRGB with straight alpha, in 8 bits.
    fn produces(&self) -> Produces {
        Produces::Fixed(Encoding::SRGB_U8_STRAIGHT)
    }
}

impl_ir_node!(DtnFlatColorImage => DtyColorImage, FlatColorImage, produces Self::produces);
