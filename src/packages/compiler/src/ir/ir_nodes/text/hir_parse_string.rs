use crate::hir_graph::HirNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// Parses raw bytes into a UTF-8 string.
#[derive(Debug, Clone, HirNode)]
#[hir_node(op = OpParseString)]
pub struct HirParseString {
    pub label: Option<String>,
    pub data: InputPin<DtyBytes>,
}

impl HirParseString {
    pub fn new() -> Self {
        Self::default()
    }
}

impl_ir_node!(HirParseString => DtyText, ParseString);
