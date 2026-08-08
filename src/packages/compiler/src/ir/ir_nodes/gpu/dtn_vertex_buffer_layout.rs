use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use runtime::operations::prelude::{DataType, DtyVertexBufferLayout};
use runtime::operations::wgpu;

/// A declarative node describing a `VertexBufferLayout`.
/// Since this evaluates entirely at compile-time during the codegen pass,
/// it does not emit an operation but uses `impl_ir_node!` to register into `IrGraph`.
#[derive(Debug, Clone, DataNode)]
pub struct DtnVertexBufferLayout {
    pub label: Option<String>,
    pub array_stride: wgpu::BufferAddress,
    pub step_mode: wgpu::VertexStepMode,
    pub attributes: Vec<wgpu::VertexAttribute>,
}

impl DtnVertexBufferLayout {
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

impl_ir_node!(DtnVertexBufferLayout => VertexBufferLayout, VertexBufferLayout);
