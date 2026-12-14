use crate::hir_graph::HirNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// The average of its columns (`OpDownmix`), one pin per column, `column 0` first: what the
/// downmix of a Table (`compiler::table::HirDownmix`) expands into.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirDownmixColumns {
    pub label: Option<String>,
    pub columns: Vec<InputPin<DtyBuffer<DtyNumber>>>,
}

impl HirDownmixColumns {
    pub fn new(column_count: usize) -> Self {
        Self {
            label: None,
            columns: (0..column_count)
                .map(|index| InputPin::new(format!("column {index}")))
                .collect(),
        }
    }
}

impl_ir_node!(HirDownmixColumns => DtyBuffer<DtyNumber>, DownmixColumns);
