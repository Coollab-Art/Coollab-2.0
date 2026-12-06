use crate::hir_graph::HirNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// Turns a plain string into a `RichText` (one `RichChar` per character), all
/// characters sharing the given style.
#[derive(Debug, Clone, HirNode)]
#[hir_node(op = OpPlainTextToRichText)]
pub struct HirPlainTextToRichText {
    pub label: Option<String>,
    pub text: InputPin<DtyText>,
    pub font_size: InputPin<DtyNumber>,
    pub font_unit: InputPin<DtyFontUnit>,
    #[hir_node(cpu_value_encodings)]
    pub color: InputPin<DtyColor>,
}

impl HirPlainTextToRichText {
    pub fn new() -> Self {
        Self::default()
    }
}

impl_ir_node!(boxed HirPlainTextToRichText => DtyRichText, PlainTextToRichText);
