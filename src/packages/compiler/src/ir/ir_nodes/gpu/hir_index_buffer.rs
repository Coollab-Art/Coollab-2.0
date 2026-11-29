use crate::hir_graph::HirNode;
use crate::ir::impl_ir_node;
use runtime::operations::prelude::*;

/// Indices baked into the graph. `IndexData` carries its own width, so the
/// format a draw binds with can never disagree with the bytes.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
#[hir_node(op = OpIndexBuffer)]
pub struct HirIndexBuffer {
    pub label: Option<String>,
    pub data: IndexData,
}

impl HirIndexBuffer {
    pub fn new(data: IndexData) -> Self {
        Self { label: None, data }
    }
}

impl_ir_node!(HirIndexBuffer => DtyIndexBuffer, IndexBuffer);
