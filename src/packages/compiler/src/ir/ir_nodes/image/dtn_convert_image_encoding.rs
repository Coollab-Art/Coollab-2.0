use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// `image` in the `target` encoding: what the compiler inserts where an image
/// arrives in an encoding its reader does not accept (`insert_conversions`).
/// Passes the image through when it already is.
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpConvertImageEncoding)]
pub struct DtnConvertImageEncoding {
    pub label: Option<String>,
    pub image: InputPin<DtyImage>,
    pub target: InputPin<DtyImageEncoding>,
}

impl DtnConvertImageEncoding {
    pub fn new() -> Self {
        Self::default()
    }
}

impl_ir_node!(boxed DtnConvertImageEncoding => DtyImage, ConvertImageEncoding);
