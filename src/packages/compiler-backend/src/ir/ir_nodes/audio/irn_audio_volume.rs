use crate::ir::{InputPin, InputPinView, IrNodeView, IrOutputPin, impl_ir_node};
use ir_derive::IrInputPins;
use runtime::operations::prelude::*;

/// Computes the RMS volume of its audio buffer input.
/// See `61-Volume Node and FloatNumber.md`.
#[derive(Debug, Clone, Default)]
pub struct IrnAudioVolume {
    pub label: Option<String>,
    pub input_pins: AudioVolumePins,
}

#[derive(Debug, Clone, IrInputPins)]
pub struct AudioVolumePins {
    pub audio: InputPin<DtyBuffer>,
}

impl IrnAudioVolume {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn labeled(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }
}

impl IrNodeView for IrnAudioVolume {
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
impl_ir_node!(IrnAudioVolume => Buffer, AudioVolume);
