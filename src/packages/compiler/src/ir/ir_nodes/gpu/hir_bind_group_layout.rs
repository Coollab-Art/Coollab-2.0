use crate::hir_graph::HirNode;
use crate::ir::impl_ir_node;
use runtime::operations::prelude::*;

#[derive(Debug, Clone, HirNode)]
#[hir_node(op = OpBindGroupLayout)]
pub struct HirBindGroupLayout {
    pub label: Option<String>,
    pub layout: BindGroupLayoutDesc,
}

impl_ir_node!(HirBindGroupLayout => DtyBindGroupLayout, BindGroupLayout);
