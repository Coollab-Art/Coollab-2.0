use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// Reads a file from disk as raw bytes. Whoever consumes them decides what they
/// mean - `DtnDecodeImage` turns them into an image.
#[derive(Debug, Clone, DataNode)]
pub struct DtnLoadFile {
    pub label: Option<String>,
    // TODO(DtnLoadFile) option to choose if we hot reload or not; default "Only in Preview".
    pub is_hot_reloaded: bool,
    pub path: InputPin<DtyPath>,
}

impl DtnLoadFile {
    pub fn new() -> Self {
        Self::default()
    }
}

impl_ir_node!(DtnLoadFile => Bytes, LoadFile);
