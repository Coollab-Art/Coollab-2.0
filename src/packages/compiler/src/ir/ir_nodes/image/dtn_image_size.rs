use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, IntoOutputPin, TypedAtConstruction};
use runtime::operations::prelude::*;

/// Reads the pixel size of a texture. The input is a `TypedAtConstruction` pin so
/// it accepts either a color image or a depth texture (both are `Data::Image` at
/// runtime, and `.size()` is format-agnostic); `codegen` validates it is one of
/// those. Built via `new`, which types the pin from its producer.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnImageSize {
    pub label: Option<String>,
    pub image: InputPin<TypedAtConstruction>,
}

impl DtnImageSize {
    pub fn new(producer: impl IntoOutputPin) -> Self {
        Self {
            label: None,
            // Only its size is read.
            image: InputPin::new_connected("image", producer, slots::Accepts::any()),
        }
    }
}

impl_ir_node!(DtnImageSize => DtyImageSize, ImageSize);
