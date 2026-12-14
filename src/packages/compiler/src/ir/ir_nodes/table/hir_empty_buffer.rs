use crate::hir_graph::HirNode;
use crate::ir::impl_ir_node;
use runtime::operations::prelude::*;

/// A buffer of no Number: the seed of a state of a buffer whose length its first write decides
/// (a spectrum's smoothed levels).
#[derive(Debug, Clone, Default, HirNode)]
#[hir_node(op = OpEmptyBuffer)]
pub struct HirEmptyBuffer {
    pub label: Option<String>,
}

impl HirEmptyBuffer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn labeled(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }
}

impl_ir_node!(HirEmptyBuffer => DtyBuffer<DtyNumber>, EmptyBuffer);
