use crate::ir::{DataNode, InputPin, InputPinView, OutputPinSpec, impl_ir_node};
use ir_derive::InputPins;
use runtime::operations::prelude::*;
use runtime::operations::wgpu;

/// Produces a depth texture initialized to a specific size.
#[derive(Debug, Clone, InputPins)]
#[pins(manual_default)]
pub struct DtnUninitializedDepth {
    pub label: Option<String>,
    pub format: wgpu::TextureFormat,
    pub size: InputPin<DtyImageSize>,
}

impl DtnUninitializedDepth {
    pub fn new(format: wgpu::TextureFormat) -> Self {
        Self {
            size: InputPin::new("size"),
            label: None,
            format,
        }
    }
}

impl DataNode for DtnUninitializedDepth {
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
impl_ir_node!(DtnUninitializedDepth => Depth, UninitializedDepth);
