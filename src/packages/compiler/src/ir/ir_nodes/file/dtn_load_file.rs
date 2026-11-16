use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// Reads a file from disk as raw bytes, `None` while no file is picked (an
/// empty path). Whoever reads it decides what they mean and what `None` does,
/// with a `DtnMatchOption`: `DtnLoadImage` and `DtnLoadFont` do both.
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpLoadFile)]
pub struct DtnLoadFile {
    pub label: Option<String>,
    // TODO(DtnLoadFile) option to choose if we hot reload or not; default "Only in Preview".
    pub is_hot_reloaded: bool,
    /// The hash of the file's bytes, when the caller knows it: the file is
    /// then read once for every graph reading that path with that hash, and
    /// again when the hash changes. Without it, it is read again when the app
    /// says the file changed (`Runtime::files_changed`).
    pub content_hash: Option<u64>,
    pub path: InputPin<DtyPath>,
}

impl DtnLoadFile {
    pub fn new() -> Self {
        Self::default()
    }
}

impl_ir_node!(DtnLoadFile => DtyOption<DtyBytes>, LoadFile);
