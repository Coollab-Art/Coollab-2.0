use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;
use slots::prelude::{IntegerMetadata, ValueMetadata};

/// A storage buffer of `size_in_bytes` that starts at zero, the base for
/// accumulation.
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpZeroedBuffer)]
#[data_node(no_default)]
pub struct DtnZeroedBuffer {
    pub label: Option<String>,
    /// A positive multiple of 4.
    pub size_in_bytes: InputPin<DtyInteger>,
}

impl DtnZeroedBuffer {
    pub fn new() -> Self {
        let mut buffer = dtn_zeroed_buffer_with_pins!({ label: None });
        // A plugged variable starts here, which `Int`'s 0 is not.
        buffer.size_in_bytes =
            buffer
                .size_in_bytes
                .with_metadata(ValueMetadata::Integer(IntegerMetadata {
                    default: 4,
                    min: Some(4),
                    max: None,
                    steps: Some(4),
                }));
        buffer
    }
}

/// `new`'s, metadata included.
impl Default for DtnZeroedBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl_ir_node!(DtnZeroedBuffer => DtyStorageBuffer, ZeroedBuffer);
