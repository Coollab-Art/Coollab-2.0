use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use runtime::operations::prelude::*;
use std::sync::Arc;

/// Decodes an image from an in-memory byte buffer (PNG/JPEG bytes embedded in a
/// glTF, for instance) into a GPU texture. `DtnLoadImage` is the from-disk form.
#[derive(Debug, Clone, Default, DataNode)]
pub struct DtnLoadImageFromMemory {
    pub label: Option<String>,
    pub data: Arc<Vec<u8>>,
}

impl DtnLoadImageFromMemory {
    pub fn new() -> Self {
        Self::default()
    }
}

impl_ir_node!(DtnLoadImageFromMemory => Image, LoadImageFromMemory);
