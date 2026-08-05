use crate::ir::{DataNode, InputPin, InputPinView, OutputPinSpec, impl_ir_node};
use ir_derive::InputPins;
use runtime::operations::prelude::*;
use runtime::operations::wgpu;

#[derive(Debug, Clone, InputPins)]
#[pins(manual_default)]
pub struct DtnUninitializedImage {
    pub label: Option<String>,
    pub format: wgpu::TextureFormat,
    pub size: InputPin<DtyImageSize>,
}

impl DtnUninitializedImage {
    pub fn new(format: wgpu::TextureFormat) -> Self {
        Self {
            size: InputPin::new("size"),
            label: None,
            format,
        }
    }
}

impl DataNode for DtnUninitializedImage {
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
impl_ir_node!(DtnUninitializedImage => Image, UninitializedImage);
