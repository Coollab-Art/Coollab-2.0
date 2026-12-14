use crate::hir_graph::HirNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// `OpDownmix` as an IrNode: one pin per column, `column 0` first. What an analysis hears of
/// the audio role, one signal instead of a speaker's each.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirDownmix {
    pub label: Option<String>,
    pub columns: Vec<InputPin<DtyBuffer<DtyNumber>>>,
}

impl HirDownmix {
    pub fn new(column_count: usize) -> Self {
        Self {
            label: None,
            columns: (0..column_count)
                .map(|index| InputPin::new(format!("column {index}")))
                .collect(),
        }
    }

    pub fn labeled(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }
}

impl_ir_node!(HirDownmix => DtyBuffer<DtyNumber>, Downmix);
