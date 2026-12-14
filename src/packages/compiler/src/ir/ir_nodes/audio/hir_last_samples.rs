use crate::hir_graph::HirNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;
use std::time::Duration;

/// The last `duration` of a column of samples taken at `sample_rate`, silence before its first:
/// one column of the audio role's window (`HirAudioWindow`).
#[derive(Debug, Clone, HirNode)]
#[hir_node(op = OpLastSamples)]
pub struct HirLastSamples {
    pub label: Option<String>,
    pub duration: Duration,
    pub samples: InputPin<DtyBuffer<DtyNumber>>,
    pub sample_rate: InputPin<DtyFrequency>,
}

impl HirLastSamples {
    pub fn new(duration: Duration) -> Self {
        Self {
            duration,
            ..Default::default()
        }
    }
}

impl_ir_node!(HirLastSamples => DtyBuffer<DtyNumber>, LastSamples);
