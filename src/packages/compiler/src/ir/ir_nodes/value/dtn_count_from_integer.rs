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
    /// The name of the pin the count feeds, which a user error names.
    pub fed_pin: String,
}

impl DtnCountFromInteger {
    /// Feeding the pin named `fed_pin`.
    pub fn new(fed_pin: impl Into<String>) -> Self {
        Self {
            fed_pin: fed_pin.into(),
            ..Self::default()
        }
    }
}

impl_ir_node!(DtnCountFromInteger => DtyCount, CountFromInteger);
