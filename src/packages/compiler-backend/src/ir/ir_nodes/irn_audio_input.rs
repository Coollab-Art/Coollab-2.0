use crate::ir::{ir_input_pins, IrNodeView, IrOutputPin};
use runtime::operations::prelude::*;
use std::time::Duration;

/// Currently reads from the system audio input device. Outputs
/// `Data::MultiChannelBuffer`. A source operation (no inputs). See `56-ISF Audio.md`.
#[derive(Debug, Clone)]
pub struct IrnAudioInput {
    pub label: Option<String>,
    /// Length of the audio analysis window.
    pub input_duration: Duration,
    /// How many samples to output (None = all samples from the window).
    pub output_sample_count: Option<u32>,
}

impl IrNodeView for IrnAudioInput {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    ir_input_pins!();
    fn output_pins(&self) -> Vec<IrOutputPin> {
        vec![IrOutputPin::new("output", DataType::MultiChannelBuffer)]
    }
}
