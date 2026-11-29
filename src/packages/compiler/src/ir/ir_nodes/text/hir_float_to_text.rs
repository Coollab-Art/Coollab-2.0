use crate::hir_graph::HirNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// Spells a float as text. It owns *how* a float is spelled, so a text template
/// never has to: every formatting option a float has lives here, on the HirNode the
/// user reaches for when they want a float in their text.
// TODO(Compiler) the sibling conversions - Int, Vec2/3/4, Color, Time, ... -
// as they are needed. Each is its own HirNode rather than one generic one, because
// the options differ per type (a vector wants a separator, a time wants a unit).
#[derive(Debug, Clone, HirNode)]
#[hir_node(op = OpFloatToText)]
pub struct HirFloatToText {
    pub label: Option<String>,
    pub format: FloatTextFormat,
    pub float: InputPin<DtyNumber>,
}

impl HirFloatToText {
    pub fn new(format: FloatTextFormat) -> Self {
        Self {
            label: None,
            format,
            float: InputPin::new("float"),
        }
    }
}

impl_ir_node!(HirFloatToText => DtyText, FloatToText);
