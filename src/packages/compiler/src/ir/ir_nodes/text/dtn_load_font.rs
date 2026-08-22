use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// Loads a font file into a shared font system. An empty path means "use the
/// system fonts".
#[derive(Debug, Clone, DataNode)]
pub struct DtnLoadFont {
    pub label: Option<String>,
    pub path: InputPin<DtyPath>,
}

impl DtnLoadFont {
    pub fn new() -> Self {
        Self::default()
    }
}

impl_ir_node!(DtnLoadFont => FontSystem, LoadFont);
