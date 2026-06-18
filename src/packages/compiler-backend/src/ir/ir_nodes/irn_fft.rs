use crate::ir::{ir_input_pins, IrInputPin, IrNodeView, IrOutputPin};
use runtime::operations::prelude::*;

/// Computes FFT on each channel of its audio buffer input. See `56-ISF Audio.md`.
#[derive(Debug, Clone)]
pub struct IrnFft {
    pub label: Option<String>,
    pub audio: IrInputPin<data_type::Buffer>,
    /// How many frequency bins to output.
    pub output_sample_count: u32,
}

impl IrnFft {
    pub fn new(output_sample_count: u32) -> Self {
        Self {
            label: None,
            audio: IrInputPin::new("audio"),
            output_sample_count,
        }
    }

    pub fn labeled(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }
}

impl IrNodeView for IrnFft {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    ir_input_pins!(audio);
    fn output_pins(&self) -> Vec<IrOutputPin> {
        vec![IrOutputPin::new("output", DataType::Buffer)]
    }
}
