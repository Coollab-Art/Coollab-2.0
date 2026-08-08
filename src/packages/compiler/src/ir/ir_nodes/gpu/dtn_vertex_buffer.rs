use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use runtime::operations::prelude::*;

#[derive(Debug, Clone, Default, DataNode)]
pub struct DtnVertexBuffer {
    pub label: Option<String>,
    pub data: Vec<f32>,
}

impl DtnVertexBuffer {
    pub fn new() -> Self {
        Self::default()
    }
}

impl_ir_node!(DtnVertexBuffer => VertexBuffer, VertexBuffer);
