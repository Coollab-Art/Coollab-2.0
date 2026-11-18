use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;
use slots::Encoding;

/// `image` in the `target` encoding: what the compiler inserts where an image
/// arrives in an encoding its reader does not accept (`insert_conversions`).
/// Passes the image through when it already is.
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpConvertImageEncoding)]
#[data_node(no_default)]
pub struct DtnConvertImageEncoding {
    pub label: Option<String>,
    pub image: InputPin<DtyImage>,
    pub target: Encoding,
}

impl DtnConvertImageEncoding {
    pub fn new(target: Encoding) -> Self {
        dtn_convert_image_encoding_with_pins!({
            label: None,
            target,
        })
    }
}

impl_ir_node!(boxed DtnConvertImageEncoding => DtyImage, ConvertImageEncoding);
