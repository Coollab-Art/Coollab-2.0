use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use runtime::operations::prelude::*;

/// Indices baked into the graph. `IndexData` carries its own width, so the
/// format a draw binds with can never disagree with the bytes.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
#[data_node(op = OpIndexBuffer)]
pub struct DtnIndexBuffer {
    pub label: Option<String>,
    pub data: IndexData,
}

impl DtnIndexBuffer {
    pub fn new(data: IndexData) -> Self {
        Self { label: None, data }
    }
}

impl_ir_node!(DtnIndexBuffer => DtyIndexBuffer, IndexBuffer);
