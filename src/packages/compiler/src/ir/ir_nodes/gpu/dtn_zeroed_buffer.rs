use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// A storage buffer of `size_in_bytes` holding zeros: where a compute pass
/// accumulating into a buffer starts. Zeroed only - a reused buffer holds
/// garbage, and WGSL has no write-only storage buffer to overwrite it whole.
#[derive(Debug, Clone, DataNode)]
pub struct DtnZeroedBuffer {
    pub label: Option<String>,
    /// A positive multiple of 4.
    pub size_in_bytes: InputPin<DtyInt>,
}

impl DtnZeroedBuffer {
    pub fn new() -> Self {
        Self::default()
    }
}

impl_ir_node!(DtnZeroedBuffer => StorageBuffer, ZeroedBuffer);
