use crate::ir::{DataNode, impl_ir_node};
use runtime::operations::prelude::*;

/// The ambient per-frame render size.
#[derive(Debug, Clone, DataNode)]
pub struct DtnRenderSize;

impl_ir_node!(DtnRenderSize => ImageSize, RenderSize);
