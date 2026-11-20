use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;
use slots::{Encoding, IntWidth, Produces};

/// The index of each true element of `mask`, in order (`OpIndicesOfTrue`):
/// the rows a Filter keeps, which `DtnGatherElements` gathers each column
/// by.
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpIndicesOfTrue)]
pub struct DtnIndicesOfTrue {
    pub label: Option<String>,
    pub mask: InputPin<DtyBuffer<DtyBool>>,
}

impl DtnIndicesOfTrue {
    pub fn new() -> Self {
        Self::default()
    }

    fn produces(&self) -> Produces {
        Produces::Fixed(Encoding::Integer(IntWidth::I64))
    }
}

impl_ir_node!(DtnIndicesOfTrue => DtyBuffer<DtyInteger>, IndicesOfTrue, produces Self::produces);
