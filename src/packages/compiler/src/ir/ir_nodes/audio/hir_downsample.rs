use crate::hir_graph::HirNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// Its column of samples brought down to `count`, each standing for a run of them as `mode`
/// says (`OpDownsample`): a Table's columns each get their own (`HirForEachColumn`).
#[derive(Debug, Clone, HirNode)]
#[hir_node(op = OpDownsample, no_default)]
pub struct HirDownsample {
    pub label: Option<String>,
    pub count: u32,
    pub mode: DownsampleMode,
    pub samples: InputPin<DtyBuffer<DtyNumber>>,
}

impl HirDownsample {
    pub fn new(count: u32, mode: DownsampleMode) -> Self {
        hir_downsample_with_pins!({
            label: None,
            count,
            mode,
        })
    }

    pub fn labeled(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }
}

impl_ir_node!(HirDownsample => DtyBuffer<DtyNumber>, Downsample);
