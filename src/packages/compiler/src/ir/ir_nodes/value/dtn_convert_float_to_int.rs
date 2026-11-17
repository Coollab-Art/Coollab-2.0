use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
#[data_node(op = OpConvertFloatToInt)]
pub struct DtnConvertFloatToInt {
    pub label: Option<String>,
    pub rounding: RoundingMode,
    pub float: InputPin<DtyNumber>,
}

impl DtnConvertFloatToInt {
    pub fn new(rounding: RoundingMode) -> Self {
        dtn_convert_float_to_int_with_pins!({
            label: None,
            rounding,
        })
    }
}

impl_ir_node!(DtnConvertFloatToInt => DtyInteger, ConvertFloatToInt);
