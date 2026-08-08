// See `90-LoadImage Path Pin and Preload Context.md` and `60-Lock Contention and Image Preloading.md`

use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// Loads an image from disk into a GPU texture. Hot-reloads on disk changes
/// when `is_hot_reloaded` is set.
#[derive(Debug, Clone, DataNode)]
pub struct DtnLoadImage {
    pub label: Option<String>,
    // TODO(DtnLoadImage) option to choose if we hot reload or not; default "Only in Preview".
    pub is_hot_reloaded: bool,
    pub path: InputPin<DtyPath>,
}

impl DtnLoadImage {
    pub fn new() -> Self {
        Self::default()
    }
}

impl_ir_node!(DtnLoadImage => Image, LoadImage);
