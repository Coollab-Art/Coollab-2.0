use crate::ir::{InputPin, InputPinView, IrNodeView, IrOutputPin, impl_ir_node};
use ir_derive::IrInputPins;
use runtime::operations::prelude::*;
use runtime::operations::wgpu;

/// Produces an empty texture initialized to a specific size and format.
#[derive(Debug, Clone)]
pub struct IrnInitTexture {
    pub label: Option<String>,
    pub format: wgpu::TextureFormat,
    pub input_pins: InitTexturePins,
}

impl IrnInitTexture {
    pub fn new(format: wgpu::TextureFormat) -> Self {
        Self {
            label: None,
            format,
            input_pins: InitTexturePins::default(),
        }
    }
}

#[derive(Debug, Clone, IrInputPins)]
pub struct InitTexturePins {
    pub size: InputPin<dtype::ImageSize>,
}

impl IrNodeView for IrnInitTexture {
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
impl_ir_node!(IrnInitTexture => Image, InitTexture);
