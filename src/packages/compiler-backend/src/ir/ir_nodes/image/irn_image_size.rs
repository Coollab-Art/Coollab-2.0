use crate::ir::{
    InputPin, InputPinView, IntoOutputPin, DataNode, OutputPinSpec, TypedAtConstruction,
    impl_ir_node,
};
use runtime::operations::prelude::*;

/// Reads the pixel size of a texture. The input is a `TypedAtConstruction` pin so
/// it accepts either a color image or a depth texture (both are `Data::Image` at
/// runtime, and `.size()` is format-agnostic); `codegen` validates it is one of
/// those. Built via `new`, which types the pin from its producer.
#[derive(Debug, Clone)]
pub struct IrnImageSize {
    pub label: Option<String>,
    pub image: InputPin<TypedAtConstruction>,
}

impl IrnImageSize {
    pub fn new(producer: impl IntoOutputPin) -> Self {
        Self {
            label: None,
            image: InputPin::new_connected("image", producer),
        }
    }
}

impl DataNode for IrnImageSize {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        vec![&self.image]
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        vec![&mut self.image]
    }
    fn output_pins(&self) -> Vec<OutputPinSpec> {
        Self::output_pins_impl()
    }
}
impl_ir_node!(IrnImageSize => ImageSize, ImageSize);
