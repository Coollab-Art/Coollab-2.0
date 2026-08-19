use crate::ir::{impl_ir_node, IrInputPin, IrNodeView, IrOutputPin};
use ir_derive::IrInputPins;
use runtime::operations::prelude::*;

#[derive(Debug, Clone, Default)]
pub struct IrnShapeText {
    pub label: Option<String>,
    pub input_pins: ShapeTextPins,
}

#[derive(Debug, Clone, IrInputPins)]
pub struct ShapeTextPins {
    pub font_system: IrInputPin<dtype::FontSystem>,
    pub text: IrInputPin<dtype::RichText>,
    pub line_height_multiplier: IrInputPin<dtype::Float>,
    pub letter_spacing: IrInputPin<dtype::Float>,
    pub letter_spacing_unit: IrInputPin<dtype::String>,
    pub alignment: IrInputPin<dtype::Enum>,
    pub max_width: IrInputPin<dtype::Float>,
    pub max_width_unit: IrInputPin<dtype::String>,
}


impl IrNodeView for IrnShapeText {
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
impl_ir_node!(boxed IrnShapeText => TextLayout, ShapeText);
