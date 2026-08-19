use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// Turns a plain string into a `RichText` (one `RichChar` per character), all
/// characters sharing the given style.
#[derive(Debug, Clone, DataNode)]
pub struct DtnPlainTextToRichText {
    pub label: Option<String>,
    pub text: InputPin<DtyString>,
    pub font_size: InputPin<DtyFloat>,
    /// One of `"px"`, `"vh"`, `"em"` (case-insensitive; anything else falls
    /// back to pixels).
    pub font_unit: InputPin<DtyString>,
    pub color: InputPin<DtyColor>,
}

impl DtnPlainTextToRichText {
    pub fn new() -> Self {
        Self::default()
    }
}

impl_ir_node!(boxed DtnPlainTextToRichText => RichText, PlainTextToRichText);
