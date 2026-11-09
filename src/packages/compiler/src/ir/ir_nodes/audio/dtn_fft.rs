use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// Computes FFT on each channel of its audio buffer input. See `56-ISF Audio.md`.
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpFft)]
pub struct DtnFft {
    pub label: Option<String>,
    pub output_bin_count: u32,
    pub audio: InputPin<DtyBuffer>,
}

impl DtnFft {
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

impl_ir_node!(DtnFft => DtyBuffer, Fft);
