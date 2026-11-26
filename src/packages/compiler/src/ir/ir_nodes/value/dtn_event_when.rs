use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// An event firing on each step `condition` holds.
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpEventWhen)]
pub struct DtnEventWhen {
    pub label: Option<String>,
    pub condition: InputPin<DtyBool>,
}

impl DtnEventWhen {
    pub fn new() -> Self {
        Self::default()
    }
}

impl_ir_node!(DtnEventWhen => DtyEvent, EventWhen);
