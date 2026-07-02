use crate::ir::{impl_ir_node, InputPinView, IrInputPin, IrNode, IrNodeView, IrOutputPin};
use ir_derive::IrInputPins;
use runtime::operations::prelude::*;

/// Runs `inner` (an `Fft`/`AudioVolume`) once per channel of the buffer feeding
/// the decorator's `audio` pin.
#[derive(Debug, Clone)]
pub struct IrnPerChannel {
    pub label: Option<String>,
    pub inner: Box<IrNode>,
    pub input_pins: PerChannelPins,
}

#[derive(Debug, Clone, IrInputPins)]
pub struct PerChannelPins {
    pub audio: IrInputPin<dtype::MultiChannelBuffer>,
}

impl IrnPerChannel {
    pub fn new(inner: IrNode) -> Self {
        Self {
            label: None,
            inner: Box::new(inner),
            input_pins: PerChannelPins::default(),
        }
    }
}

impl IrNodeView for IrnPerChannel {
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
impl_ir_node!(IrnPerChannel => MultiChannelBuffer, PerChannel);
