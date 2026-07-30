use crate::ir::{IrNodeView, IrOutputPin, impl_ir_node};
use runtime::operations::prelude::*;

#[derive(Debug, Clone)]
pub struct IrnVertexBuffer {
    pub label: Option<String>,
    pub data: Vec<f32>,
}

impl IrnVertexBuffer {
    pub fn new() -> Self {
        Self {
            label: None,
            data: Vec::new(),
        }
    }
}

impl Default for IrnVertexBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl IrNodeView for IrnVertexBuffer {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    fn input_pins(&self) -> Vec<&dyn crate::ir::InputPinView> {
        vec![]
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn crate::ir::InputPinView> {
        vec![]
    }
    fn output_pins(&self) -> Vec<IrOutputPin> {
        Self::output_pins_impl()
    }
}
impl_ir_node!(IrnVertexBuffer => VertexBuffer, VertexBuffer);
