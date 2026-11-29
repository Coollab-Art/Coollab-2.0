use crate::hir_graph::HirNode;
use crate::ir::impl_ir_node;
use runtime::operations::prelude::*;

/// The font text is set in when no font file is picked.
#[derive(Debug, Clone, Default, HirNode)]
#[hir_node(op = OpDefaultFont)]
pub struct HirDefaultFont {
    pub label: Option<String>,
}

impl HirDefaultFont {
    pub fn new() -> Self {
        Self::default()
    }
}

impl_ir_node!(HirDefaultFont => DtyFontSystem, DefaultFont);
