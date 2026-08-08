use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// Negatives clamp to 0.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnConvertFloatToUint {
    pub label: Option<String>,
    pub rounding: RoundingMode,
    pub float: InputPin<DtyFloat>,
}

impl DtnConvertFloatToUint {
    pub fn new(rounding: RoundingMode) -> Self {
        dtn_convert_float_to_uint_with_pins!({
            label: None,
            rounding,
        })
    }
}

impl_ir_node!(DtnConvertFloatToUint => Uint, ConvertFloatToUint);
