use crate::ir::{impl_ir_node, InputPin, InputPinView, IrNodeView, IrOutputPin};
use ir_derive::IrInputPins;
use runtime::operations::prelude::*;

#[derive(Debug, Clone, Default)]
pub struct IrnImageSize {
    pub label: Option<String>,
    pub input_pins: ImageSizePins,
}

#[derive(Debug, Clone, IrInputPins)]
pub struct ImageSizePins {
    pub image: InputPin<dtype::Image>,
}

impl IrNodeView for IrnImageSize {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        self.input_pins.views()
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        self.input_pins.views_mut()
    }
    fn output_pins(&self) -> Vec<IrOutputPin> {
        Self::output_pins_impl()
    }
}
impl_ir_node!(IrnImageSize => ImageSize, ImageSize);
