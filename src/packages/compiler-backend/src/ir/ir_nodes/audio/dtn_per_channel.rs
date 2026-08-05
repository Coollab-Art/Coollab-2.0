use crate::ir::{AnyDataNode, DataNode, InputPin, InputPinView, OutputPinSpec, impl_ir_node};
use ir_derive::InputPins;
use runtime::operations::prelude::*;

/// Runs `inner` (an `Fft`/`AudioVolume`) once per channel of the buffer feeding
/// the decorator's `audio` pin.
#[derive(Debug, Clone, InputPins)]
#[pins(manual_default)]
pub struct DtnPerChannel {
    pub label: Option<String>,
    /// Run once per channel - a separate compilation unit, held **unexpanded**
    /// (see `compile`). Signature: one Buffer parameter (the channel the
    /// decorator feeds each iteration), one Buffer out. Any node with that
    /// signature qualifies, not just an FFT or a volume - see `135-Dtn Nodes and Compiler Phases.md`.
    pub inner: Box<dyn AnyDataNode>,
    pub audio: InputPin<DtyMultiChannelBuffer>,
}

impl DtnPerChannel {
    pub fn new(inner: impl AnyDataNode + 'static) -> Self {
        Self {
            audio: InputPin::new("audio"),
            label: None,
            inner: Box::new(inner),
        }
    }
}

impl DataNode for DtnPerChannel {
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
impl_ir_node!(DtnPerChannel => MultiChannelBuffer, PerChannel);
