use crate::hir_graph::HirNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// The magnitudes of its audio buffer's FFT: a Table's columns each get
/// their own (`HirForEachColumn`). See `56-ISF Audio.md`.
#[derive(Debug, Clone, HirNode)]
#[hir_node(op = OpFft)]
pub struct HirFft {
    pub label: Option<String>,
    pub output_bin_count: u32,
    pub audio: InputPin<DtyBuffer<DtyNumber>>,
}

impl HirFft {
    pub fn new(output_bin_count: u32) -> Self {
        Self {
            output_bin_count,
            ..Default::default()
        }
    }

    pub fn labeled(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }
}

impl_ir_node!(HirFft => DtyBuffer<DtyNumber>, Fft);
