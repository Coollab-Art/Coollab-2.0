use crate::Callee;
use crate::callee::ForwardsRoles;
use crate::data_graph::{DataNode, ErasedDataNode};
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// Runs `body` (an `Fft`/`AudioVolume`) once per channel of the buffer feeding
/// the decorator's `audio` pin.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnPerChannel {
    pub label: Option<String>,
    /// Run once per channel, a unit of its own. Signature: one Buffer
    /// parameter (the channel the decorator feeds each iteration), one
    /// Buffer out.
    pub body: Callee,
    pub audio: InputPin<DtyMultiChannelBuffer>,
}

impl DtnPerChannel {
    pub fn new(body: impl ErasedDataNode + 'static) -> Self {
        dtn_per_channel_with_pins!({
            label: None,
            body: Callee::body(
                "a per-channel body",
                Box::new(body),
                vec![DataType::BUFFER],
                vec![DataType::BUFFER],
                ForwardsRoles::No,
            ),
        })
    }
}

impl_ir_node!(DtnPerChannel => DtyMultiChannelBuffer, PerChannel);
