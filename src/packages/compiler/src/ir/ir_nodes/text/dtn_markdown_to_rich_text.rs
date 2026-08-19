use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// Turns an inline-Markdown string (`**bold**`, `*italic*`, ...) into a
/// `RichText`, all characters sharing the given base style.
#[derive(Debug, Clone, DataNode)]
pub struct DtnMarkdownToRichText {
    pub label: Option<String>,
    pub text: InputPin<DtyString>,
    pub font_size: InputPin<DtyFloat>,
    /// One of `"px"`, `"vh"`, `"em"` (case-insensitive; anything else falls
    /// back to pixels).
    pub font_unit: InputPin<DtyString>,
    pub color: InputPin<DtyColor>,
}

impl DtnMarkdownToRichText {
    pub fn new() -> Self {
        Self::default()
    }
}

impl_ir_node!(boxed DtnMarkdownToRichText => RichText, MarkdownToRichText);
