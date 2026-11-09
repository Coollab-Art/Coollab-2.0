use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use runtime::operations::prelude::*;

#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpBindGroupLayout)]
pub struct DtnBindGroupLayout {
    pub label: Option<String>,
    pub layout: BindGroupLayoutDesc,
}

impl_ir_node!(DtnBindGroupLayout => DtyBindGroupLayout, BindGroupLayout);
