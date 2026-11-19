use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// Spells a float as text. It owns *how* a float is spelled, so a text template
/// never has to: every formatting option a float has lives here, on the DataNode the
/// user reaches for when they want a float in their text.
// TODO(Compiler) the sibling conversions - Int, Vec2/3/4, Color, Time, ... -
// as they are needed. Each is its own DataNode rather than one generic one, because
// the options differ per type (a vector wants a separator, a time wants a unit).
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpFloatToText)]
pub struct DtnFloatToText {
    pub label: Option<String>,
    pub format: FloatTextFormat,
    pub float: InputPin<DtyNumber>,
}

impl DtnFloatToText {
    pub fn new(format: FloatTextFormat) -> Self {
        Self {
            label: None,
            format,
            float: InputPin::new("float"),
        }
    }
}

impl_ir_node!(DtnFloatToText => DtyText, FloatToText);
