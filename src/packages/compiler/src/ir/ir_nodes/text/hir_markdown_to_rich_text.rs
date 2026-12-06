use crate::hir_graph::HirNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// Turns an inline-Markdown string (`**bold**`, `*italic*`, ...) into a
/// `RichText`, all characters sharing the given base style.
#[derive(Debug, Clone, HirNode)]
#[hir_node(op = OpMarkdownToRichText)]
pub struct HirMarkdownToRichText {
    pub label: Option<String>,
    pub text: InputPin<DtyText>,
    pub font_size: InputPin<DtyNumber>,
    pub font_unit: InputPin<DtyFontUnit>,
    #[hir_node(cpu_value_encodings)]
    pub color: InputPin<DtyColor>,
}

impl HirMarkdownToRichText {
    pub fn new() -> Self {
        Self::default()
    }
}

impl_ir_node!(boxed HirMarkdownToRichText => DtyRichText, MarkdownToRichText);
