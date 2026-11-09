use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// Turns an inline-Markdown string (`**bold**`, `*italic*`, ...) into a
/// `RichText`, all characters sharing the given base style.
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpMarkdownToRichText)]
pub struct DtnMarkdownToRichText {
    pub label: Option<String>,
    pub text: InputPin<DtyString>,
    pub font_size: InputPin<DtyFloat>,
    pub font_unit: InputPin<DtyFontUnit>,
    pub color: InputPin<DtyColor>,
}

impl DtnMarkdownToRichText {
    pub fn new() -> Self {
        Self::default()
    }
}

impl_ir_node!(boxed DtnMarkdownToRichText => DtyRichText, MarkdownToRichText);
