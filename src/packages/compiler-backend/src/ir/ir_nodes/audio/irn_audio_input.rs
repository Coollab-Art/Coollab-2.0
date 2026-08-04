use crate::ir::{InputPinView, DataNode, OutputPinSpec, impl_ir_node};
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

impl DataNode for IrnAudioInput {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        vec![]
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        vec![]
    }
    fn output_pins(&self) -> Vec<OutputPinSpec> {
        Self::output_pins_impl()
    }
}
impl_ir_node!(IrnAudioInput => MultiChannelBuffer, AudioInput);
