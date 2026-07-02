use crate::ir::{impl_ir_node, InputPinView, IrInputPin, IrNodeView, IrOutputPin};
use ir_derive::IrInputPins;
use runtime::operations::prelude::*;

/// Computes FFT on each channel of its audio buffer input. See `56-ISF Audio.md`.
#[derive(Debug, Clone)]
pub struct IrnFft {
    pub label: Option<String>,
    /// How many frequency bins to output.
    pub output_sample_count: u32,
    pub input_pins: FftPins,
}

#[derive(Debug, Clone, IrInputPins)]
pub struct FftPins {
    pub audio: IrInputPin<dtype::Buffer>,
}

impl IrnFft {
    pub fn new(output_sample_count: u32) -> Self {
        Self {
            label: None,
            output_sample_count,
            input_pins: FftPins::default(),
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
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        self.input_pins.views()
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        self.input_pins.views_mut()
    }
    fn output_pins(&self) -> Vec<IrOutputPin> {
        Self::output_pins_impl()
    }
}
impl_ir_node!(IrnFft => Buffer, Fft);
