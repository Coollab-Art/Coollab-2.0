use crate::hir_graph::HirNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// `OpDownsample` as an IrNode.
#[derive(Debug, Clone, HirNode)]
#[hir_node(op = OpDownsample, no_default)]
pub struct HirDownsample {
    pub label: Option<String>,
    pub sample_count: u32,
    pub samples: InputPin<DtyBuffer<DtyNumber>>,
}

impl HirDownsample {
    pub fn new(sample_count: u32) -> Self {
        hir_downsample_with_pins!({
            label: None,
            sample_count,
        })
    }

    pub fn labeled(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }
}

impl_ir_node!(HirDownsample => DtyBuffer<DtyNumber>, Downsample);
