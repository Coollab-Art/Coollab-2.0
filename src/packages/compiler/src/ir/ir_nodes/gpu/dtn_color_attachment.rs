use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// A color attachment that binds an image and an optional clear color (no clear
/// color -> the pass loads/preserves the incoming image).
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpColorAttachment)]
pub struct DtnColorAttachment {
    pub label: Option<String>,
    pub image: InputPin<DtyImage>,
    /// Absent, the pass loads/preserves the incoming image instead of clearing.
    pub(crate) clear_color: Option<InputPin<DtyColor>>,
}

impl DtnColorAttachment {
    pub fn new() -> Self {
        Self::default()
    }
}

impl_ir_node!(DtnColorAttachment => DtyColorAttachment, ColorAttachment);
