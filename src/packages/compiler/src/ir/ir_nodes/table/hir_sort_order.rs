use crate::hir_graph::{HirNode, TypedHirNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::operations::prelude::*;
use slots::{Stored, Table};

/// The order that sorts the rows of `table` by its column named `key`,
/// ascending or `descending`, stably (`OpSortOrder`): the index of each row,
/// the first first, which `HirGatherElements` gathers each column by. Any
/// of its columns may be the key, named as the frame runs.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirSortOrder {
    pub label: Option<String>,
    pub table: InputPin<TypedAtConstruction>,
    pub key: InputPin<DtyText>,
    pub descending: InputPin<DtyBool>,
    /// The Table it sorts.
    table_type: Table,
    runs: SortRuns,
}

impl HirSortOrder {
    /// Of the rows of a Table of `table`, sorted where `runs` says.
    pub fn new(table: Table, runs: SortRuns) -> Self {
        Self {
            label: None,
            // Only its key column is read, which holds no encoding choice.
            table: InputPin::new_typed("table", DataType::Slot(table.slot_type()))
                .with_part_accepts(slots::AcceptedEncodings::Any),
            key: InputPin::new("key"),
            descending: InputPin::new("descending"),
            table_type: table,
            runs,
        }
    }

    pub(crate) fn table_type(&self) -> &Table {
        &self.table_type
    }

    pub(crate) fn runs(&self) -> SortRuns {
        self.runs
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![
            OutputPinSpec::new("order", DtyBuffer::<DtyInteger>::data_type())
                .storing(Stored::INTEGER_I64),
        ]
    }
}

impl IntoIrNode for HirSortOrder {
    fn into_node(self) -> IrNode {
        IrNode::SortOrder(Box::new(self))
    }
}

impl TypedHirNode for HirSortOrder {
    type Outputs = OutputPin<DtyBuffer<DtyInteger>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}
