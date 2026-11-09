use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use runtime::operations::prelude::*;
use std::time::Duration;

/// Currently reads from the system audio input device. Outputs
/// `Data::MultiChannelBuffer`. A source operation (no inputs). See `56-ISF Audio.md`.
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpAudioInput)]
pub struct DtnAudioInput {
    pub label: Option<String>,
    /// Length of the audio analysis window.
    pub input_duration: Duration,
    /// How many samples to output (None = all samples from the window).
    pub output_sample_count: Option<u32>,
}

impl_ir_node!(DtnAudioInput => DtyMultiChannelBuffer, AudioInput);
