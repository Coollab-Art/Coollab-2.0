use crate::ir::{impl_ir_node, IrInputPin, IrNodeView, IrOutputPin};
use ir_derive::IrInputPins;
use runtime::operations::prelude::*;

#[derive(Debug, Clone, Default)]
pub struct IrnAnimateTextScale {
    pub label: Option<String>,
    pub input_pins: AnimateTextScalePins,
}

#[derive(Debug, Clone, IrInputPins)]
pub struct AnimateTextScalePins {
    pub text: IrInputPin<dtype::RichText>,
    pub time: IrInputPin<dtype::Float>,
    pub duration: IrInputPin<dtype::Float>,
    pub delay_per_char: IrInputPin<dtype::Float>,
    pub start_scale: IrInputPin<dtype::Float>,
    pub end_scale: IrInputPin<dtype::Float>,
}

impl IrNodeView for IrnAnimateTextScale {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    fn input_pins(&self) -> Vec<&dyn crate::ir::InputPinView> {
        self.input_pins.views()
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn crate::ir::InputPinView> {
        self.input_pins.views_mut()
    }
    fn output_pins(&self) -> Vec<IrOutputPin> {
        Self::output_pins_impl()
    }
}
impl_ir_node!(boxed IrnAnimateTextScale => RichText, AnimateTextScale);
