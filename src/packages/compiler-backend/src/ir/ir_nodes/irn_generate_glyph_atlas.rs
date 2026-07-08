use crate::ir::{impl_ir_node, IrInputPin, IrNodeView, IrOutputPin};
use ir_derive::IrInputPins;
use runtime::operations::prelude::*;

#[derive(Debug, Clone, Default)]
pub struct IrnGenerateGlyphAtlas {
    pub label: Option<String>,
    pub input_pins: GenerateGlyphAtlasPins,
}

#[derive(Debug, Clone, IrInputPins)]
pub struct GenerateGlyphAtlasPins {
    pub font_system: IrInputPin<dtype::FontSystem>,
    pub layout: IrInputPin<dtype::TextLayout>,
}


impl IrNodeView for IrnGenerateGlyphAtlas {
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
impl_ir_node!(IrnGenerateGlyphAtlas => GlyphAtlas, GenerateGlyphAtlas);
