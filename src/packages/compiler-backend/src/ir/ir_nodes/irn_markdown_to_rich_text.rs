use crate::ir::{impl_ir_node, IrInputPin, IrNodeView, IrOutputPin};
use ir_derive::IrInputPins;
use runtime::operations::prelude::*;

#[derive(Debug, Clone, Default)]
pub struct IrnMarkdownToRichText {
    pub label: Option<String>,
    pub input_pins: MarkdownToRichTextPins,
}

#[derive(Debug, Clone, IrInputPins)]
pub struct MarkdownToRichTextPins {
    pub text: IrInputPin<dtype::String>,
    pub font_size: IrInputPin<dtype::Float>,
    pub font_unit: IrInputPin<dtype::String>,
    pub color: IrInputPin<dtype::Color>,
}

impl IrNodeView for IrnMarkdownToRichText {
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
impl_ir_node!(boxed IrnMarkdownToRichText => RichText, MarkdownToRichText);
