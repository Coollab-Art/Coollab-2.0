use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// Turns a plain string into a `RichText` (one `RichChar` per character), all
/// characters sharing the given style.
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpPlainTextToRichText)]
pub struct DtnPlainTextToRichText {
    pub label: Option<String>,
    pub text: InputPin<DtyText>,
    pub font_size: InputPin<DtyNumber>,
    pub font_unit: InputPin<DtyFontUnit>,
    #[data_node(accepts = ::slots::Accepts::held_by_value(::slots::TypeKind::Color))]
    pub color: InputPin<DtyColor>,
}

impl DtnPlainTextToRichText {
    pub fn new() -> Self {
        Self::default()
    }
}

impl_ir_node!(boxed DtnPlainTextToRichText => DtyRichText, PlainTextToRichText);
