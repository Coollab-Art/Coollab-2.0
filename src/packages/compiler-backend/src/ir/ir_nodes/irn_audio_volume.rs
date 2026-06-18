use crate::ir::{ir_input_pins, IrInputPin, IrNodeView, IrOutputPin};
use runtime::operations::prelude::*;

/// Computes the RMS volume of its audio buffer input.
/// See `61-Volume Node and FloatNumber.md`.
#[derive(Debug, Clone)]
pub struct IrnAudioVolume {
    pub label: Option<String>,
    pub audio: IrInputPin<data_type::Buffer>,
}

impl IrnAudioVolume {
    pub fn new() -> Self {
        Self {
            label: None,
            audio: IrInputPin::new("audio"),
        }
    }

    pub fn labeled(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }
}

impl Default for IrnAudioVolume {
    fn default() -> Self {
        Self::new()
    }
}

impl IrNodeView for IrnAudioVolume {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    ir_input_pins!(audio);
    fn output_pins(&self) -> Vec<IrOutputPin> {
        vec![IrOutputPin::new("output", DataType::Buffer)]
    }
}
