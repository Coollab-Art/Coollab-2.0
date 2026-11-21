use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// An integer as a count a pass dispatches or draws (`OpCountFromInteger`):
/// what `insert_conversions` places wherever an `Integer` reaches a `Count`
/// pin. Nothing converts a count back but a readback (`DtnReadBack`): a
/// count may only be known on the GPU.
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpCountFromInteger)]
pub struct DtnCountFromInteger {
    pub label: Option<String>,
    pub integer: InputPin<DtyInteger>,
}

impl DtnCountFromInteger {
    pub fn new() -> Self {
        Self::default()
    }
}

impl_ir_node!(DtnCountFromInteger => DtyCount, CountFromInteger);
