use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// Parses a font file into a shared font system. Empty bytes means "use the
/// system fonts".
#[derive(Debug, Clone, DataNode)]
pub struct DtnParseFont {
    pub label: Option<String>,
    pub data: InputPin<DtyBytes>,
}

impl DtnParseFont {
    pub fn new() -> Self {
        Self::default()
    }
}

impl_ir_node!(DtnParseFont => FontSystem, ParseFont);
