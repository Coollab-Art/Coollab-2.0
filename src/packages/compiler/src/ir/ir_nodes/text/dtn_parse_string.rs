use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// Parses raw bytes into a UTF-8 string.
#[derive(Debug, Clone, DataNode)]
pub struct DtnParseString {
    pub label: Option<String>,
    pub data: InputPin<DtyBytes>,
}

impl DtnParseString {
    pub fn new() -> Self {
        Self::default()
    }
}

impl_ir_node!(DtnParseString => DtyString, ParseString);
