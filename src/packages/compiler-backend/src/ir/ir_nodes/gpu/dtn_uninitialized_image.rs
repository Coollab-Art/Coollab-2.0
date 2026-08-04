use crate::ir::{InputPin, InputPinView, DataNode, OutputPinSpec, impl_ir_node};
use ir_derive::IrInputPins;
use runtime::operations::prelude::*;
use runtime::operations::wgpu;

#[derive(Debug, Clone)]
pub struct DtnUninitializedImage {
    pub label: Option<String>,
    pub format: wgpu::TextureFormat,
    pub input_pins: UninitializedImagePins,
}

impl DtnUninitializedImage {
    pub fn new(format: wgpu::TextureFormat) -> Self {
        Self {
            label: None,
            format,
            input_pins: UninitializedImagePins::default(),
        }
    }
}

#[derive(Debug, Clone, IrInputPins)]
pub struct UninitializedImagePins {
    pub size: InputPin<DtyImageSize>,
}

impl DataNode for DtnUninitializedImage {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        self.input_pins.views()
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        self.input_pins.views_mut()
    }
    fn output_pins(&self) -> Vec<OutputPinSpec> {
        Self::output_pins_impl()
    }
}
impl_ir_node!(DtnUninitializedImage => Image, UninitializedImage);
