use crate::ir::{ir_input_pins, IrInputPin, IrNode, IrNodeView, IrOutputPin};
use runtime::operations::prelude::*;

/// Runs `inner` (an `Fft`/`AudioVolume`) once per channel of the buffer feeding
/// the decorator's `audio` pin.
#[derive(Debug, Clone)]
pub struct IrnPerChannel {
    pub label: Option<String>,
    pub audio: IrInputPin<data_type::MultiChannelBuffer>,
    pub inner: Box<IrNode>,
}

impl IrnPerChannel {
    pub fn new(inner: IrNode) -> Self {
        Self {
            label: None,
            audio: IrInputPin::new("audio"),
            inner: Box::new(inner),
        }
    }
}

impl IrNodeView for IrnPerChannel {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    ir_input_pins!(audio);
    fn output_pins(&self) -> Vec<IrOutputPin> {
        vec![IrOutputPin::new("output", DataType::MultiChannelBuffer)]
    }
}
