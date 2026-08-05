use crate::ir::{DataNode, InputPin, InputPinView, OutputPinSpec, impl_ir_node};
use ir_derive::InputPins;
use runtime::operations::prelude::*;

/// Computes FFT on each channel of its audio buffer input. See `56-ISF Audio.md`.
#[derive(Debug, Clone, InputPins)]
#[pins(manual_default)]
pub struct DtnFft {
    pub label: Option<String>,
    /// How many frequency bins to output.
    pub output_sample_count: u32,
    pub audio: InputPin<DtyBuffer>,
}

impl DtnFft {
    pub fn new(output_sample_count: u32) -> Self {
        Self {
            audio: InputPin::new("audio"),
            label: None,
            output_sample_count,
        }
    }

    pub fn labeled(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }
}

impl DataNode for DtnFft {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        self.input_pins_impl()
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        self.input_pins_mut_impl()
    }
    fn output_pins(&self) -> Vec<OutputPinSpec> {
        Self::output_pins_impl()
    }
}
impl_ir_node!(DtnFft => Buffer, Fft);
