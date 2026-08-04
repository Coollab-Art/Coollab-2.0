use crate::ir::{DataNode, OutputPinSpec, impl_ir_node};
use runtime::operations::prelude::*;

#[derive(Debug, Clone)]
pub struct IrnIndexBuffer {
    pub label: Option<String>,
    pub data: Vec<u32>,
}

impl IrnIndexBuffer {
    pub fn new() -> Self {
        Self {
            label: None,
            data: Vec::new(),
        }
    }
}

impl Default for IrnIndexBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl DataNode for IrnIndexBuffer {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    fn input_pins(&self) -> Vec<&dyn crate::ir::InputPinView> {
        vec![]
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn crate::ir::InputPinView> {
        vec![]
    }
    fn output_pins(&self) -> Vec<OutputPinSpec> {
        Self::output_pins_impl()
    }
}
impl_ir_node!(IrnIndexBuffer => IndexBuffer, IndexBuffer);
