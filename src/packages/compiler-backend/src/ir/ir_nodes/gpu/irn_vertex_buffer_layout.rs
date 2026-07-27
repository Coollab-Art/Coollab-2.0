use crate::ir::{InputPinView, IrNodeView, IrOutputPin, impl_ir_node};
use runtime::operations::prelude::{DataType, DtyVertexBufferLayout};
use runtime::operations::wgpu;

/// A declarative node describing a `VertexBufferLayout`.
/// Since this evaluates entirely at compile-time during the lowering pass,
/// it does not emit an operation but uses `impl_ir_node!` to register into `IrnGraph`.
#[derive(Debug, Clone)]
pub struct IrnVertexBufferLayout {
    pub label: Option<String>,
    pub array_stride: wgpu::BufferAddress,
    pub step_mode: wgpu::VertexStepMode,
    pub attributes: Vec<wgpu::VertexAttribute>,
}

impl IrnVertexBufferLayout {
    pub fn new(
        array_stride: wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode,
        attributes: Vec<wgpu::VertexAttribute>,
    ) -> Self {
        Self {
            label: None,
            array_stride,
            step_mode,
            attributes,
        }
    }
}

impl IrNodeView for IrnVertexBufferLayout {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        vec![]
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        vec![]
    }
    fn output_pins(&self) -> Vec<IrOutputPin> {
        Self::output_pins_impl()
    }
}
impl_ir_node!(IrnVertexBufferLayout => VertexBufferLayout, VertexBufferLayout);
