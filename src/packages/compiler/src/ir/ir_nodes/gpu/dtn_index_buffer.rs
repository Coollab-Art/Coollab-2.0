use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use runtime::operations::prelude::*;

#[derive(Debug, Clone, Default, DataNode)]
pub struct DtnIndexBuffer {
    pub label: Option<String>,
    pub data: Vec<u32>,
}

impl DtnIndexBuffer {
    pub fn new() -> Self {
        Self::default()
    }
}

impl_ir_node!(DtnIndexBuffer => IndexBuffer, IndexBuffer);
