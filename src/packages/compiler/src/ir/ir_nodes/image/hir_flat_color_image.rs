use crate::hir_graph::HirNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::ImageData;
use runtime::operations::prelude::*;
use slots::prelude::ColorValue;
use slots::{Format, ProducedEncoding, Stored};

/// Produces a flat single-color image (also the magenta unwired-pin fallback).
/// The color is a `Pin<Color>` so it can be driven by a stored value or another
/// HirNode; see `88-FlatColor Color Pin.md`. The `size` pin (normally fed by
/// the render size) sizes the image so it fills its target rather than being
/// letterboxed when the root is fitted; see `103-FlatColor Output Size Pin.md`.
#[derive(Debug, Clone, HirNode)]
#[hir_node(op = OpFlatColorImage)]
pub struct HirFlatColorImage {
    pub label: Option<String>,
    #[hir_node(cpu_value_encodings)]
    pub color: InputPin<DtyColor>,
    pub size: InputPin<DtyImageSize>,
    /// How a constant colour is stored, known when compiling (`of_constant`);
    /// `None` for a colour known only at runtime.
    declared_stored: Option<Stored>,
}

impl HirFlatColorImage {
    /// Of the colour its `color` pin gives at runtime.
    pub fn new() -> Self {
        Self::default()
    }

    /// Of `color`, a constant its `color` pin is connected to
    /// (`flat_color_image`): how it is stored is then known when compiling,
    /// and the op verifies it.
    pub(crate) fn of_constant(color: ColorValue) -> Self {
        Self {
            declared_stored: Some(ImageData::flat_color_storage(color)),
            ..Self::default()
        }
    }

    /// Stored as holds its colour, which only the colour tells: 8 bits for
    /// one in [0, 1], floats for one past it (`ImageData::flat_color`).
    fn produces(&self) -> (ProducedEncoding, Option<Format>) {
        match self.declared_stored {
            Some(stored) => (
                ProducedEncoding::Fixed(stored.encoding()),
                Some(stored.format()),
            ),
            None => (ProducedEncoding::AtRuntime, None),
        }
    }
}

impl_ir_node!(HirFlatColorImage => DtyColorImage, FlatColorImage, produces Self::produces);
