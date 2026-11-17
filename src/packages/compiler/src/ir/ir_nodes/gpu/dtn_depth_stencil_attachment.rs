use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// A depth attachment: binds a depth texture and an optional clear value. With a
/// clear value the pass clears the depth at its start; without one it loads
/// (preserves) the incoming depth. See `128-Depth-Stencil Attachment.md`.
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpDepthStencilAttachment)]
pub struct DtnDepthStencilAttachment {
    pub label: Option<String>,
    pub depth: InputPin<DtyDepthImage>,
    /// Absent, the pass loads/preserves the incoming depth instead of clearing.
    pub(crate) clear_depth: Option<InputPin<DtyNumber>>,
}

impl DtnDepthStencilAttachment {
    pub fn new() -> Self {
        Self::default()
    }
}

impl_ir_node!(DtnDepthStencilAttachment => DtyDepthStencilAttachment, DepthStencilAttachment);
