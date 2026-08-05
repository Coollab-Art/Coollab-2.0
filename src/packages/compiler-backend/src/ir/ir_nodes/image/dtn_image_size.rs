use crate::ir::{
    DataNode, InputPin, InputPinView, IntoOutputPin, OutputPinSpec, TypedAtConstruction,
    impl_ir_node,
};
use ir_derive::InputPins;
use runtime::operations::prelude::*;

/// Reads the pixel size of a texture. The input is a `TypedAtConstruction` pin so
/// it accepts either a color image or a depth texture (both are `Data::Image` at
/// runtime, and `.size()` is format-agnostic); `codegen` validates it is one of
/// those. Built via `new`, which types the pin from its producer.
#[derive(Debug, Clone, InputPins)]
#[pins(manual_default)]
pub struct DtnImageSize {
    pub label: Option<String>,
    pub image: InputPin<TypedAtConstruction>,
}

impl DtnImageSize {
    pub fn new(producer: impl IntoOutputPin) -> Self {
        Self {
            label: None,
            image: InputPin::new_connected("image", producer),
        }
    }
}

impl DataNode for DtnImageSize {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        self.input_pins_impl()
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        self.input_pins_mut_impl()
    }
    fn output_pins(&self) -> Vec<OutputPinSpec> {
        Self::output_pins_impl()
    }
}
impl_ir_node!(DtnImageSize => ImageSize, ImageSize);
