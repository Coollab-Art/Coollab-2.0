use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// Computes the RMS volume of its audio buffer input.
/// See `61-Volume Node and FloatNumber.md`.
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpAudioVolume)]
pub struct DtnAudioVolume {
    pub label: Option<String>,
    pub audio: InputPin<DtyBuffer>,
}

impl DtnAudioVolume {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn labeled(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }
}

impl_ir_node!(DtnAudioVolume => DtyBuffer, AudioVolume);
