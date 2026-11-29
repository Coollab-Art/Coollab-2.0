use crate::hir_graph::HirNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// An event firing on each step `condition` holds.
#[derive(Debug, Clone, HirNode)]
#[hir_node(op = OpEventWhen)]
pub struct HirEventWhen {
    pub label: Option<String>,
    pub condition: InputPin<DtyBool>,
}

impl HirEventWhen {
    pub fn new() -> Self {
        Self::default()
    }
}

impl_ir_node!(HirEventWhen => DtyEvent, EventWhen);
