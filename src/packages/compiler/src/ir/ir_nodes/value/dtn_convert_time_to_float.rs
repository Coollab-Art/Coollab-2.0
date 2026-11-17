use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// The dedicated `Time -> Float` conversion node: extracts a `component` of its
/// `Time` input in a `unit`. See `120-Convert Redesign.md`.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
#[data_node(op = OpConvertTimeToFloat)]
pub struct DtnConvertTimeToFloat {
    pub label: Option<String>,
    pub component: TimeComponent,
    pub unit: TimeUnit,
    pub time: InputPin<DtyTime>,
}

impl DtnConvertTimeToFloat {
    pub fn new(component: TimeComponent, unit: TimeUnit) -> Self {
        dtn_convert_time_to_float_with_pins!({
            label: None,
            component,
            unit,
        })
    }
}

impl_ir_node!(DtnConvertTimeToFloat => DtyNumber, ConvertTimeToFloat);
