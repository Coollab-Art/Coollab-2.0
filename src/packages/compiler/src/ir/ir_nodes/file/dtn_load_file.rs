use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// Reads a file from disk as raw bytes, `None` while no file is picked (an
/// empty path). Whoever reads it decides what they mean and what `None` does,
/// with a `DtnMatchOption`: `DtnLoadImage` and `DtnLoadFont` do both.
#[derive(Debug, Clone, DataNode)]
pub struct DtnLoadFile {
    pub label: Option<String>,
    // TODO(DtnLoadFile) option to choose if we hot reload or not; default "Only in Preview".
    pub is_hot_reloaded: bool,
    /// Of the bytes `path` holds, when whoever named the file knows them: the
    /// file is then read once for every graph reading those bytes at that
    /// path, and again when the hash changes. Without it, every new instance of the graph
    /// reads it again.
    pub content_hash: Option<u64>,
    pub path: InputPin<DtyPath>,
}

impl DtnLoadFile {
    pub fn new() -> Self {
        Self::default()
    }
}

impl_ir_node!(DtnLoadFile => DtyOption<DtyBytes>, LoadFile);
