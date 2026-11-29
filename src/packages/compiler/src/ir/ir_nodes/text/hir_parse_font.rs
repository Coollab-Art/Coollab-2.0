use crate::hir_graph::HirNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// Parses a font file into a shared font system.
#[derive(Debug, Clone, HirNode)]
#[hir_node(op = OpParseFont)]
pub struct HirParseFont {
    pub label: Option<String>,
    pub data: InputPin<DtyBytes>,
}

impl HirParseFont {
    pub fn new() -> Self {
        Self::default()
    }
}

impl_ir_node!(HirParseFont => DtyFontSystem, ParseFont);
