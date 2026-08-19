use crate::data_graph::{DataNode, ErasedDataNode};
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// Runs `inner` (an `Fft`/`AudioVolume`) once per channel of the buffer feeding
/// the decorator's `audio` pin.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnPerChannel {
    pub label: Option<String>,
    /// Run once per channel. Signature: one Buffer parameter (the channel the
    /// decorator feeds each iteration), one Buffer out.
    pub inner: Box<dyn ErasedDataNode>,
    pub audio: InputPin<DtyMultiChannelBuffer>,
}

impl DtnPerChannel {
    pub fn new(inner: impl ErasedDataNode + 'static) -> Self {
        dtn_per_channel_with_pins!({
            label: None,
            inner: Box::new(inner),
        })
    }
}

impl_ir_node!(DtnPerChannel => MultiChannelBuffer, PerChannel);
