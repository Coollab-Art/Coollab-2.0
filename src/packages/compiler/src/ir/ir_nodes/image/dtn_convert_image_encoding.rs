use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;
use slots::Encoding;

/// `image` in the `target` encoding, passed through when it already is.
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpConvertImageEncoding)]
pub struct DtnConvertImageEncoding {
    pub label: Option<String>,
    pub image: InputPin<DtyImage>,
    pub target: InputPin<DtyImageEncoding>,
    /// What else passes through as it is: the other encodings its reader
    /// accepts.
    pub also_accepted: Vec<Encoding>,
}

impl DtnConvertImageEncoding {
    pub fn new() -> Self {
        Self::default()
    }
}

impl_ir_node!(boxed DtnConvertImageEncoding => DtyImage, ConvertImageEncoding);
