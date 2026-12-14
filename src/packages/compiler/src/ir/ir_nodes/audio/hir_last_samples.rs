use crate::hir_graph::HirNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;
use std::time::Duration;

/// `OpLastSamples` as an IrNode: one column of the audio role's window (`HirAudioWindow`).
#[derive(Debug, Clone, HirNode)]
#[hir_node(op = OpLastSamples, no_default)]
pub struct HirLastSamples {
    pub label: Option<String>,
    pub duration: Duration,
    pub samples: InputPin<DtyBuffer<DtyNumber>>,
    pub sample_rate: InputPin<DtyFrequency>,
}

impl HirLastSamples {
    pub fn new(duration: Duration) -> Self {
        hir_last_samples_with_pins!({
            label: None,
            duration,
        })
    }

    pub fn labeled(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }
}

impl_ir_node!(HirLastSamples => DtyBuffer<DtyNumber>, LastSamples);
