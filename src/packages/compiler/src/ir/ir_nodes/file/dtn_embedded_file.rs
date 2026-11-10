use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use runtime::operations::prelude::*;
use std::sync::Arc;

/// A file whose contents were baked into the graph rather than read from disk -
/// a texture embedded in a glTF, for instance. The bytes are config, not a pin:
/// swapping them restructures the graph. Same shape as `DtnShaderModule`'s
/// inline source.
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpEmbeddedFile)]
pub struct DtnEmbeddedFile {
    pub label: Option<String>,
    pub data: Arc<Vec<u8>>,
    /// What the op is hashed by instead of `data` (`OpEmbeddedFile`).
    pub content_hash: u64,
}

impl DtnEmbeddedFile {
    pub fn new(data: Arc<Vec<u8>>) -> Self {
        Self {
            label: None,
            content_hash: utils::stable_hash_of_bytes(&data),
            data,
        }
    }
}

impl_ir_node!(DtnEmbeddedFile => DtyBytes, EmbeddedFile);
