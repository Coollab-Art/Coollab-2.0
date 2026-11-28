use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::ImageData;
use runtime::operations::prelude::*;
use slots::prelude::ColorValue;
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
    /// The encoding a constant colour is held in, known when compiling
    /// (`of_constant`); `None` for a colour known only at runtime.
    declared_encoding: Option<Encoding>,
}

impl DtnFlatColorImage {
    /// Of the colour its `color` pin gives at runtime.
    pub fn new() -> Self {
        Self::default()
    }

    /// Of `color`, a constant its `color` pin is connected to
    /// (`flat_color_image`): its encoding is then known when compiling, and
    /// the op verifies it.
    pub(crate) fn of_constant(color: ColorValue) -> Self {
        Self {
            declared_encoding: Some(ImageData::flat_color_encoding(color)),
            ..Self::default()
        }
    }

    /// In an encoding holding its colour, which only the colour tells: 8 bits
    /// for one in [0, 1], floats for one past it (`ImageData::flat_color`).
    fn produces(&self) -> Produces {
        self.declared_encoding
            .map_or(Produces::AtRuntime, Produces::Fixed)
    }
}

impl_ir_node!(DtnFlatColorImage => DtyColorImage, FlatColorImage, produces Self::produces);
