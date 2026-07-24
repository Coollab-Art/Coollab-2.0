use crate::ir::{InputPin, InputPinView, IrNodeView, IrOutputPin, impl_ir_node};
use ir_derive::IrInputPins;
use runtime::operations::prelude::*;
use runtime::operations::wgpu;

/// Produces a depth texture initialized to a specific size.
#[derive(Debug, Clone)]
pub struct IrnUninitializedDepth {
    pub label: Option<String>,
    pub format: wgpu::TextureFormat,
    pub input_pins: UninitializedDepthPins,
}

impl IrnUninitializedDepth {
    pub fn new(format: wgpu::TextureFormat) -> Self {
        Self {
            label: None,
            format,
            input_pins: UninitializedDepthPins::default(),
        }
    }
}

#[derive(Debug, Clone, IrInputPins)]
pub struct UninitializedDepthPins {
    pub size: InputPin<DtyImageSize>,
}

impl IrNodeView for IrnUninitializedDepth {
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
impl_ir_node!(IrnUninitializedDepth => Depth, UninitializedDepth);
