use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use runtime::operations::prelude::*;

/// The font text is set in when no font file is picked.
#[derive(Debug, Clone, Default, DataNode)]
#[data_node(op = OpDefaultFont)]
pub struct DtnDefaultFont {
    pub label: Option<String>,
}

impl DtnDefaultFont {
    pub fn new() -> Self {
        Self::default()
    }
}

impl_ir_node!(DtnDefaultFont => DtyFontSystem, DefaultFont);
