use crate::hir_graph::HirNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;
use slots::{Encoding, Format, ProducedEncoding};

/// The index of each true element of `mask`, in order (`OpIndicesOfTrue`):
/// the rows a Filter keeps, which `HirGatherElements` gathers each column
/// by.
#[derive(Debug, Clone, HirNode)]
#[hir_node(op = OpIndicesOfTrue)]
pub struct HirIndicesOfTrue {
    pub label: Option<String>,
    pub mask: InputPin<DtyBuffer<DtyBool>>,
}

impl HirIndicesOfTrue {
    pub fn new() -> Self {
        Self::default()
    }

    fn produces(&self) -> (ProducedEncoding, Option<Format>) {
        (
            ProducedEncoding::Fixed(Encoding::Integer),
            Some(Format::I64),
        )
    }
}

impl_ir_node!(HirIndicesOfTrue => DtyBuffer<DtyInteger>, IndicesOfTrue, produces Self::produces);
