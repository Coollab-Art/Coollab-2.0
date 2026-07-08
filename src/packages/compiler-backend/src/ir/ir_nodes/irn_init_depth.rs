use crate::ir::{impl_ir_node, InputPinView, IrInputPin, IrNodeView, IrOutputPin};
use ir_derive::IrInputPins;
use runtime::operations::prelude::*;
use runtime::operations::wgpu;

/// Produces a depth texture initialized to a specific size.
#[derive(Debug, Clone)]
pub struct IrnInitDepth {
    pub label: Option<String>,
    pub format: wgpu::TextureFormat,
    pub input_pins: InitDepthPins,
}

impl IrnInitDepth {
    pub fn new(format: wgpu::TextureFormat) -> Self {
        Self {
            label: None,
            format,
            input_pins: InitDepthPins::default(),
        }
    }
}

#[derive(Debug, Clone, IrInputPins)]
pub struct InitDepthPins {
    pub size: IrInputPin<dtype::ImageSize>,
}

impl IrNodeView for IrnInitDepth {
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
impl_ir_node!(IrnInitDepth => Image, InitDepth);
