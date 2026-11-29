use crate::hir_graph::HirNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// Whether `x` is to `y` as `comparison` says (`x > y`): a Bool, what a
/// Filter's predicate gives.
#[derive(Debug, Clone, HirNode)]
#[hir_node(op = OpCompareNumbers, no_default)]
pub struct HirCompareNumbers {
    pub label: Option<String>,
    pub x: InputPin<DtyNumber>,
    pub y: InputPin<DtyNumber>,
    pub comparison: Comparison,
}

impl HirCompareNumbers {
    pub fn new(comparison: Comparison) -> Self {
        Self {
            label: None,
            x: InputPin::new("x"),
            y: InputPin::new("y"),
            comparison,
        }
    }
}

impl_ir_node!(HirCompareNumbers => DtyBool, CompareNumbers);
